use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use super::bundled_plugins::{lock_installation, require_game_closed};
use crate::utils::archive::{check_destination, relative_name, Extraction};
use serde::Serialize;
use serde_json::{Map, Value};
use tauri::Manager;

use crate::utils::{
    files::cleanup_empty_dirs,
    misc::{compare_versions, get_dll_version},
};

static BROWNDUSTX_UPDATE: tokio::sync::Mutex<Option<(PathBuf, Instant)>> =
    tokio::sync::Mutex::const_new(None);
const BROWNDUSTX_RELEASES_API: &str =
    "https://api.github.com/repos/LLsetnow/BrownDustPlugin/releases?per_page=100";
const BROWNDUSTX_RELEASES_BASE: &str = "https://github.com/LLsetnow/BrownDustPlugin/releases/download";
const BROWNDUSTX_MAX_PACKAGE: usize = 8 * 1024 * 1024;
const BROWNDUSTX_MAX_SIGNATURE: usize = 64 * 1024;
const BROWNDUSTX_UPDATE_CHECK_INTERVAL: Duration = Duration::from_secs(300);

const BEPINEX_COMMON_FILES: [&str; 2] = ["BepInEx/core/BepInEx.dll", "winhttp.dll"];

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

type Manifest = Map<String, Value>;

fn load_manifest(path: &Path) -> Result<Manifest, String> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Manifest::new()),
        Err(e) => Err(e.to_string()),
    }
}

// All writers (including legacy migration) hold INSTALL_LOCK. Never replace an
// unreadable manifest with an empty one, or truncate it before a successful write.
fn save_manifest(path: &Path, manifest: &Manifest) -> Result<(), String> {
    crate::utils::files::write_json_atomic(path, manifest).map_err(|e| e.to_string())
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Component {
    Framework,
    BrownDustX,
    ConfigurationManager,
}

use Component::*;

impl Component {
    fn name(self) -> &'static str {
        match self {
            Framework => "BepInEx",
            BrownDustX => "BrownDustX",
            ConfigurationManager => "ConfigurationManager",
        }
    }

    fn dll(self) -> &'static str {
        match self {
            Framework => BEPINEX_COMMON_FILES[0],
            BrownDustX => BDX_COMMON_FILES[0],
            ConfigurationManager => CONFIGMANAGER_COMMON_FILES[0],
        }
    }

    fn legacy(self) -> &'static str {
        match self {
            Framework => "BepInEx/.bd2mm_bepinex_manifest.json",
            BrownDustX => "BepInEx/plugins/BrownDustX/.bd2mm_bdx_manifest.json",
            ConfigurationManager => "BepInEx/plugins/ConfigurationManager/.bd2mm_configmanager_manifest.json",
        }
    }

    fn owns(self, name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        match self {
            Framework => {
                matches!(
                    lower.as_str(),
                    "winhttp.dll" | "doorstop_config.ini" | ".doorstop_version" | "changelog.txt"
                ) || lower.starts_with("bepinex/core/")
            }
            BrownDustX => lower
                .strip_prefix("bepinex/plugins/browndustx/")
                .is_some_and(|file| {
                    matches!(
                        file,
                        "version.txt" | "k4os.compression.lz4.dll" | "lynesth.bd2.browndustx.dll"
                    ) || file.starts_with("resources/")
                        || file.starts_with("volumes/")
                }),
            ConfigurationManager => lower.starts_with("bepinex/plugins/configurationmanager/"),
        }
    }
}

fn record_key(component: Component, game: &Path) -> String {
    format!("{}@{}", component.name(), game.display())
}

fn set_record(manifest: &mut Manifest, component: Component, game: &Path, value: Value) {
    // Retain the last record under its traditional name for older readers.
    if let Some(previous) = manifest.insert(component.name().into(), value) {
        if let Some(root) = previous.get("root").and_then(Value::as_str).map(Path::new) {
            if root != game {
                manifest.insert(record_key(component, root), previous);
            }
        }
    }
    manifest.remove(&record_key(component, game));
}

fn record_for<'a>(manifest: &'a Manifest, component: Component, game: &Path) -> Option<&'a Manifest> {
    let record = manifest
        .get(&record_key(component, game))
        .or_else(|| manifest.get(component.name()))?
        .as_object()?;
    if let Some(root) = record.get("root") {
        if root.as_str().map(Path::new) != Some(game) {
            return None;
        }
    }
    Some(record)
}

// Status probes never modify game files. Old manifests are read in place and
// retired only as part of a successful install or uninstall.
fn component_record(manifest: &Manifest, component: Component, game: &Path) -> Result<Manifest, String> {
    if let Some(record) = record_for(manifest, component, game) {
        return Ok(record.clone());
    }
    check_destination(game, component.legacy()).map_err(|e| e.to_string())?;
    let mut legacy = load_manifest(&game.join(component.legacy()))?;
    if let Some(files) = legacy.remove("installed_files") {
        legacy.insert("files".into(), files);
    }
    Ok(legacy)
}

pub(super) fn read_manifest(
    app: &tauri::AppHandle,
    game: &Path,
    component: Component,
) -> Result<Manifest, String> {
    component_record(&load_manifest(&manifest_path(app)?)?, component, game)
}

fn removal_files(
    game: &Path,
    component: Component,
    record: &Manifest,
    version: Option<&str>,
) -> Result<Vec<String>, String> {
    let entries = record
        .get("files")
        .and_then(Value::as_array)
        .ok_or("ManifestNotFound")?;
    if version.is_none() || version != record.get("version").and_then(Value::as_str) {
        return Err("VersionMismatch".into());
    }
    let mut files = Vec::new();
    for entry in entries {
        let name = relative_name(entry.as_str().ok_or("InvalidArchive")?).map_err(|_| "InvalidArchive")?;
        // Legacy manifests also listed ancestor directories and user mods.
        // Only regular, component-owned files may be removed.
        if !component.owns(&name) {
            continue;
        }
        check_destination(game, &name).map_err(|_| "InvalidArchive")?;
        if game.join(&name).is_file() {
            files.push(name);
        }
    }
    if !files.iter().any(|name| name == component.dll()) {
        return Err("ManifestNotFound".into());
    }
    Ok(files)
}

// Move originals aside on the same volume. A manifest write is the last step.
// A failed rollback must never allow TempDir::drop to delete the only backup.
fn apply_files(
    game: &Path,
    files: &[String],
    staged: Option<&Path>,
    save: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    for file in files {
        check_destination(game, file).map_err(|_| "InvalidArchive")?;
    }
    let backup = tempfile::tempdir_in(game).map_err(|e| e.to_string())?;
    let mut moved = Vec::new();
    let mut placed = Vec::new();
    let mut apply = || -> std::io::Result<()> {
        for file in files {
            let dst = game.join(file);
            if dst.try_exists()? {
                if !dst.is_file() {
                    return Err(std::io::ErrorKind::AlreadyExists.into());
                }
                let saved = backup.path().join(file);
                fs::create_dir_all(saved.parent().ok_or(std::io::ErrorKind::InvalidInput)?)?;
                fs::rename(&dst, &saved)?;
                moved.push((saved, dst.clone()));
            }
            if let Some(stage) = staged {
                fs::create_dir_all(dst.parent().ok_or(std::io::ErrorKind::InvalidInput)?)?;
                fs::rename(stage.join(file), &dst)?;
                placed.push(dst);
            }
        }
        Ok(())
    };
    if let Err(error) = apply().map_err(|e| e.to_string()).and_then(|_| save()) {
        let mut incomplete = false;
        for file in placed.iter().rev() {
            incomplete |= fs::remove_file(file).is_err();
        }
        for (saved, dst) in moved.iter().rev() {
            incomplete |= fs::rename(saved, dst).is_err();
        }
        if incomplete {
            return Err(format!(
                "RollbackIncomplete: {} ({error})",
                backup.keep().display()
            ));
        }
        return Err(error);
    }
    Ok(())
}

fn remove_component(app: &tauri::AppHandle, game: &PathBuf, component: Component) -> Result<(), String> {
    let path = manifest_path(app)?;
    let mut manifest = load_manifest(&path)?;
    let record = component_record(&manifest, component, game)?;
    check_destination(game, component.dll()).map_err(|_| "InvalidArchive")?;
    let version = get_dll_version(&game.join(component.dll()));
    let files = removal_files(game, component, &record, version.as_deref())?;
    if manifest.remove(&record_key(component, game)).is_none()
        && record_for(&manifest, component, game).is_some()
    {
        manifest.remove(component.name());
    }
    apply_files(game, &files, None, || save_manifest(&path, &manifest))?;
    retire_legacy(game, component);
    cleanup_empty_dirs(game, &files);
    Ok(())
}

fn retire_legacy(game: &Path, component: Component) {
    if check_destination(game, component.legacy()).is_ok() {
        let _ = fs::remove_file(game.join(component.legacy()));
    }
}

pub fn is_bepinex_archive<R: std::io::Read + std::io::Seek>(archive: &mut zip::ZipArchive<R>) -> bool {
    BEPINEX_COMMON_FILES.iter().all(|f| archive.by_name(f).is_ok())
}

pub fn is_bdx_archive<R: std::io::Read + std::io::Seek>(archive: &mut zip::ZipArchive<R>) -> bool {
    BDX_COMMON_FILES.iter().all(|f| archive.by_name(f).is_ok())
}

pub fn is_configmanager_archive<R: std::io::Read + std::io::Seek>(archive: &mut zip::ZipArchive<R>) -> bool {
    CONFIGMANAGER_COMMON_FILES
        .iter()
        .all(|f| archive.by_name(f).is_ok())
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

fn validate_target(app: &tauri::AppHandle, game: &Path) -> Result<(), String> {
    let state = app.state::<crate::AppState>();
    let config = state.config.lock().map_err(|e| e.to_string())?;
    if config.game_directory.as_deref().map(Path::new) != Some(game)
        || !super::commands::is_valid_game_path(game)
    {
        return Err("GamePathNotSet".into());
    }
    require_game_closed()
}

fn stage_component<R: std::io::Read + std::io::Seek>(
    component: Component,
    source: R,
    stage: &Path,
    expected: Option<&str>,
) -> Result<(Vec<String>, String), InstallPluginError> {
    let invalid = || InstallPluginError::InvalidPluginArchive(component.name().into());
    let mut archive = zip::ZipArchive::new(source).map_err(|_| invalid())?;
    let valid = match component {
        Framework => is_bepinex_archive(&mut archive),
        BrownDustX => is_bdx_archive(&mut archive),
        ConfigurationManager => is_configmanager_archive(&mut archive),
    };
    if !valid {
        return Err(invalid());
    }
    let mut files = Extraction::new(stage)
        .unzip(&mut archive)
        .map_err(|e| InstallPluginError::ExtractionFailed(e.to_string()))?;
    if !files.iter().all(|file| component.owns(file)) || !files.iter().any(|f| f == component.dll()) {
        return Err(invalid());
    }
    let version = get_dll_version(&stage.join(component.dll())).unwrap_or_else(|| "unknown".into());
    if let Some(expected) = expected {
        if !numeric_browndustx_version(&version) || !compare_versions(&version, expected).is_eq() {
            return Err(InstallPluginError::Unknown("VersionMismatch".into()));
        }
    }
    files.sort_by_key(|name| name == component.dll());
    Ok((files, version))
}

fn deploy<R: std::io::Read + std::io::Seek>(
    app: &tauri::AppHandle,
    game: &Path,
    component: Component,
    source: R,
    expected: Option<&str>,
) -> Result<(), InstallPluginError> {
    let path = manifest_path(app).map_err(InstallPluginError::Unknown)?;
    let mut manifest = load_manifest(&path).map_err(InstallPluginError::Unknown)?;
    let stage =
        tempfile::tempdir_in(game).map_err(|e| InstallPluginError::ExtractionFailed(e.to_string()))?;
    let (mut files, version) = stage_component(component, source, stage.path(), expected)?;
    if component == Framework {
        // Leave pre-existing user configuration and documentation unowned.
        files.retain(|f| {
            !matches!(
                f.to_ascii_lowercase().as_str(),
                "doorstop_config.ini" | "changelog.txt"
            ) || !game.join(f).exists()
        });
    }
    require_game_closed().map_err(InstallPluginError::Unknown)?;
    set_record(
        &mut manifest,
        component,
        game,
        serde_json::json!({
            "version": version, "files": files, "root": game
        }),
    );
    apply_files(game, &files, Some(stage.path()), || {
        save_manifest(&path, &manifest)
    })
    .map_err(InstallPluginError::Unknown)?;
    retire_legacy(game, component);
    Ok(())
}

fn allowed_release_url(component: Component, raw: &str) -> bool {
    let repo = match component {
        Framework => "BepInEx/BepInEx",
        ConfigurationManager => "BepInEx/BepInEx.ConfigurationManager",
        BrownDustX => return false, // exact signed release lookup below
    };
    let prefix = format!("https://github.com/{repo}/releases/download/");
    let Some((head, tail)) = raw.split_at_checked(prefix.len()) else {
        return false;
    };
    let Some((tag, file)) = tail.split_once('/') else {
        return false;
    };
    head.eq_ignore_ascii_case(&prefix)
        && !tag.is_empty()
        && !matches!(tag, "." | "..")
        && file.ends_with(".zip")
        && !file.contains('/')
        && tail
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./+".contains(&b))
}

async fn download_component(
    component: Component,
    url: &str,
) -> Result<(Vec<u8>, Option<String>), InstallPluginError> {
    if component == BrownDustX {
        let release = browndustx_releases()
            .await
            .map_err(InstallPluginError::DownloadFailed)?
            .iter()
            .filter_map(Release::signed_browndustx)
            .find(|r| r.asset_url == url)
            .ok_or_else(|| InstallPluginError::InvalidPluginArchive("PluginReleaseChanged".into()))?;
        let bytes = download_signed_browndustx_release(&release)
            .await
            .map_err(InstallPluginError::DownloadFailed)?;
        return Ok((bytes, Some(release.version)));
    }
    if !allowed_release_url(component, url) {
        return Err(InstallPluginError::InvalidPluginArchive("InvalidArchive".into()));
    }
    let response = release_client(Duration::from_secs(90))
        .map_err(InstallPluginError::DownloadFailed)?
        .get(url)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|e| InstallPluginError::DownloadFailed(e.without_url().to_string()))?;
    let bytes = super::plugin_releases::read_limited(response, 64 * 1024 * 1024)
        .await
        .map_err(InstallPluginError::DownloadFailed)?;
    Ok((bytes, None))
}

fn release_client(timeout: Duration) -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(timeout)
        .user_agent("BD2ModManager")
        .https_only(true)
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() < 5
                && matches!(
                    attempt.url().host_str(),
                    Some(
                        "github.com"
                            | "release-assets.githubusercontent.com"
                            | "objects.githubusercontent.com"
                    )
                )
            {
                attempt.follow()
            } else {
                attempt.error("InvalidReleaseRedirect")
            }
        }))
        .build()
        .map_err(|e| e.to_string())
}

pub(super) async fn install_component(
    app: tauri::AppHandle,
    game: PathBuf,
    component: Component,
    path: Option<PathBuf>,
    url: Option<String>,
) -> Result<(), InstallPluginError> {
    let download = match (&path, url) {
        (None, Some(url)) => Some(download_component(component, &url).await?),
        (Some(_), None) => None,
        _ => return Err(InstallPluginError::InvalidPluginArchive("InvalidArchive".into())),
    };
    tokio::task::spawn_blocking(move || {
        let _operation = lock_installation().map_err(InstallPluginError::Unknown)?;
        validate_target(&app, &game).map_err(InstallPluginError::Unknown)?;
        if component != Framework && !check_bepinex_installed(&game) {
            return Err(InstallPluginError::BepInExNotInstalled);
        }
        if game.join(component.dll()).exists() {
            return Err(InstallPluginError::PluginAlreadyInstalled);
        }
        if let Some((bytes, expected)) = download {
            deploy(
                &app,
                &game,
                component,
                std::io::Cursor::new(bytes),
                expected.as_deref(),
            )
        } else {
            let file = fs::File::open(path.ok_or(InstallPluginError::GamePathNotSet)?)
                .map_err(|e| InstallPluginError::ArchiveNotFound(e.to_string()))?;
            deploy(&app, &game, component, file, None)
        }
    })
    .await
    .map_err(|e| InstallPluginError::ExtractionFailed(e.to_string()))?
}

impl From<InstallPluginError> for InstallBepInExError {
    fn from(error: InstallPluginError) -> Self {
        match error {
            InstallPluginError::PluginAlreadyInstalled => Self::BepInExAlreadyInstalled,
            InstallPluginError::InvalidPluginArchive(s) => Self::InvalidBepInExArchive(s),
            InstallPluginError::DownloadFailed(s) => Self::DownloadFailed(s),
            InstallPluginError::ExtractionFailed(s) => Self::ExtractionFailed(s),
            InstallPluginError::ArchiveNotFound(s) => Self::ArchiveNotFound(s),
            InstallPluginError::Unknown(s) => Self::Unknown(s),
            _ => Self::GamePathNotSet,
        }
    }
}

pub(super) async fn uninstall_bepinex(
    app_handle: &tauri::AppHandle,
    game_path: &PathBuf,
) -> Result<(), UninstallBepInExError> {
    let _operation = lock_installation().map_err(UninstallBepInExError::Unknown)?;
    validate_target(app_handle, game_path).map_err(UninstallBepInExError::Unknown)?;
    if !check_bepinex_installed(&game_path) {
        return Err(UninstallBepInExError::BepInExNotInstalled);
    }

    let installed_plugins = dependent_plugins(game_path);
    if !installed_plugins.is_empty() {
        return Err(UninstallBepInExError::PluginsStillInstalled(installed_plugins));
    }
    remove_component(app_handle, game_path, Framework).map_err(|e| {
        if e == "ManifestNotFound" {
            UninstallBepInExError::ManifestNotFound
        } else {
            UninstallBepInExError::Unknown(e)
        }
    })
}

pub(super) fn dependent_plugins(game_path: &PathBuf) -> Vec<String> {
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
    for plugin in [
        super::plugin_releases::Plugin::Dating,
        super::plugin_releases::Plugin::Skins,
    ] {
        if plugin.installed(game_path) {
            installed_plugins.push(plugin.id().to_owned());
        }
    }
    installed_plugins
}

pub(super) async fn uninstall_plugin(
    app: &tauri::AppHandle,
    game: &PathBuf,
    component: Component,
) -> Result<(), UninstallPluginError> {
    let _operation = lock_installation().map_err(UninstallPluginError::Unknown)?;
    validate_target(app, game).map_err(UninstallPluginError::Unknown)?;
    if !game.join(component.dll()).is_file() {
        return Err(UninstallPluginError::PluginNotInstalled);
    }
    remove_component(app, game, component).map_err(|e| {
        if e == "ManifestNotFound" {
            UninstallPluginError::ManifestNotFound
        } else {
            UninstallPluginError::Unknown(e)
        }
    })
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
    (3..=4).contains(&parts.len())
        && parts.iter().all(|part| {
            !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()) && part.parse::<u64>().is_ok()
        })
}

impl Release {
    fn signed_browndustx(&self) -> Option<BrownDustXRelease> {
        if self.draft || self.prerelease {
            return None;
        }
        let version = self.tag_name.strip_prefix('v')?;
        if !numeric_browndustx_version(version) {
            return None;
        }
        let expected = format!("BrownDustX-{version}.zip");
        let signature = format!("{expected}.sig");
        let asset_url = format!("{BROWNDUSTX_RELEASES_BASE}/{}/{expected}", self.tag_name);
        let signature_url = format!("{BROWNDUSTX_RELEASES_BASE}/{}/{signature}", self.tag_name);
        if !self
            .assets
            .iter()
            .any(|asset| asset.name == expected && asset.browser_download_url == asset_url)
            || !self
                .assets
                .iter()
                .any(|asset| asset.name == signature && asset.browser_download_url == signature_url)
        {
            return None;
        }
        Some(BrownDustXRelease {
            version: version.into(),
            asset_url,
            signature_url,
        })
    }
}

fn select_browndustx_release(
    releases: &[Release],
    installed: &str,
) -> Result<Option<BrownDustXRelease>, String> {
    if !numeric_browndustx_version(installed) {
        return Err("Invalid installed BrownDustX version".into());
    }
    let latest = releases
        .iter()
        .filter_map(Release::signed_browndustx)
        .max_by(|first, second| compare_versions(&first.version, &second.version))
        .ok_or("No signed stable BrownDustX release found")?;
    Ok(compare_versions(&latest.version, installed)
        .is_gt()
        .then_some(latest))
}

pub(crate) async fn check_browndustx_update(
    game_path: &PathBuf,
) -> Result<Option<BrownDustXRelease>, String> {
    let Some(installed) = get_dll_version(&game_path.join(BDX_COMMON_FILES[0])) else {
        return Ok(None);
    };
    select_browndustx_release(&browndustx_releases().await?, &installed)
}

async fn browndustx_releases() -> Result<Vec<Release>, String> {
    let client = release_client(Duration::from_secs(15))?;
    let response = client
        .get(BROWNDUSTX_RELEASES_API)
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|error| error.to_string())?;
    let index = super::plugin_releases::read_limited(response, BROWNDUSTX_MAX_PACKAGE).await?;
    serde_json::from_slice(&index).map_err(|e| e.to_string())
}

async fn download_signed_browndustx_release(release: &BrownDustXRelease) -> Result<Vec<u8>, String> {
    let client = release_client(Duration::from_secs(90))?;
    let download = |url: String, limit: usize| {
        let client = client.clone();
        async move {
            let response = client
                .get(url)
                .send()
                .await
                .and_then(reqwest::Response::error_for_status)
                .map_err(|error| error.without_url().to_string())?;
            super::plugin_releases::read_limited(response, limit).await
        }
    };
    let (bytes, signature) = tokio::try_join!(
        download(release.asset_url.clone(), BROWNDUSTX_MAX_PACKAGE),
        download(release.signature_url.clone(), BROWNDUSTX_MAX_SIGNATURE),
    )?;
    super::plugin_releases::verify_signature(
        &bytes,
        &signature,
        include_bytes!("../../data/plugin-signing.pub"),
    )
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
    if !check_bdx_plugin_installed(game) {
        return Ok(false);
    }
    super::bundled_plugins::require_game_closed()?;
    if automatic {
        if last_check
            .as_ref()
            .is_some_and(|(path, time)| path == game && time.elapsed() < BROWNDUSTX_UPDATE_CHECK_INTERVAL)
        {
            return Ok(false);
        }
        *last_check = Some((game.clone(), Instant::now()));
    }
    let Some(release) = check_browndustx_update(game).await? else {
        return Ok(false);
    };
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
        if !super::commands::is_valid_game_path(&game)
            || !check_bepinex_installed(&game)
            || !get_dll_version(&game.join(BDX_COMMON_FILES[0])).is_some_and(|installed| {
                numeric_browndustx_version(&installed)
                    && compare_versions(&release.version, &installed).is_gt()
            })
        {
            return Ok(false);
        }
        deploy(
            &app,
            &game,
            BrownDustX,
            std::io::Cursor::new(bytes),
            Some(&release.version),
        )
        .map_err(|error| error.to_string())?;
        Ok(true)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

    fn release(tag: &str, signed: bool) -> Release {
        let archive = format!("BrownDustX-{}.zip", tag.trim_start_matches('v'));
        let asset = |name: &str| ReleaseAsset {
            name: name.into(),
            browser_download_url: format!("{BROWNDUSTX_RELEASES_BASE}/{tag}/{name}"),
        };
        let mut assets = vec![asset(&archive)];
        if signed {
            assets.push(asset(&format!("{archive}.sig")));
        }
        Release {
            tag_name: tag.into(),
            draft: false,
            prerelease: false,
            assets,
        }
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
        let chosen = select_browndustx_release(&releases, "2.41.12.1")
            .unwrap()
            .unwrap();
        assert_eq!(chosen.version, "2.41.13.1");
        assert_eq!(
            chosen.asset_url,
            format!("{BROWNDUSTX_RELEASES_BASE}/v2.41.13.1/BrownDustX-2.41.13.1.zip")
        );
        assert_eq!(chosen.signature_url, format!("{}.sig", chosen.asset_url));
        assert!(select_browndustx_release(&releases, "2.41.13.1")
            .unwrap()
            .is_none());
        assert!(select_browndustx_release(&releases, "2.41.14.1")
            .unwrap()
            .is_none());
    }

    #[test]
    fn bdx_selection_rejects_invalid_tags_and_missing_or_misdirected_assets() {
        let mut bad_url = release("v2.41.17.1", true);
        bad_url.assets[1].browser_download_url =
            "https://example.invalid/BrownDustX-2.41.17.1.zip.sig".into();
        let mut bad_zip_url = release("v2.41.16.1", true);
        bad_zip_url.assets[0].browser_download_url =
            "https://example.invalid/BrownDustX-2.41.16.1.zip".into();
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
            draft,
            prerelease,
            bad_url,
            bad_zip_url,
            wrong_asset,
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
            writer
                .add_directory("BepInEx/plugins/BrownDustX/resources/", options)
                .unwrap();
            writer
                .start_file("BepInEx/plugins/BrownDustX/lynesth.bd2.browndustx.dll", options)
                .unwrap();
            writer.write_all(b"dll").unwrap();
            writer
                .start_file("BepInEx/plugins/BrownDustX/K4os.Compression.LZ4.dll", options)
                .unwrap();
            writer.write_all(b"lz4").unwrap();
            writer.finish().unwrap();
        }
        buf.set_position(0);
        let mut archive = ZipArchive::new(buf).unwrap();
        assert!(is_bdx_archive(&mut archive));
    }

    #[test]
    fn only_matching_github_release_assets_are_accepted() {
        let url = "https://github.com/BepInEx/BepInEx/releases/download/v5.4.22/BepInEx_x64_5.4.22.0.zip";
        assert!(allowed_release_url(Framework, url));
        assert!(!allowed_release_url(ConfigurationManager, url));
        assert!(!allowed_release_url(BrownDustX, url));
        assert!(!allowed_release_url(Framework, &url.replace("https:", "http:")));
        assert!(!allowed_release_url(Framework, &format!("{url}.sig")));
        assert!(allowed_release_url(ConfigurationManager,
            "https://github.com/BepInEx/BepInEx.ConfigurationManager/releases/download/v18.2/BepInEx.ConfigurationManager.zip"));
    }

    #[test]
    fn each_channel_keeps_its_manifest_and_invalid_json_survives() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("manifest.json");
        let mut manifest = Manifest::new();
        for root in ["pc", "pc2", "gpg", "pc"] {
            set_record(
                &mut manifest,
                Framework,
                Path::new(root),
                serde_json::json!({"root": root}),
            );
        }
        save_manifest(&path, &manifest).unwrap();
        let loaded = load_manifest(&path).unwrap();
        for root in ["pc", "pc2", "gpg"] {
            assert_eq!(
                record_for(&loaded, Framework, Path::new(root)).unwrap()["root"],
                root
            );
        }
        assert!(record_for(&loaded, Framework, Path::new("missing")).is_none());
        fs::write(&path, b"{").unwrap();
        assert!(load_manifest(&path).is_err());
        assert_eq!(fs::read(path).unwrap(), b"{");
    }

    #[test]
    fn uninstall_matches_dll_and_preserves_mods_and_other_components() {
        let tmp = tempfile::tempdir().unwrap();
        let game = tmp.path();
        let names = [
            BrownDustX.dll(),
            "BepInEx/plugins/BrownDustX/Mods/User/notes.txt",
            Framework.dll(),
        ];
        for name in names {
            let path = game.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"keep").unwrap();
        }
        let record = serde_json::json!({"version": "1.0", "files": names});
        let record = record.as_object().unwrap();
        for version in [None, Some("2.0")] {
            assert_eq!(
                removal_files(game, BrownDustX, record, version).unwrap_err(),
                "VersionMismatch"
            );
        }
        let files = removal_files(game, BrownDustX, record, Some("1.0")).unwrap();
        assert_eq!(files, [BrownDustX.dll()]);
        apply_files(game, &files, None, || Ok(())).unwrap();
        assert!(!game.join(names[0]).exists());
        assert!(game.join(names[1]).exists() && game.join(names[2]).exists());
    }

    #[test]
    fn install_and_uninstall_restore_files_on_manifest_failure() {
        let tmp = tempfile::tempdir().unwrap();
        let game = tmp.path();
        let stage = tempfile::tempdir_in(game).unwrap();
        fs::write(game.join("old"), b"original").unwrap();
        fs::write(stage.path().join("old"), b"replacement").unwrap();
        fs::write(stage.path().join("new"), b"new").unwrap();
        for src in [Some(stage.path()), None] {
            let result = apply_files(game, &["old".into(), "new".into()], src, || {
                Err("write failed".into())
            });
            assert_eq!(result.unwrap_err(), "write failed");
            assert_eq!(fs::read(game.join("old")).unwrap(), b"original");
            assert!(!game.join("new").exists());
        }
    }

    #[test]
    #[ignore = "requires a locally supplied signed BrownDustX release ZIP and sibling .sig"]
    fn signed_bdx_fixture() {
        let path = std::env::var("BD2_TEST_BDX_ZIP").unwrap();
        let bytes = fs::read(&path).unwrap();
        let signature = fs::read(format!("{path}.sig")).unwrap();
        let key = include_bytes!("../../data/plugin-signing.pub");
        crate::game::plugin_releases::verify_signature(&bytes, &signature, key).unwrap();
        let version = Path::new(&path)
            .file_stem()
            .unwrap()
            .to_str()
            .unwrap()
            .strip_prefix("BrownDustX-")
            .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let (files, _) = stage_component(BrownDustX, Cursor::new(&bytes), tmp.path(), Some(version)).unwrap();
        assert_eq!(files.last().unwrap(), BrownDustX.dll());
        let other = tempfile::tempdir().unwrap();
        assert!(
            matches!(stage_component(BrownDustX, Cursor::new(&bytes), other.path(), Some("0.0.0")),
            Err(InstallPluginError::Unknown(s)) if s == "VersionMismatch")
        );
        assert!(crate::game::plugin_releases::verify_signature(&bytes[1..], &signature, key).is_err());
    }
}
