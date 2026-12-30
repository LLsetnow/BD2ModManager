//! Archive paths are relative to a newly allocated staging directory.
//! Never extract directly over an existing installation.
use std::{
    fs::{self, File},
    io::{self, Read, Seek},
    os::windows::fs::MetadataExt,
    path::Path,
};

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

pub(crate) fn relative_name(raw: &str) -> io::Result<String> {
    let normalized = raw.replace('\\', "/");
    let name = normalized.strip_suffix('/').unwrap_or(&normalized);
    for part in name.split('/') {
        if part.is_empty()
            || part.ends_with(['.', ' '])
            || part.chars().any(|c| c.is_control() || "<>:\"|?*".contains(c))
        {
            return Err(invalid());
        }
        let stem = part
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_uppercase();
        if matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix)
                .is_some_and(|suffix| suffix.chars().count() == 1 && "0123456789¹²³".contains(suffix))
        }) {
            return Err(invalid());
        }
    }
    Ok(name.to_owned())
}

/// Check every existing component below a user-selected root, including dangling junctions.
pub(crate) fn check_destination(root: &Path, name: &str) -> io::Result<()> {
    let mut path = root.to_owned();
    for part in relative_name(name)?.split('/') {
        path.push(part);
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_attributes() & 0x400 != 0 => return Err(invalid()),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => break,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

pub(crate) struct Extraction<'a> {
    root: &'a Path,
    remaining: u64,
    entries: usize,
}

impl<'a> Extraction<'a> {
    pub(crate) fn new(root: &'a Path) -> Self {
        Self {
            root,
            remaining: 512 * 1024 * 1024,
            entries: 32_768,
        }
    }

    pub(crate) fn reserve(&mut self, size: u64) -> io::Result<()> {
        self.entries = self.entries.checked_sub(1).ok_or_else(invalid)?;
        self.remaining = self.remaining.checked_sub(size).ok_or_else(invalid)?;
        Ok(())
    }

    pub(crate) fn write(
        &mut self,
        name: &str,
        directory: bool,
        size: u64,
        reader: impl Read,
    ) -> io::Result<()> {
        self.reserve(size)?;
        let path = self.root.join(relative_name(name)?);
        if directory {
            return fs::create_dir_all(path);
        }
        fs::create_dir_all(path.parent().ok_or_else(invalid)?)?;
        let mut out = File::create_new(path)?;
        if io::copy(&mut reader.take(size + 1), &mut out)? != size {
            return Err(invalid());
        }
        Ok(())
    }

    pub(crate) fn unzip<R: Read + Seek>(
        &mut self,
        archive: &mut zip::ZipArchive<R>,
    ) -> io::Result<Vec<String>> {
        let mut files = Vec::new();
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i)?;
            if entry.unix_mode().is_some_and(|mode| mode & 0o170000 == 0o120000) {
                return Err(invalid());
            }
            let name = relative_name(&entry.name().map_err(|_| invalid())?)?;
            let dir = entry.is_dir();
            self.write(&name, dir, entry.size(), &mut entry)?;
            if !dir {
                files.push(name);
            }
        }
        Ok(files)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_windows_names_without_losing_unicode() {
        assert_eq!(relative_name(r"目录\模组.png").unwrap(), "目录/模组.png");
        for name in [
            "",
            ".",
            "..",
            "a/../file",
            "/root",
            "C:/root",
            "x:y",
            "aux.txt",
            "a. ",
            "COM1",
            "a//b",
        ] {
            assert!(relative_name(name).is_err(), "{name}");
        }
    }

    #[test]
    fn refuses_junction_below_staging_root() {
        let tmp = tempfile::tempdir().unwrap();
        let target = tmp.path().join("target");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("notes"), b"keep").unwrap();
        let linked = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "New-Item -ItemType Junction -Path $env:TEST_LINK -Target $env:TEST_TARGET -ErrorAction Stop",
            ])
            .env("TEST_LINK", tmp.path().join("linked"))
            .env("TEST_TARGET", &target)
            .output()
            .unwrap();
        assert!(linked.status.success());
        assert!(check_destination(tmp.path(), "linked/notes").is_err());
        assert_eq!(fs::read(target.join("notes")).unwrap(), b"keep");
    }

    #[test]
    fn enforces_declared_and_actual_size_before_publishing() {
        let tmp = tempfile::tempdir().unwrap();
        let mut stage = Extraction::new(tmp.path());
        assert!(stage.reserve(u64::MAX).is_err());
        assert!(stage.write("short", false, 3, &b"ab"[..]).is_err());
        assert!(stage.write("long", false, 1, &b"ab"[..]).is_err());
    }
}
