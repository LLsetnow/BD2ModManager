use log::{error, info};
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::{fs::File, path::PathBuf};
use zip::ZipArchive;

use crate::utils::{
    archive::{relative_name, Extraction},
    files::{copy_dir_all, get_directory_size, get_file_size},
};

// [TODO] merge NotAMod and MissingModFile
#[derive(thiserror::Error, Debug)]
pub enum ModInstallError {
    #[error("path '{path}' not found ")]
    PathNotFound { path: String, mod_name: Option<String> },
    #[error("could not determine a mod name from path '{path}'")]
    InvalidName { path: String },
    #[error("a mod named '{mod_name}' already exists")]
    ModAlreadyExists { mod_name: String },
    #[error("Mod contains a symbolic link or junction: '{path}'")]
    ModContainsSymlink { path: String },
    #[error("the provided path '{path}' does not appear to be a valid mod")]
    NotAMod { path: String },
    #[error("unsupported archive format")]
    UnsupportedFormat,
    #[error("archive is corrupted or unreadable")]
    InvalidArchive,
    #[error("no .modfile found - this doesn't appear to be a valid mod")]
    MissingModFile,
    #[error("multiple mods found in the archive")]
    MultipleModsFound,
    #[error("mod is above 100mb")]
    ModTooBig,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error), // PermissionDenied, DiskFull, etc.
}

impl serde::Serialize for ModInstallError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        use serde_json::json;

        let (type_, details): (String, Option<serde_json::Value>) = match self {
            // returns Io::PermissionDenied
            ModInstallError::Io(error) => (
                "Io".to_string(),
                Some(json!({ "kind": format!("{:?}", error.kind()) })),
            ),
            ModInstallError::PathNotFound { path, mod_name } => (
                "PathNotFound".to_string(),
                Some(json!({ "path": path, "mod_name": mod_name })),
            ),
            ModInstallError::InvalidName { path } => {
                ("InvalidName".to_string(), Some(json!({ "path": path })))
            }
            ModInstallError::ModContainsSymlink { path } => {
                ("ModContainsSymlink".to_string(), Some(json!({ "path": path })))
            }
            ModInstallError::ModAlreadyExists { mod_name } => (
                "ModAlreadyExists".to_string(),
                Some(json!({ "mod_name": mod_name })),
            ),
            ModInstallError::UnsupportedFormat => ("UnsupportedFormat".to_string(), None),
            ModInstallError::InvalidArchive => ("InvalidArchive".to_string(), None),
            ModInstallError::MissingModFile => ("MissingModFile".to_string(), None),
            ModInstallError::MultipleModsFound => ("MultipleModsFound".to_string(), None),
            ModInstallError::ModTooBig => ("ModTooBig".to_string(), None),
            ModInstallError::NotAMod { path } => ("NotAMod".to_string(), Some(json!({ "path": path }))),
        };

        let mut s = serializer.serialize_struct("ModInstallError", 3)?;
        s.serialize_field("type", &type_)?;
        s.serialize_field("details", &details)?;
        s.serialize_field("message", &self.to_string())?;
        s.end()
    }
}

/// Find the mod root inside an extracted temp directory by locating the .modfile
fn find_mod_root_in_dir(dir: &PathBuf) -> Result<PathBuf, ModInstallError> {
    let mut mod_roots = Vec::new();

    for entry in walkdir::WalkDir::new(dir) {
        let entry = entry.map_err(|e| {
            error!("Failed to walk extracted directory: {:?}", e);
            ModInstallError::InvalidArchive
        })?;
        let metadata = std::fs::symlink_metadata(entry.path())?;

        // FILE_ATTRIBUTE_REPARSE_POINT
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(ModInstallError::ModContainsSymlink {
                path: entry.path().to_string_lossy().to_string(),
            });
        }

        if entry.file_type().is_file()
            && entry
                .path()
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("modfile"))
        {
            if let Some(parent) = entry.path().parent() {
                mod_roots.push(parent.to_path_buf());
            }
        }
    }

    if mod_roots.len() == 1 {
        Ok(mod_roots[0].clone())
    } else if mod_roots.len() > 1 {
        Err(ModInstallError::MultipleModsFound)
    } else {
        Err(ModInstallError::MissingModFile)
    }
}

fn extract_archive(path: &PathBuf, dir: &std::path::Path) -> Result<(), ModInstallError> {
    let mut stage = Extraction::new(dir);
    let invalid = |_| ModInstallError::InvalidArchive;
    match path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
        .as_str()
    {
        "zip" => {
            if get_file_size(path)? > 100 * 1024 * 1024 {
                return Err(ModInstallError::ModTooBig);
            }
            let mut zip = ZipArchive::new(File::open(path)?).map_err(invalid)?;
            stage.unzip(&mut zip).map_err(|e| match e.kind() {
                std::io::ErrorKind::InvalidData | std::io::ErrorKind::UnexpectedEof => {
                    ModInstallError::InvalidArchive
                }
                _ => ModInstallError::Io(e),
            })?;
        }
        "7z" => {
            sevenz_rust2::decompress_file_with_extract_fn(path, dir, |entry, reader, _| {
                if entry.is_anti_item || entry.windows_attributes & 0x400 != 0 {
                    return Err(std::io::Error::from(std::io::ErrorKind::InvalidData).into());
                }
                stage.write(&entry.name, entry.is_directory, entry.size, reader)?;
                Ok(true)
            })
            .map_err(|_| ModInstallError::InvalidArchive)?;
        }
        "rar" => {
            let invalid = |_| ModInstallError::InvalidArchive;
            let mut archive = unrar::Archive::new(path).open_for_processing().map_err(invalid)?;
            while let Some(header) = archive.read_header().map_err(invalid)? {
                let entry = header.entry();
                let name = entry.filename.to_str().ok_or(ModInstallError::InvalidArchive)?;
                let target = dir.join(relative_name(name).map_err(|_| ModInstallError::InvalidArchive)?);
                let size = entry.unpacked_size;
                stage.reserve(size).map_err(|_| ModInstallError::InvalidArchive)?;
                if entry.is_directory() {
                    fs::create_dir_all(target)?;
                    archive = header.skip().map_err(invalid)?;
                } else {
                    if fs::symlink_metadata(&target).is_ok() {
                        return Err(ModInstallError::InvalidArchive);
                    }
                    fs::create_dir_all(target.parent().ok_or(ModInstallError::InvalidArchive)?)?;
                    archive = header.extract_to(&target).map_err(invalid)?;
                    let meta = fs::symlink_metadata(target)?;
                    if !meta.is_file() || meta.file_attributes() & 0x400 != 0 || meta.len() != size {
                        return Err(ModInstallError::InvalidArchive);
                    }
                }
            }
        }
        _ => return Err(ModInstallError::UnsupportedFormat),
    }
    Ok(())
}

pub fn install_mod(path: &PathBuf, staging_directory: &PathBuf) -> Result<PathBuf, ModInstallError> {
    info!("Installing mod from {:?}", path.file_name());
    if !path.try_exists()? {
        return Err(ModInstallError::PathNotFound {
            path: path.display().to_string(),
            mod_name: None,
        });
    }
    let folder = path.is_dir();
    let name = if folder {
        path.file_name()
    } else {
        path.file_stem()
    }
    .and_then(|n| n.to_str())
    .filter(|n| relative_name(n).is_ok())
    .ok_or_else(|| ModInstallError::InvalidName {
        path: path.display().to_string(),
    })?;
    let destination = staging_directory.join(name);
    if fs::symlink_metadata(&destination).is_ok() {
        return Err(ModInstallError::ModAlreadyExists {
            mod_name: name.into(),
        });
    }

    // A unique sibling keeps failed imports invisible and the final rename on one volume.
    fs::create_dir_all(staging_directory)?;
    let pending = tempfile::tempdir_in(staging_directory)?;
    let content = pending.path().join("content");
    let root = if folder {
        let source = find_mod_root_in_dir(path)?;
        if pending.path().canonicalize()?.starts_with(source.canonicalize()?) {
            return Err(ModInstallError::InvalidName {
                path: path.display().to_string(),
            });
        }
        if get_directory_size(&source)? > 100 * 1024 * 1024 {
            return Err(ModInstallError::ModTooBig);
        }
        copy_dir_all(&source, &content)?;
        content
    } else {
        fs::create_dir(&content)?;
        extract_archive(path, &content)?;
        find_mod_root_in_dir(&content)?
    };
    fs::rename(root, &destination)?;
    Ok(destination)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, io::Write};
    use zip::{write::SimpleFileOptions, ZipWriter};

    #[test]
    fn folder_import_publishes_only_the_nested_mod_root() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("角色");
        fs::create_dir_all(src.join("wrapper")).unwrap();
        fs::write(src.join("wrapper/a.modfile"), b"{}").unwrap();
        fs::write(src.join("notes.txt"), b"notes").unwrap();
        let installed = install_mod(&src, &tmp.path().join("mods")).unwrap();
        assert!(installed.join("a.modfile").is_file());
        assert!(!installed.join("notes.txt").exists());
        assert!(src.join("notes.txt").is_file());
    }

    #[test]
    fn failed_archive_import_preserves_existing_tmp_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let staging = tmp.path().join("mods");
        for ext in ["rar", "7z"] {
            let path = tmp.path().join(format!("demo.{ext}"));
            fs::write(&path, b"invalid archive").unwrap();
            let previous = staging.join(".tmp_demo");
            fs::create_dir_all(&previous).unwrap();
            fs::write(previous.join("notes"), b"keep").unwrap();
            assert!(install_mod(&path, &staging).is_err());
            assert_eq!(fs::read(previous.join("notes")).unwrap(), b"keep");
            assert!(!staging.join("demo").exists());
        }
    }

    #[test]
    fn zip_name_collision_leaves_no_partial_mod_and_retry_succeeds() {
        let tmp = tempfile::tempdir().unwrap();
        let staging = tmp.path().join("mods");
        let path = tmp.path().join("demo.zip");
        for collision in [true, false] {
            let mut zip = ZipWriter::new(File::create(&path).unwrap());
            for name in ["套装/a.modfile", "套装/img", "readme.txt"] {
                zip.start_file(name, SimpleFileOptions::default()).unwrap();
                zip.write_all(b"data").unwrap();
            }
            if collision {
                zip.start_file("套装/img/x.png", SimpleFileOptions::default())
                    .unwrap();
            }
            drop(zip.finish().unwrap());
            let result = install_mod(&path, &staging);
            if collision {
                assert!(result.is_err());
                assert!(!staging.join("demo").exists());
            } else {
                let dir = result.unwrap();
                assert!(dir.join("a.modfile").is_file());
                assert!(!dir.join("readme.txt").exists());
                assert!(matches!(
                    install_mod(&path, &staging),
                    Err(ModInstallError::ModAlreadyExists { .. })
                ));
            }
        }
    }
}
