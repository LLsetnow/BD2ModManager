use std::{fs, path::PathBuf, time::{Duration, Instant}};

use serde::Serialize;
use serde_json::Map;
use tauri::Manager;
use zip::result::ZipError;

use crate::utils::{files::cleanup_empty_dirs, misc::{compare_versions, get_dll_version}};

use log::error;

static BROWNDUSTX_UPDATE: tokio::sync::Mutex<Option<(PathBuf, Instant)>> = tokio::sync::Mutex::const_new(None);
const BROWNDUSTX_RELEASES_API: &str = "https://api.github.com/repos/LLsetnow/BrownDustPlugin/releases?per_page=100";
const BROWNDUSTX_RELEASES_BASE: &str = "https://github.com/LLsetnow/BrownDustPlugin/releases/download";
const BROWNDUSTX_MAX_PACKAGE: usize = 8 * 1024 * 1024;
const BROWNDUSTX_MAX_SIGNATURE: usize = 64 * 1024;
const BROWNDUSTX_UPDATE_CHECK_INTERVAL: Duration = Duration::from_secs(300);

const BEPINEX_COMMON_FILES: [&str; 2] = [
    "BepInEx/core/BepInEx.dll",
    "winhttp.dll",
];

const BDX_COMMON_FILES: [&str; 3] = [
    "BepInEx/plugins/BrownDustX/lynesth.bd2.browndustx.dll",
    "BepInEx/plugins/BrownDustX/K4os.Compression.LZ4.dll",
    "BepInEx/plugins/BrownDustX/resources/",
];

const CONFIGMANAGER_COMMON_FILES: [&str; 1] =
    ["BepInEx/plugins/ConfigurationManager/ConfigurationManager.dll"];

fn manifest_path(app_handle: &tauri::AppHandle) -> Result<PathBuf, String> {
    app_handle
        .path()
        .app_data_dir()
        .map(|d| d.join("installer_manifest.json"))
        .map_err(|_| "Failed to get app data directory".to_string())
}

pub fn read_manifest(
    app_handle: &tauri::AppHandle,
    name: &str,
) -> Result<Map<String, serde_json::Value>, String> {
    let path = manifest_path(app_handle)?;

    if !path.exists() {
        return Ok(Map::new());
    }

    let content = match fs::read_to_string(&path) {
        Ok(cnt) => cnt,
        Err(error) => {
            error!("Failed to read manifest: {}", error);
            return Ok(Map::new());
        }
    };

    let manifest: serde_json::Map<String, serde_json::Value> = match serde_json::from_str(&content)
    {
        Ok(data) => data,
        Err(error) => {
            error!("Failed to parse manifest: {}", error);
            return Ok(Map::new());
        }
    };

    Ok(manifest
        .get(name)
        .and_then(|v| v.as_object())
        .cloned()
        .unwrap_or_default())
}

fn read_manifest_files(app_handle: &tauri::AppHandle, name: &str) -> Result<Vec<String>, String> {
    let map = read_manifest(app_handle, name)?;
    Ok(map
        .get("files")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default())
}

fn write_manifest(
    app_handle: &tauri::AppHandle,
    name: &str,
    version: &str,
    files: Vec<String>,
) -> Result<(), String> {
    let path = manifest_path(app_handle)?;

    let mut manifest: serde_json::Map<String, serde_json::Value> = if path.exists() {
        let content =
            fs::read_to_string(&path).map_err(|e| format!("Failed to read manifest: {}", e))?;

        match serde_json::from_str(&content) {
            Ok(data) => data,
            Err(e) => {
                error!("Failed to parse manifest, overwriting: {}", e);
                serde_json::Map::new()
            }
        }
    } else {
        serde_json::Map::new()
    };

    manifest.insert(
        name.to_string(),
        serde_json::json!({ "version": version, "files": files }),
    );

    fs::write(&path, serde_json::to_string_pretty(&manifest).unwrap())
        .map_err(|e| format!("Failed to write manifest: {}", e))
}

fn clear_manifest(app_handle: &tauri::AppHandle, name: &str) -> Result<(), String> {
    let path = manifest_path(app_handle)?;

    if !path.exists() {
        return Ok(());
    }

    let content =
        fs::read_to_string(&path).map_err(|e| format!("Failed to read manifest: {}", e))?;

    let mut manifest: serde_json::Map<String, serde_json::Value> =
        match serde_json::from_str(&content) {
            Ok(data) => data,
            Err(e) => {
                error!("Failed to parse manifest, treating as empty: {}", e);
                serde_json::Map::new()
            }
        };

    manifest.remove(name);

    fs::write(&path, serde_json::to_string_pretty(&manifest).unwrap())
        .map_err(|e| format!("Failed to write manifest: {}", e))
}

pub fn migrate_old_manifest(
    app_handle: &tauri::AppHandle,
    old_path: PathBuf,
    name: &str,
) -> Result<(), String> {
    if !old_path.exists() {
        return Ok(());
    }

    let existing = read_manifest(app_handle, name)?;
    if !existing.is_empty() {
        fs::remove_file(&old_path).ok();
        return Ok(());
    }

    let content =
        fs::read_to_string(&old_path).map_err(|e| format!("Failed to read old manifest: {}", e))?;
    let json: serde_json::Value = serde_json::from_str(&content)
        .map_err(|e| format!("Failed to parse old manifest: {}", e))?;

    let files: Vec<String> = json
        .get("installed_files")
        .and_then(|v| v.as_array())
        .unwrap_or(&vec![])
        .iter()
        .filter_map(|v| v.as_str().map(String::from))
        .collect();

    let version = json
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown");

    write_manifest(app_handle, name, version, files)?;
    fs::remove_file(&old_path).ok();

    Ok(())
}

pub fn is_bepinex_archive<R: std::io::Read + std::io::Seek>(
    archive: &mut zip::ZipArchive<R>,
) -> bool {
    BEPINEX_COMMON_FILES
        .iter()
        .all(|f| archive.by_name(f).is_ok())
}

pub fn is_bdx_archive<R: std::io::Read + std::io::Seek>(archive: &mut zip::ZipArchive<R>) -> bool {
    BDX_COMMON_FILES.iter().all(|f| archive.by_name(f).is_ok())
}

pub fn is_configmanager_archive<R: std::io::Read + std::io::Seek>(
    archive: &mut zip::ZipArchive<R>,
) -> bool {
    CONFIGMANAGER_COMMON_FILES
        .iter()
        .all(|f| archive.by_name(f).is_ok())
}

fn extract_zip<R: std::io::Read + std::io::Seek>(
    archive: &mut zip::ZipArchive<R>,
    dest_path: PathBuf,
) -> Result<Vec<String>, ZipError> {
    let mut extracted_files: Vec<String> = Vec::new();

    for i in 0..archive.len() {
        let mut file = archive.by_index(i)?;

        let Some(path) = file.enclosed_name() else {
            continue;
        };

        extracted_files.push(path.to_string_lossy().to_string());
        let outpath = dest_path.join(path);

        if file.is_dir() {
            fs::create_dir_all(&outpath).map_err(ZipError::Io)?;
        } else {
            if let Some(parent) = outpath.parent() {
                fs::create_dir_all(parent).map_err(ZipError::Io)?;
            }
            let mut outfile = fs::File::create(&outpath).map_err(ZipError::Io)?;
            std::io::copy(&mut file, &mut outfile).map_err(ZipError::Io)?;
        }
    }

    Ok(extracted_files)
}

fn check_bepinex_installed(game_path: &PathBuf) -> bool {
    game_path.join("BepInEx/core/BepInEx.dll").exists()
}

fn check_bdx_plugin_installed(game_path: &PathBuf) -> bool {
    game_path
        .join("BepInEx/plugins/BrownDustX/lynesth.bd2.browndustx.dll")
        .exists()
}

#[derive(Serialize, thiserror::Error, Debug)]
pub enum InstallBepInExError {
    #[error("Game path is not set")]
    GamePathNotSet,
    #[error("BepInEx is already installed")]
    BepInExAlreadyInstalled,
    #[error("Invalid BepInEx archive: {0}")]
    InvalidBepInExArchive(String),
    #[error("Download failed: {0}")]
    DownloadFailed(String),
    #[error("Extraction failed: {0}")]
    ExtractionFailed(String),
    #[error("Archive not found: {0}")]
    ArchiveNotFound(String),
    #[error("Unknown error: {0}")]
    Unknown(String),
}

pub async fn install_bepinex_from_archive(
    app_handle: &tauri::AppHandle,
    game_path: PathBuf,
    path: PathBuf,
) -> Result<(), InstallBepInExError> {
    if check_bepinex_installed(&game_path) {
        return Err(InstallBepInExError::BepInExAlreadyInstalled);
    }

    if !path.exists() || !path.is_file() {
        return Err(InstallBepInExError::ArchiveNotFound(
            path.to_string_lossy().to_string(),
        ));
    }

    let game_path_clone = game_path.clone();
    let extracted_files = tokio::task::spawn_blocking(move || {
        let file = fs::File::open(&path)
            .map_err(|e| InstallBepInExError::ArchiveNotFound(e.to_string()))?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|_| InstallBepInExError::InvalidBepInExArchive("Failed to open zip".into()))?;
        if !is_bepinex_archive(&mut archive) {
            return Err(InstallBepInExError::InvalidBepInExArchive(
                "Archive does not contain required BepInEx files".into(),
            ));
        }
        extract_zip(&mut archive, game_path_clone)
            .map_err(|e| InstallBepInExError::ExtractionFailed(e.to_string()))
    })
    .await
    .map_err(|e| InstallBepInExError::ExtractionFailed(e.to_string()))??;

    let version = get_dll_version(&game_path.join("BepInEx/core/BepInEx.dll"))
        .unwrap_or_else(|| "unknown".into());

    write_manifest(&app_handle, "BepInEx", &version, extracted_files)
        .map_err(|e| InstallBepInExError::Unknown(e))
}

pub async fn install_bepinex_from_url(
    app_handle: &tauri::AppHandle,
    game_path: PathBuf,
    url: String,
) -> Result<(), InstallBepInExError> {
    if check_bepinex_installed(&game_path) {
        return Err(InstallBepInExError::BepInExAlreadyInstalled);
    }

    let response = reqwest::get(&url)
        .await
        .map_err(|e| InstallBepInExError::DownloadFailed(e.to_string()))?;

    if !response.status().is_success() {
        return Err(InstallBepInExError::DownloadFailed(format!(
            "HTTP {}",
            response.status()
        )));
    }

    let bytes = response
        .bytes()
        .await
        .map_err(|e| InstallBepInExError::DownloadFailed(e.to_string()))?
        .to_vec();

    let game_path_clone = game_path.clone();
    let extracted_files = tokio::task::spawn_blocking(move || {
        let cursor = std::io::Cursor::new(bytes);
        let mut archive = zip::ZipArchive::new(cursor)
            .map_err(|_| InstallBepInExError::InvalidBepInExArchive("Failed to open zip".into()))?;
        if !is_bepinex_archive(&mut archive) {
            return Err(InstallBepInExError::InvalidBepInExArchive(
                "Archive does not contain required BepInEx files".into(),
            ));
        }
        extract_zip(&mut archive, game_path_clone)
            .map_err(|e| InstallBepInExError::ExtractionFailed(e.to_string()))
    })
    .await
    .map_err(|e| InstallBepInExError::ExtractionFailed(e.to_string()))??;

    let version = get_dll_version(&game_path.join("BepInEx/core/BepInEx.dll"))
        .unwrap_or_else(|| "unknown".into());

    write_manifest(&app_handle, "BepInEx", &version, extracted_files)
        .map_err(|e| InstallBepInExError::Unknown(e))
}

#[derive(Serialize, thiserror::Error, Debug)]
pub enum UninstallBepInExError {
    #[error("Game path is not set")]
    GamePathNotSet,
    #[error("BepInEx is not installed")]
    BepInExNotInstalled,
    #[error("Cannot uninstall BepInEx while plugins are still installed: {0:?}")]
    PluginsStillInstalled(Vec<String>),
    #[error("Manifest not found")]
    ManifestNotFound,
    #[error("Unknown error: {0}")]
    Unknown(String),
}

pub async fn uninstall_bepinex(
    app_handle: &tauri::AppHandle,
    game_path: &PathBuf,
) -> Result<(), UninstallBepInExError> {
    if !check_bepinex_installed(&game_path) {
        return Err(UninstallBepInExError::BepInExNotInstalled);
    }

    let mut installed_plugins = vec![];
    if check_bdx_plugin_installed(&game_path) {
        installed_plugins.push("BrownDustX".to_string());
    }
    if game_path
        .join("BepInEx/plugins/ConfigurationManager/ConfigurationManager.dll")
        .exists()
    {
        installed_plugins.push("ConfigurationManager".to_string());
    }
    if !installed_plugins.is_empty() {
        return Err(UninstallBepInExError::PluginsStillInstalled(
            installed_plugins,
        ));
    }

    migrate_old_manifest(
        &app_handle,
        game_path.join("BepInEx/.bd2mm_bepinex_manifest.json"),
        "BepInEx",
    )
    .map_err(|e| UninstallBepInExError::Unknown(e))?;

    let mut files_to_remove = read_manifest_files(&app_handle, "BepInEx")
        .map_err(|e| UninstallBepInExError::Unknown(e))?;

    if files_to_remove.is_empty() {
        return Err(UninstallBepInExError::ManifestNotFound);
    }

    files_to_remove.reverse();

    for file_str in &files_to_remove {
        let file_path = game_path.join(file_str);

        if !file_path.exists() {
            continue;
        }

        if file_path.is_file() {
            fs::remove_file(&file_path).map_err(|e| {
                UninstallBepInExError::Unknown(format!("Failed to remove file {}: {}", file_str, e))
            })?;
        } else if file_path.is_dir() {
            match fs::remove_dir(&file_path) {
                Ok(_) => {}
                Err(e) if e.raw_os_error() == Some(145) || e.raw_os_error() == Some(39) => {
                    continue;
                }
                Err(e) => {
                    return Err(UninstallBepInExError::Unknown(format!(
                        "Failed to remove directory {}: {}",
                        file_str, e
                    )))
                }
            }
        }
    }

    clear_manifest(&app_handle, "BepInEx").map_err(|e| UninstallBepInExError::Unknown(e))?;

    cleanup_empty_dirs(&game_path, &files_to_remove);

    Ok(())
}

// BDX PLUGIN
#[derive(Serialize, thiserror::Error, Debug)]
pub enum InstallPluginError {
    #[error("Game path is not set")]
    GamePathNotSet,
    #[error("BepInEx is not installed")]
    BepInExNotInstalled,
    #[error("Already installed")]
    PluginAlreadyInstalled,
    #[error("Download failed: {0}")]
    DownloadFailed(String),
    #[error("Extraction failed: {0}")]
    ExtractionFailed(String),
    #[error("Archive not found: {0}")]
    ArchiveNotFound(String),
    #[error("Invalid plugin archive: {0}")]
    InvalidPluginArchive(String),
    #[error("Unknown error: {0}")]
    Unknown(String),
}

pub async fn install_browndustx_plugin_from_archive(
    app_handle: &tauri::AppHandle,
    game_path: &PathBuf,
    path: PathBuf,
) -> Result<(), InstallPluginError> {
    if !check_bepinex_installed(&game_path) {
        return Err(InstallPluginError::BepInExNotInstalled);
    }

    if check_bdx_plugin_installed(&game_path) {
        return Err(InstallPluginError::PluginAlreadyInstalled);
    }

    if !path.exists() || !path.is_file() {
        return Err(InstallPluginError::ArchiveNotFound(
            path.to_string_lossy().to_string(),
        ));
    }

    let game_path_clone = game_path.clone();
    let extracted_files = tokio::task::spawn_blocking(move || {
        let file = fs::File::open(&path)
            .map_err(|e| InstallPluginError::ArchiveNotFound(e.to_string()))?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|_| InstallPluginError::InvalidPluginArchive("Failed to open zip".into()))?;
        if !is_bdx_archive(&mut archive) {
            return Err(InstallPluginError::InvalidPluginArchive(
                "Archive does not contain required BrownDustX files".into(),
            ));
        }
        extract_zip(&mut archive, game_path_clone)
            .map_err(|e| InstallPluginError::ExtractionFailed(e.to_string()))
    })
    .await
    .map_err(|e| InstallPluginError::ExtractionFailed(e.to_string()))??;

    let version =
        get_dll_version(&game_path.join("BepInEx/plugins/BrownDustX/lynesth.bd2.browndustx.dll"))
            .unwrap_or_else(|| "unknown".into());

    write_manifest(&app_handle, "BrownDustX", &version, extracted_files)
        .map_err(|e| InstallPluginError::Unknown(e))
}

pub async fn install_browndustx_plugin_from_url(
    app_handle: &tauri::AppHandle,
    game_path: &PathBuf,
    url: String,
) -> Result<(), InstallPluginError> {
    if !check_bepinex_installed(&game_path) {
        return Err(InstallPluginError::BepInExNotInstalled);
    }

    if check_bdx_plugin_installed(&game_path) {
        return Err(InstallPluginError::PluginAlreadyInstalled);
    }

    let bytes = download_browndustx_zip(&url).await?;
    let app = app_handle.clone();
    let game = game_path.clone();
    tokio::task::spawn_blocking(move || {
        let _operation = super::bundled_plugins::lock_installation().map_err(InstallPluginError::Unknown)?;
        if check_bdx_plugin_installed(&game) {
            return Err(InstallPluginError::PluginAlreadyInstalled);
        }
        deploy_browndustx(&app, &game, bytes, None)
    }).await.map_err(|error| InstallPluginError::ExtractionFailed(error.to_string()))?
}

async fn download_browndustx_zip(url: &str) -> Result<Vec<u8>, InstallPluginError> {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(90)).build()
        .map_err(|error| InstallPluginError::DownloadFailed(error.to_string()))?;
    let response = client.get(url).send()
        .await
        .map_err(|e| InstallPluginError::DownloadFailed(e.to_string()))?;

    if !response.status().is_success() {
        return Err(InstallPluginError::DownloadFailed(format!(
            "HTTP {}",
            response.status()
        )));
    }

    response.bytes().await.map(|bytes| bytes.to_vec())
        .map_err(|error| InstallPluginError::DownloadFailed(error.to_string()))
}

fn deploy_browndustx(app_handle: &tauri::AppHandle, game_path: &PathBuf, bytes: Vec<u8>, update_version: Option<&str>) -> Result<(), InstallPluginError> {
    if !check_bepinex_installed(game_path) {
        return Err(InstallPluginError::BepInExNotInstalled);
    }
    let cursor = std::io::Cursor::new(bytes);
    let mut archive = zip::ZipArchive::new(cursor)
        .map_err(|_| InstallPluginError::InvalidPluginArchive("Failed to open zip".into()))?;
    if !is_bdx_archive(&mut archive) {
        return Err(InstallPluginError::InvalidPluginArchive(
            "Archive does not contain required BrownDustX files".into(),
        ));
    }
    let extracted_files = if let Some(expected) = update_version {
        let staging = tempfile::tempdir().map_err(|error| InstallPluginError::ExtractionFailed(error.to_string()))?;
        let files = extract_zip(&mut archive, staging.path().to_path_buf())
            .map_err(|error| InstallPluginError::ExtractionFailed(error.to_string()))?;
        let staged_dll = staging.path().join(BDX_COMMON_FILES[0]);
        if !get_dll_version(&staged_dll).is_some_and(|version| compare_versions(&version, expected).is_eq()) {
            return Err(InstallPluginError::InvalidPluginArchive("BrownDustX DLL version does not match the release".into()));
        }
        let plugin_root = std::path::Path::new("BepInEx/plugins/BrownDustX");
        let mut update_files = Vec::new();
        for file in files {
            let relative = std::path::Path::new(&file);
            if staging.path().join(relative).is_dir() { continue; }
            let allowed = relative.strip_prefix(plugin_root).is_ok_and(|path| {
                path == std::path::Path::new("version.txt") || path == std::path::Path::new("K4os.Compression.LZ4.dll")
                    || path == std::path::Path::new("lynesth.bd2.browndustx.dll")
                    || path.starts_with("resources") || path.starts_with("volumes")
            });
            if !allowed {
                return Err(InstallPluginError::InvalidPluginArchive(format!("Unexpected BrownDustX update file: {file}")));
            }
            update_files.push(file);
        }
        // Install the versioned DLL last so a failed resource copy can be retried.
        update_files.sort_by_key(|file| std::path::Path::new(file) == std::path::Path::new(BDX_COMMON_FILES[0]));
        for file in &update_files {
            let destination = game_path.join(file);
            let parent = destination.parent().ok_or_else(|| InstallPluginError::InvalidPluginArchive(file.clone()))?;
            let install = || -> std::io::Result<()> {
                fs::create_dir_all(parent)?;
                let mut pending = tempfile::NamedTempFile::new_in(parent)?;
                let mut source = fs::File::open(staging.path().join(file))?;
                std::io::copy(&mut source, &mut pending)?;
                pending.persist(&destination)?;
                Ok(())
            };
            install().map_err(|error| InstallPluginError::ExtractionFailed(error.to_string()))?;
        }
        update_files
    } else {
        extract_zip(&mut archive, game_path.clone())
            .map_err(|error| InstallPluginError::ExtractionFailed(error.to_string()))?
    };

    let version =
        get_dll_version(&game_path.join("BepInEx/plugins/BrownDustX/lynesth.bd2.browndustx.dll"))
            .unwrap_or_else(|| "unknown".into());

    write_manifest(&app_handle, "BrownDustX", &version, extracted_files)
        .map_err(|e| InstallPluginError::Unknown(e))
}

#[derive(Debug)]
pub(crate) struct BrownDustXRelease {
    pub version: String,
    asset_url: String,
    signature_url: String,
}

#[derive(serde::Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<ReleaseAsset>,
}

#[derive(serde::Deserialize)]
struct ReleaseAsset {
    name: String,
    browser_download_url: String,
}

/// BrownDustX uses a 3- or 4-component numeric version rather than SemVer.
/// Never coerce an integrated/preview/other plugin tag to a numeric version.
fn numeric_browndustx_version(version: &str) -> bool {
    let parts: Vec<_> = version.split('.').collect();
    (3..=4).contains(&parts.len()) && parts.iter().all(|part| {
        !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())
            && part.parse::<u64>().is_ok()
    })
}

impl Release {
    fn signed_browndustx(&self) -> Option<BrownDustXRelease> {
        if self.draft || self.prerelease { return None; }
        let version = self.tag_name.strip_prefix('v')?;
        if !numeric_browndustx_version(version) { return None; }
        let expected = format!("BrownDustX-{version}.zip");
        let signature = format!("{expected}.sig");
        let asset_url = format!("{BROWNDUSTX_RELEASES_BASE}/{}/{expected}", self.tag_name);
        let signature_url = format!("{BROWNDUSTX_RELEASES_BASE}/{}/{signature}", self.tag_name);
        if !self.assets.iter().any(|asset| asset.name == expected && asset.browser_download_url == asset_url)
            || !self.assets.iter().any(|asset| asset.name == signature && asset.browser_download_url == signature_url)
        {
            return None;
        }
        Some(BrownDustXRelease { version: version.into(), asset_url, signature_url })
    }
}

fn select_browndustx_release(releases: &[Release], installed: &str) -> Result<Option<BrownDustXRelease>, String> {
    if !numeric_browndustx_version(installed) {
        return Err("Invalid installed BrownDustX version".into());
    }
    let latest = releases.iter().filter_map(Release::signed_browndustx)
        .max_by(|first, second| compare_versions(&first.version, &second.version))
        .ok_or("No signed stable BrownDustX release found")?;
    Ok(compare_versions(&latest.version, installed).is_gt().then_some(latest))
}

pub(crate) async fn check_browndustx_update(game_path: &PathBuf) -> Result<Option<BrownDustXRelease>, String> {
    let Some(installed) = get_dll_version(&game_path.join(BDX_COMMON_FILES[0])) else {
        return Ok(None);
    };
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent("BD2ModManager")
        .build()
        .map_err(|error| error.to_string())?;
    let response = client.get(BROWNDUSTX_RELEASES_API).send().await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| error.to_string())?;
    let index = super::plugin_releases::read_limited(response, BROWNDUSTX_MAX_PACKAGE).await?;
    let releases: Vec<Release> = serde_json::from_slice(&index).map_err(|error| error.to_string())?;
    select_browndustx_release(&releases, &installed)
}

async fn download_signed_browndustx_release(release: &BrownDustXRelease) -> Result<Vec<u8>, String> {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(90))
        .user_agent("BD2ModManager").build().map_err(|error| error.to_string())?;
    let download = |url: String, limit: usize| {
        let client = client.clone();
        async move {
            let response = client.get(url).send().await
                .and_then(reqwest::Response::error_for_status).map_err(|error| error.to_string())?;
            super::plugin_releases::read_limited(response, limit).await
        }
    };
    let (bytes, signature) = tokio::try_join!(
        download(release.asset_url.clone(), BROWNDUSTX_MAX_PACKAGE),
        download(release.signature_url.clone(), BROWNDUSTX_MAX_SIGNATURE),
    )?;
    super::plugin_releases::verify_signature(&bytes, &signature, include_bytes!("../../data/plugin-signing.pub"))
        .map_err(|error| format!("BrownDustX signature verification failed: {error}"))?;
    Ok(bytes)
}

pub(crate) async fn update_browndustx(
    app: &tauri::AppHandle,
    state: &crate::AppState,
    game: &PathBuf,
    automatic: bool,
) -> Result<bool, String> {
    let mut last_check = BROWNDUSTX_UPDATE.lock().await;
    if !check_bdx_plugin_installed(game) { return Ok(false); }
    super::bundled_plugins::require_game_closed()?;
    if automatic {
        if last_check.as_ref().is_some_and(|(path, time)| path == game && time.elapsed() < BROWNDUSTX_UPDATE_CHECK_INTERVAL) {
            return Ok(false);
        }
        *last_check = Some((game.clone(), Instant::now()));
    }
    let Some(release) = check_browndustx_update(game).await? else { return Ok(false); };
    let bytes = download_signed_browndustx_release(&release).await?;
    let app = app.clone();
    let game = game.clone();
    let config = state.config.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _operation = super::bundled_plugins::lock_installation()?;
        let config = config.lock().map_err(|error| error.to_string())?;
        if config.game_directory.as_deref().map(std::path::Path::new) != Some(game.as_path())
            || (automatic && !config.auto_update_brown_dust_x)
        {
            return Ok(false);
        }
        super::bundled_plugins::require_game_closed()?;
        if !get_dll_version(&game.join(BDX_COMMON_FILES[0]))
            .is_some_and(|installed| compare_versions(&release.version, &installed).is_gt())
        {
            return Ok(false);
        }
        deploy_browndustx(&app, &game, bytes, Some(&release.version)).map_err(|error| error.to_string())?;
        Ok(true)
    }).await.map_err(|error| error.to_string())?
}

#[derive(Serialize, thiserror::Error, Debug)]
pub enum UninstallPluginError {
    #[error("Game path is not set")]
    GamePathNotSet,
    #[error("BrownDustX is not installed")]
    PluginNotInstalled,
    #[error("Manifest not found")]
    ManifestNotFound,
    #[error("Unknown error: {0}")]
    Unknown(String),
}

pub async fn uninstall_browndustx_plugin(
    app_handle: &tauri::AppHandle,
    game_path: &PathBuf,
) -> Result<(), UninstallPluginError> {
    let _operation = super::bundled_plugins::lock_installation().map_err(UninstallPluginError::Unknown)?;
    if !check_bdx_plugin_installed(&game_path) {
        return Err(UninstallPluginError::PluginNotInstalled);
    }

    migrate_old_manifest(
        &app_handle,
        game_path.join("BepInEx/plugins/BrownDustX/.bd2mm_bdx_manifest.json"),
        "BrownDustX",
    )
    .map_err(|e| UninstallPluginError::Unknown(e))?;

    let installed_files = read_manifest_files(&app_handle, "BrownDustX")
        .map_err(|e| UninstallPluginError::Unknown(e))?;

    if installed_files.is_empty() {
        return Err(UninstallPluginError::ManifestNotFound);
    }

    let mut files_to_remove: Vec<String> = installed_files
        .iter()
        .map(|v| v.clone())
        .filter(|f| {
            let f = f.trim_end_matches('/');
            f != "BepInEx"
                && f != "BepInEx/plugins"
                && !f.starts_with("BepInEx/plugins/BrownDustX/mods")
        })
        .collect();

    files_to_remove.reverse();

    for file_str in &files_to_remove {
        let file_path = game_path.join(file_str);

        if !file_path.exists() {
            continue;
        }

        if file_path.is_file() {
            fs::remove_file(&file_path).map_err(|e| {
                UninstallPluginError::Unknown(format!("Failed to remove file {}: {}", file_str, e))
            })?;
        } else if file_path.is_dir() {
            match fs::remove_dir(&file_path) {
                Ok(_) => {}
                Err(e) if e.raw_os_error() == Some(145) || e.raw_os_error() == Some(39) => {
                    continue;
                }
                Err(e) => {
                    return Err(UninstallPluginError::Unknown(format!(
                        "Failed to remove directory {}: {}",
                        file_str, e
                    )))
                }
            }
        }
    }

    clear_manifest(&app_handle, "BrownDustX").map_err(|e| UninstallPluginError::Unknown(e))?;

    cleanup_empty_dirs(&game_path, &files_to_remove);

    Ok(())
}

// config manager
pub async fn install_configmanager_plugin_from_archive(
    app_handle: &tauri::AppHandle,
    game_path: &PathBuf,
    path: PathBuf,
) -> Result<(), InstallPluginError> {
    if !check_bepinex_installed(&game_path) {
        return Err(InstallPluginError::BepInExNotInstalled);
    }

    if game_path
        .join("BepInEx/plugins/ConfigurationManager/ConfigurationManager.dll")
        .exists()
    {
        return Err(InstallPluginError::PluginAlreadyInstalled);
    }

    if !path.exists() || !path.is_file() {
        return Err(InstallPluginError::ArchiveNotFound(
            path.to_string_lossy().to_string(),
        ));
    }

    let game_path_clone = game_path.clone();
    let extracted_files = tokio::task::spawn_blocking(move || {
        let file = fs::File::open(&path)
            .map_err(|e| InstallPluginError::ArchiveNotFound(e.to_string()))?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|_| InstallPluginError::InvalidPluginArchive("Failed to open zip".into()))?;
        if !is_configmanager_archive(&mut archive) {
            return Err(InstallPluginError::InvalidPluginArchive(
                "Archive does not contain required ConfigurationManager files".into(),
            ));
        }
        extract_zip(&mut archive, game_path_clone)
            .map_err(|e| InstallPluginError::ExtractionFailed(e.to_string()))
    })
    .await
    .map_err(|e| InstallPluginError::ExtractionFailed(e.to_string()))??;

    let version = get_dll_version(
        &game_path.join("BepInEx/plugins/ConfigurationManager/ConfigurationManager.dll"),
    )
    .unwrap_or_else(|| "unknown".into());

    write_manifest(
        &app_handle,
        "ConfigurationManager",
        &version,
        extracted_files,
    )
    .map_err(|e| InstallPluginError::Unknown(e))
}

pub async fn install_configmanager_plugin_from_url(
    app_handle: &tauri::AppHandle,
    game_path: &PathBuf,
    url: String,
) -> Result<(), InstallPluginError> {
    if !check_bepinex_installed(&game_path) {
        return Err(InstallPluginError::BepInExNotInstalled);
    }

    if game_path
        .join("BepInEx/plugins/ConfigurationManager/ConfigurationManager.dll")
        .exists()
    {
        return Err(InstallPluginError::PluginAlreadyInstalled);
    }

    let response = reqwest::get(&url)
        .await
        .map_err(|e| InstallPluginError::DownloadFailed(e.to_string()))?;

    if !response.status().is_success() {
        return Err(InstallPluginError::DownloadFailed(format!(
            "HTTP {}",
            response.status()
        )));
    }

    let bytes = response
        .bytes()
        .await
        .map_err(|e| InstallPluginError::DownloadFailed(e.to_string()))?
        .to_vec();

    let game_path_clone = game_path.clone();
    let extracted_files = tokio::task::spawn_blocking(move || {
        let cursor = std::io::Cursor::new(bytes);
        let mut archive = zip::ZipArchive::new(cursor)
            .map_err(|_| InstallPluginError::InvalidPluginArchive("Failed to open zip".into()))?;
        if !is_configmanager_archive(&mut archive) {
            return Err(InstallPluginError::InvalidPluginArchive(
                "Archive does not contain required ConfigurationManager files".into(),
            ));
        }
        extract_zip(&mut archive, game_path_clone)
            .map_err(|e| InstallPluginError::ExtractionFailed(e.to_string()))
    })
    .await
    .map_err(|e| InstallPluginError::ExtractionFailed(e.to_string()))??;

    let version = get_dll_version(
        &game_path.join("BepInEx/plugins/ConfigurationManager/ConfigurationManager.dll"),
    )
    .unwrap_or_else(|| "unknown".into());

    write_manifest(
        &app_handle,
        "ConfigurationManager",
        &version,
        extracted_files,
    )
    .map_err(|e| InstallPluginError::Unknown(e))
}

pub async fn uninstall_configmanager_plugin(
    app_handle: &tauri::AppHandle,
    game_path: &PathBuf,
) -> Result<(), UninstallPluginError> {
    if !game_path
        .join("BepInEx/plugins/ConfigurationManager/ConfigurationManager.dll")
        .exists()
    {
        return Err(UninstallPluginError::PluginNotInstalled);
    }

    migrate_old_manifest(
        &app_handle,
        game_path.join("BepInEx/plugins/ConfigurationManager/.bd2mm_configmanager_manifest.json"),
        "ConfigurationManager",
    )
    .map_err(|e| UninstallPluginError::Unknown(e))?;

    let installed_files = read_manifest_files(&app_handle, "ConfigurationManager")
        .map_err(|e| UninstallPluginError::Unknown(e))?;

    if installed_files.is_empty() {
        return Err(UninstallPluginError::ManifestNotFound);
    }

    let mut files_to_remove: Vec<String> = installed_files
        .iter()
        .map(|v| v.clone())
        .filter(|f| {
            let f = f.trim_end_matches('/');
            f != "BepInEx" && f != "BepInEx/plugins"
        })
        .collect();

    files_to_remove.reverse();

    for file_str in &files_to_remove {
        let file_path = game_path.join(file_str);

        if !file_path.exists() {
            continue;
        }

        if file_path.is_file() {
            fs::remove_file(&file_path).map_err(|e| {
                UninstallPluginError::Unknown(format!("Failed to remove file {}: {}", file_str, e))
            })?;
        } else if file_path.is_dir() {
            match fs::remove_dir(&file_path) {
                Ok(_) => {}
                Err(e) if e.raw_os_error() == Some(145) || e.raw_os_error() == Some(39) => {
                    continue;
                }
                Err(e) => {
                    return Err(UninstallPluginError::Unknown(format!(
                        "Failed to remove directory {}: {}",
                        file_str, e
                    )))
                }
            }
        }
    }

    clear_manifest(&app_handle, "ConfigurationManager")
        .map_err(|e| UninstallPluginError::Unknown(e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{is_bdx_archive, numeric_browndustx_version, select_browndustx_release, Release, ReleaseAsset, BROWNDUSTX_RELEASES_BASE};
    use std::io::{Cursor, Write};
    use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

    fn release(tag: &str, signed: bool) -> Release {
        let archive = format!("BrownDustX-{}.zip", tag.trim_start_matches('v'));
        let asset = |name: &str| ReleaseAsset {
            name: name.into(),
            browser_download_url: format!("{BROWNDUSTX_RELEASES_BASE}/{tag}/{name}"),
        };
        let mut assets = vec![asset(&archive)];
        if signed { assets.push(asset(&format!("{archive}.sig"))); }
        Release { tag_name: tag.into(), draft: false, prerelease: false, assets }
    }

    #[test]
    fn latest_integrated_and_component_releases_do_not_block_signed_bdx_updates() {
        // Mirrors the public release metadata observed on 2026-12-28. The
        // newer integrated ZIP has no signature and uses a different layout.
        let releases = [
            release("v2.41.13.1-integrated", false),
            release("skins-v0.2.2", true),
            release("v2.41.13.1", true),
            release("dating-v0.5.6", true),
            release("v2.41.12.1", true),
        ];
        let chosen = select_browndustx_release(&releases, "2.41.12.1").unwrap().unwrap();
        assert_eq!(chosen.version, "2.41.13.1");
        assert_eq!(chosen.asset_url, format!("{BROWNDUSTX_RELEASES_BASE}/v2.41.13.1/BrownDustX-2.41.13.1.zip"));
        assert_eq!(chosen.signature_url, format!("{}.sig", chosen.asset_url));
        assert!(select_browndustx_release(&releases, "2.41.13.1").unwrap().is_none());
        assert!(select_browndustx_release(&releases, "2.41.14.1").unwrap().is_none());
    }

    #[test]
    fn bdx_selection_rejects_invalid_tags_and_missing_or_misdirected_assets() {
        let mut bad_url = release("v2.41.17.1", true);
        bad_url.assets[1].browser_download_url = "https://example.invalid/BrownDustX-2.41.17.1.zip.sig".into();
        let mut bad_zip_url = release("v2.41.16.1", true);
        bad_zip_url.assets[0].browser_download_url = "https://example.invalid/BrownDustX-2.41.16.1.zip".into();
        let mut wrong_asset = release("v2.41.18.1", true);
        wrong_asset.assets[0].name = "BDX.zip".into();
        let mut draft = release("v2.41.19.1", true);
        draft.draft = true;
        let mut prerelease = release("v2.41.20.1", true);
        prerelease.prerelease = true;
        let rejected = [
            release("v2.41.99.1", false),
            release("v2.41.99.1-integrated", true),
            release("v2.41.bad.1", true),
            release("v2.41.+1.1", true),
            release("v2..1", true),
            release("v2.41.13.1.2", true),
            release("v18446744073709551616.41.1", true),
            release("v2.41", true),
            draft, prerelease, bad_url, bad_zip_url, wrong_asset,
        ];
        assert!(select_browndustx_release(&rejected, "2.41.12.1").is_err());
        assert!(!numeric_browndustx_version("2.41.13.1-integrated"));
        assert!(select_browndustx_release(&[release("v2.41.12.1", true)], "unknown").is_err());
    }

    #[test]
    fn bdx_selection_uses_numeric_order_and_accepts_three_components() {
        let releases = [release("v2.41.9.12", true), release("v2.41.10", true)];
        let chosen = select_browndustx_release(&releases, "2.41.9").unwrap().unwrap();
        assert_eq!(chosen.version, "2.41.10");
    }

    #[test]
    fn validates_browndustx_release_archive_layout() {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut writer = ZipWriter::new(&mut buf);
            let options = SimpleFileOptions::default();
            writer.add_directory("BepInEx/plugins/BrownDustX/resources/", options).unwrap();
            writer.start_file("BepInEx/plugins/BrownDustX/lynesth.bd2.browndustx.dll", options).unwrap();
            writer.write_all(b"dll").unwrap();
            writer.start_file("BepInEx/plugins/BrownDustX/K4os.Compression.LZ4.dll", options).unwrap();
            writer.write_all(b"lz4").unwrap();
            writer.finish().unwrap();
        }
        buf.set_position(0);
        let mut archive = ZipArchive::new(buf).unwrap();
        assert!(is_bdx_archive(&mut archive));
    }
}
