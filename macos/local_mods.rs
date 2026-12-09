use serde::Serialize;
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
};
use tauri::State;
use tempfile::TempDir;

#[derive(Default)]
pub struct LocalMods(Mutex<Vec<TempDir>>);

#[derive(Serialize)]
pub struct LocalPreview {
    name: String,
    path: PathBuf,
    image: bool,
}

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn is_image(path: &Path) -> bool {
    matches!(extension(path).as_str(), "png" | "jpg" | "jpeg" | "webp")
}

fn name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

fn children(path: &Path) -> io::Result<Vec<fs::DirEntry>> {
    let mut entries = fs::read_dir(path)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    entries.retain(|entry| {
        let filename = entry.file_name();
        let filename = filename.to_string_lossy();
        !filename.starts_with('.') && filename != "__MACOSX"
    });
    Ok(entries)
}

pub fn spine_pair(folder: &Path) -> io::Result<Option<(PathBuf, PathBuf)>> {
    let mut skeletons = Vec::new();
    let mut atlases = Vec::new();
    for entry in children(folder)? {
        if !entry.file_type()?.is_file() {
            continue;
        }
        let path = entry.path();
        match extension(&path).as_str() {
            "skel" => skeletons.push(path),
            "json"
                if fs::read(&path)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
                    .is_some_and(|json| {
                        json.get("bones").is_some_and(|bones| bones.is_array())
                    }) =>
            {
                skeletons.push(path);
            }
            "atlas" => atlases.push(path),
            _ => {}
        }
    }
    skeletons.sort_by_key(|path| extension(path) != "skel");
    for skeleton in &skeletons {
        if let Some(atlas) = atlases
            .iter()
            .find(|atlas| atlas.file_stem() == skeleton.file_stem())
        {
            return Ok(Some((skeleton.clone(), atlas.clone())));
        }
    }
    Ok(match (skeletons.as_slice(), atlases.as_slice()) {
        ([skeleton], [atlas]) => Some((skeleton.clone(), atlas.clone())),
        _ => None,
    })
}

fn discover(folder: &Path, previews: &mut Vec<LocalPreview>, depth: usize) -> io::Result<()> {
    if spine_pair(folder)?.is_some() {
        previews.push(LocalPreview {
            name: name(folder),
            path: folder.into(),
            image: false,
        });
        return Ok(());
    }
    if depth == 0 {
        return Ok(());
    }
    for entry in children(folder)? {
        let kind = entry.file_type()?;
        let path = entry.path();
        if kind.is_dir() {
            discover(&path, previews, depth - 1)?;
        } else if kind.is_file() && is_image(&path) {
            previews.push(LocalPreview {
                name: name(&path),
                path,
                image: true,
            });
        }
    }
    Ok(())
}

// bsdtar's default secure extraction rejects absolute traversal and writes through symlinks.
fn extract(path: &Path) -> io::Result<TempDir> {
    let directory = tempfile::Builder::new().prefix("bd2-preview-").tempdir()?;
    let output = Command::new("/usr/bin/bsdtar")
        .args(["--no-same-owner", "--no-same-permissions", "-xkf"])
        .arg(path)
        .arg("-C")
        .arg(directory.path())
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other(
            String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        ));
    }
    Ok(directory)
}

#[tauri::command]
pub async fn prepare_local_mod(
    path: PathBuf,
    state: State<'_, LocalMods>,
) -> Result<Vec<LocalPreview>, String> {
    let (previews, archive) = tauri::async_runtime::spawn_blocking(move || {
        let path = path.canonicalize()?;
        let filename = name(&path);
        let mut previews = Vec::new();
        let mut archive = None;
        if path.is_dir() {
            discover(&path, &mut previews, 12)?;
        } else if matches!(extension(&path).as_str(), "zip" | "rar" | "7z") {
            let directory = extract(&path)?;
            discover(directory.path(), &mut previews, 12)?;
            for preview in &mut previews {
                if preview.path == directory.path() {
                    preview.name.clone_from(&filename);
                }
            }
            archive = Some(directory);
        } else if extension(&path) == "modfile" {
            if let Some(folder) = path.parent() {
                discover(folder, &mut previews, 12)?;
            }
        } else if matches!(extension(&path).as_str(), "skel" | "json" | "atlas") {
            if let Some(folder) = path.parent() {
                if spine_pair(folder)?
                    .is_some_and(|(skeleton, atlas)| path == skeleton || path == atlas)
                {
                    previews.push(LocalPreview {
                        name: filename,
                        path: folder.into(),
                        image: false,
                    });
                }
            }
        } else if is_image(&path) {
            previews.push(LocalPreview {
                name: filename,
                path,
                image: true,
            });
        }
        // Atlas pages outside an animation folder are typically texture-only mods.
        // Favor animation previews when a package contains both animations and screenshots.
        if previews.iter().any(|preview| !preview.image) {
            previews.retain(|preview| !preview.image);
        }
        Ok::<_, io::Error>((previews, archive))
    })
    .await
    .map_err(|error| error.to_string())?
    .map_err(|error| error.to_string())?;

    if !previews.is_empty() {
        if let Some(archive) = archive {
            state
                .0
                .lock()
                .map_err(|error| error.to_string())?
                .push(archive);
        }
    }
    Ok(previews)
}
