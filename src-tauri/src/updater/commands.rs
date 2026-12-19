use crate::{
    updater::{self, game_data::GameDataUpdateError, mod_preview::ModPreviewUpdateError},
    utils::path::{bundled_tool_path, get_mod_preview_path, mod_preview_launch_path},
};
use log::{debug, info};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use tauri::ipc::Channel;
use tauri::AppHandle;
#[cfg(not(feature = "portable"))]
use tauri::State;
use tauri_plugin_updater::Update;

mod portable {
    use log::info;
    use semver::Version;
    use serde::{Deserialize, Serialize};
    use tauri::AppHandle;

    use crate::updater::commands::get_app_version;

    const RELEASES_URL: &str = "https://api.github.com/repos/LLsetnow/BD2ModManager/releases/latest";

    #[derive(Debug, Deserialize)]
    struct GitHubRelease {
        tag_name: String,
        html_url: String,
        changelog: Option<Vec<String>>,
        body: Option<String>,
    }

    #[derive(Debug, Deserialize, Clone, Serialize)]
    struct UpdateInfo {
        version: String,
        download_url: String,
    }

    pub(super) async fn fetch_app_latest_version(
        app: &AppHandle,
        channel: &str
    ) -> Result<(Version, String, Vec<String>), String> {
        let current_version = get_app_version(&app);
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|e| format!("Failed to build HTTP client: {e}"))?;

        let release: GitHubRelease = client
            .get(RELEASES_URL)
            .header("Accept", "application/json")
            .header("User-Agent", "BD2ModManager-Local")
            .header("X-Manager-Version", current_version)
            .header("X-Manager-Platform", std::env::consts::OS)
            .header("X-Manager-Portable", "true")
            .header("X-Manager-Channel", channel)
            .send()
            .await
            .map_err(|e| format!("Request failed: {e}"))?
            .json()
            .await
            .map_err(|e| format!("Invalid JSON: {e}"))?;

        let latest_version = release.tag_name.trim_start_matches('v');
        let html_url = release.html_url.clone();
        info!("Latest version: {latest_version}, URL: {html_url}");
        let version =
            Version::parse(latest_version).map_err(|e| format!("Invalid remote version: {e}"))?;
        let changelog = release.changelog.unwrap_or_else(|| release.body.unwrap_or_default().lines().map(str::to_owned).collect());
        Ok((version, html_url, changelog))
    }
}

#[derive(Clone, Serialize)]
#[serde(tag = "event", content = "data", rename_all_fields = "camelCase")]
pub enum DownloadEvent {
    #[serde(rename_all = "camelCase")]
    Started {
        total_size: Option<u64>,
    },
    #[serde(rename_all = "camelCase")]
    Progress {
        chunk_length: usize,
    },
    Finished,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateMetadata {
    version_available: String,
    current_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    download_url: Option<String>,
    changelog: Option<Vec<String>>,
    is_update_recommended: bool,
}

#[derive(Debug, Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct ModPreviewUpdateMetadata {
    version_available: String,
    current_version: String,
    download_url: String,
}

#[derive(Debug, thiserror::Error)]
pub enum AppUpdateError {
    #[error(transparent)]
    Updater(#[from] tauri_plugin_updater::Error),
    #[error("there is no pending update")]
    NoPendingUpdate,
    #[error("update was not downloaded")]
    UpdateNotDownloaded,
    #[error("update check failed: {0}")]
    CheckFailed(String),
}

impl Serialize for AppUpdateError {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.to_string().as_str())
    }
}

// Update, Bytes
pub struct PendingUpdate(pub Mutex<Option<(Update, Option<Vec<u8>>)>>);
pub type AppUpdateResult<T> = std::result::Result<T, AppUpdateError>;

pub fn get_app_version(app: &AppHandle) -> String {
    app.package_info().version.to_string()
}

#[tauri::command]
pub fn get_mod_preview_version(app_handle: AppHandle) -> Option<String> {
    updater::mod_preview::get_mod_preview_version(app_handle)
}

#[tauri::command]
pub fn is_mod_preview_installed(app_handle: AppHandle, state: tauri::State<'_, crate::AppState>) -> bool {
    if state.config.lock().is_ok_and(|config| config.debug_mode.mod_preview_dev_mode()) {
        return get_mod_preview_version(app_handle).is_some();
    }
    mod_preview_launch_path(&app_handle).is_some_and(|path| path.is_file())
}

#[tauri::command]
pub async fn check_for_mod_preview_update(
    app_handle: AppHandle,
) -> Result<Option<ModPreviewUpdateMetadata>, ModPreviewUpdateError> {

    let update = updater::mod_preview::check_for_update(&app_handle).await?;

    let current_version =
        updater::mod_preview::get_mod_preview_version(app_handle).unwrap_or_default();

    if let Some(update) = update {
        debug!(
            "Checked for mod preview update: latest version {}, download URL: {}",
            update.version, update.download_url
        );
        info!(
            "Mod preview update available: version {}, URL: {}",
            update.version, update.download_url
        );

        return Ok(Some(ModPreviewUpdateMetadata {
            version_available: update.version,
            current_version,
            download_url: update.download_url,
        }));
    }

    Ok(None)
}

static MOD_PREVIEW_DOWNLOAD: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tauri::command]
pub async fn download_mod_preview(
    app_handle: AppHandle,
    state: tauri::State<'_, crate::AppState>,
    on_event: Channel<DownloadEvent>,
    automatic: Option<bool>,
    expected_version: Option<String>,
) -> Result<bool, ModPreviewUpdateError> {
    let _download = MOD_PREVIEW_DOWNLOAD.lock().await;
    if automatic == Some(true) {
        let enabled = state.config.lock().is_ok_and(|config| config.auto_update_mod_preview);
        if !enabled || !mod_preview_launch_path(&app_handle).is_some_and(|path| path.is_file()) {
            return Ok(false);
        }
    }
    let Some(update) = updater::mod_preview::check_for_update(&app_handle).await? else {
        return Ok(false);
    };
    if expected_version.is_some_and(|expected| expected != update.version) {
        return Err(ModPreviewUpdateError::CheckFailed { reason: "PluginReleaseChanged".into() });
    }
    let dest_path = mod_preview_launch_path(&app_handle)
        .ok_or(ModPreviewUpdateError::InstallationPathNotFound)?;
    let mut urls = Vec::with_capacity(2);
    urls.push(update.download_url.as_str());
    if let Some(api_url) = update.api_url.as_deref() {
        urls.push(api_url);
    }
    install_tool_release(dest_path, &urls, update.digest.as_deref(), on_event).await?;
    Ok(true)
}

#[tauri::command]
pub async fn install_mod_preview_from_file(
    app_handle: AppHandle,
    state: tauri::State<'_, crate::AppState>,
    path: std::path::PathBuf,
) -> Result<String, ModPreviewUpdateError> {
    let _download = MOD_PREVIEW_DOWNLOAD.lock().await;
    if state.config.lock().is_ok_and(|config| config.debug_mode.mod_preview_dev_mode()) {
        return Err(ModPreviewUpdateError::CheckFailed { reason: "ToolDeveloperMode".into() });
    }
    tokio::task::spawn_blocking(move || {
        updater::mod_preview::install_from_local_file(&app_handle, &path)
    })
    .await
    .map_err(|error| ModPreviewUpdateError::CheckFailed { reason: error.to_string() })?
}

#[tauri::command]
pub async fn uninstall_mod_preview(app: AppHandle, state: tauri::State<'_, crate::AppState>) -> Result<(), String> {
    let _operation = MOD_PREVIEW_DOWNLOAD.lock().await;
    if state.config.lock().map_err(|error| error.to_string())?.debug_mode.mod_preview_dev_mode() {
        return Err("ToolDeveloperMode".into());
    }
    remove_tool_files([get_mod_preview_path(&app), bundled_tool_path("BD2ModPreview.exe")])
}

pub(crate) fn remove_tool_files(paths: [Option<std::path::PathBuf>; 2]) -> Result<(), String> {
    for path in paths.into_iter().flatten() {
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                log::warn!("Could not remove {}: {error}", path.display());
                return Err("ToolRemovalFailed".into());
            }
        }
    }
    Ok(())
}

pub(crate) async fn install_tool_release(
    dest_path: std::path::PathBuf,
    download_urls: &[&str],
    digest: Option<&str>,
    on_event: Channel<DownloadEvent>,
) -> Result<(), ModPreviewUpdateError> {
    let callback: std::sync::Arc<dyn Fn(DownloadEvent) + Send + Sync> =
        std::sync::Arc::new(move |event| {
            let _ = on_event.send(event);
        });
    updater::download::install_tool_release_with_callback(dest_path, download_urls, digest, callback).await
}


#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GameDataResource {
    Characters,
    CharacterAssets,
}

#[derive(Debug, Serialize, Clone)]
pub struct GameDataDownloadProgress {
    pub percentage: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<u32>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "event", content = "data")]
pub enum GameDataEvent {
    Started,
    Updating {
        resource: String,
        percentage: u8,
        label: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        download: Option<GameDataDownloadProgress>,
    },
    Updated {
        resource: String,
        label: String,
    },
    Finished,
}

#[tauri::command]
pub async fn update_game_data(
    app_handle: AppHandle,
    state: tauri::State<'_, crate::AppState>,
    on_event: Channel<GameDataEvent>,
) -> Result<bool, GameDataUpdateError> {
    let (asset_root, game_directory, download_character_images) = {
        let config = state.config.lock().map_err(|error| GameDataUpdateError::CheckFailed(error.to_string()))?;
        (config.asset_library_path(), crate::utils::path::get_game_dir(&config), config.auto_download_game_data)
    };
    let game_version = game_directory.as_ref().and_then(crate::game::game::get_game_version);
    updater::game_data::update_game_data(app_handle, asset_root, game_version, download_character_images, on_event).await
}

#[cfg(feature = "portable")]
#[tauri::command]
pub async fn check_for_app_update(
    app_handle: AppHandle,
    dev_return_version: Option<String>,
) -> AppUpdateResult<Option<AppUpdateMetadata>> {
    let _ = dev_return_version;

    match portable::fetch_app_latest_version(&app_handle, "stable").await {
        Ok((latest_version, download_url, changelog)) => {
            let local_version = get_app_version(&app_handle);
            let local_ver = semver::Version::parse(&local_version)
                .map_err(|e| AppUpdateError::CheckFailed(format!("Invalid local version: {e}")))?;

            if latest_version <= local_ver {
                return Ok(None);
            }

            Ok(Some(AppUpdateMetadata {
                version_available: latest_version.to_string(),
                current_version: local_version,
                download_url: Some(download_url),
                changelog: Some(changelog),
                is_update_recommended: false,
            }))
        }
        Err(e) => Err(AppUpdateError::CheckFailed(e)),
    }
}

#[cfg(not(feature = "portable"))]
#[tauri::command]
pub async fn check_for_app_update(
    app_handle: AppHandle,
    pending_update: State<'_, PendingUpdate>,
    dev_return_version: Option<String>,
) -> AppUpdateResult<Option<AppUpdateMetadata>> {
    let _ = dev_return_version;

    let channel = "stable";

    // Local-version builds use the fork's Releases page because they are unsigned.
    let current_version = get_app_version(&app_handle);
    if current_version.contains("-local.") {
        let (latest, page, changelog) = portable::fetch_app_latest_version(&app_handle, channel).await
            .map_err(AppUpdateError::CheckFailed)?;
        let current = semver::Version::parse(&current_version).map_err(|e| AppUpdateError::CheckFailed(e.to_string()))?;
        return Ok((latest > current).then(|| AppUpdateMetadata {
            version_available: latest.to_string(), current_version, download_url: Some(page),
            changelog: Some(changelog), is_update_recommended: false,
        }));
    }

    use reqwest::header::{HeaderMap, HeaderValue};
    use tauri_plugin_updater::UpdaterExt;

    let mut headers = HeaderMap::new();
    headers.insert("X-Manager-Version", HeaderValue::from_str(&get_app_version(&app_handle)).unwrap());
    headers.insert("X-Manager-Platform", HeaderValue::from_str(std::env::consts::OS).unwrap());
    headers.insert("X-Manager-Portable", HeaderValue::from_static("false"));
    headers.insert("X-Manager-Channel", HeaderValue::from_static(channel));

    let update = app_handle
        .updater_builder()
        .timeout(std::time::Duration::from_secs(30))
        .headers(headers)
        .build()?
        .check()
        .await?;

    match update {
        None => Ok(None),
        Some(update) => {
            let metadata = AppUpdateMetadata {
                version_available: update.version.clone(),
                current_version: update.current_version.clone(),
                download_url: None,
                changelog: None,
                is_update_recommended: false,
            };

            // let bytes = update.download(|_, _| {}, || {}).await?;
            // *pending_update.0.lock().unwrap() = Some((update, bytes));
            *pending_update.0.lock().unwrap() = Some((update, None));

            Ok(Some(metadata))
        }
    }
}

#[cfg(not(feature = "portable"))]
#[tauri::command]
pub async fn download_app_update(
    pending_update: State<'_, PendingUpdate>,
    on_event: Channel<DownloadEvent>,
) -> AppUpdateResult<()> {
    #[cfg(debug_assertions)]
    {
        let _ = pending_update;

        const TOTAL_BYTES: usize = 200 * 1024 * 1024;
        const CHUNK_BYTES: usize = 512 * 1024;

        let _ = on_event.send(DownloadEvent::Started {
            total_size: Some(TOTAL_BYTES as u64),
        });

        let mut downloaded = 0;

        while downloaded < TOTAL_BYTES {
            let chunk_length = CHUNK_BYTES.min(TOTAL_BYTES - downloaded);

            tokio::time::sleep(std::time::Duration::from_millis(75)).await;
            let _ = on_event.send(DownloadEvent::Progress { chunk_length });

            downloaded += chunk_length;
        }

        let _ = on_event.send(DownloadEvent::Finished);
        Ok(())
    }

    #[cfg(not(debug_assertions))]
    {
        let Some((update, bytes)) = pending_update.0.lock().unwrap().take() else {
            return Err(AppUpdateError::NoPendingUpdate);
        };

        if bytes.is_some() {
            *pending_update.0.lock().unwrap() = Some((update, bytes));
            return Ok(());
        }

        let mut started = false;

        let result = update
            .download(
                |chunk_length, total_size| {
                    if !started {
                        let _ = on_event.send(DownloadEvent::Started { total_size });
                        started = true;
                    }

                    let _ = on_event.send(DownloadEvent::Progress { chunk_length });
                },
                || {
                    let _ = on_event.send(DownloadEvent::Finished);
                },
            )
            .await;

        match result {
            Ok(bytes) => {
                *pending_update.0.lock().unwrap() = Some((update, Some(bytes)));
                Ok(())
            }
            Err(error) => {
                *pending_update.0.lock().unwrap() = Some((update, None));
                Err(error.into())
            }
        }
    }
}

#[cfg(not(feature = "portable"))]
#[tauri::command]
pub async fn install_app_update(
    app_handle: AppHandle,
    pending_update: State<'_, PendingUpdate>,
) -> AppUpdateResult<()> {
    let Some((update, bytes)) = pending_update.0.lock().unwrap().take() else {
        return Err(AppUpdateError::NoPendingUpdate);
    };

    let Some(bytes) = bytes else {
        *pending_update.0.lock().unwrap() = Some((update, None));
        return Err(AppUpdateError::UpdateNotDownloaded);
    };

    // [TODO] add a way to check if the game is doing syncing to block the restart

    if let Err(error) = update.install(&bytes) {
        *pending_update.0.lock().unwrap() = Some((update, Some(bytes)));
        return Err(error.into());
    }

    app_handle.restart();
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameUpdateCheckResult {
    pub client: updater::game_client::GameClientStatus,
    pub resources: Option<updater::game_resources::GameResourcesStatus>,
    pub resources_error: Option<String>,
}

static GAME_UPDATE_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static GAME_UPDATE_CANCEL: std::sync::OnceLock<std::sync::Arc<std::sync::atomic::AtomicBool>> =
    std::sync::OnceLock::new();

fn game_update_cancel_flag() -> std::sync::Arc<std::sync::atomic::AtomicBool> {
    GAME_UPDATE_CANCEL
        .get_or_init(|| std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)))
        .clone()
}

fn game_dir_hint(state: &tauri::State<'_, crate::AppState>) -> Option<String> {
    state
        .config
        .lock()
        .ok()
        .and_then(|c| c.game_directory.clone())
}

#[tauri::command]
pub async fn check_game_update(
    state: tauri::State<'_, crate::AppState>,
    channel: Option<String>,
    include_resources: Option<bool>,
    resource_version: Option<String>,
    voice: Option<String>,
) -> Result<GameUpdateCheckResult, String> {
    let hint = game_dir_hint(&state);
    let parsed_channel = match channel
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
    {
        Some(raw) => updater::game_client::GameChannel::parse(Some(raw), hint.as_deref())?,
        None => updater::game_client::detect_installed_channel(hint.as_deref()),
    };
    let client = updater::game_client::check_client_status(parsed_channel).await?;

    let (resources, resources_error) = if include_resources.unwrap_or(true) {
        match updater::game_resources::check_resources_status(
            parsed_channel,
            resource_version.as_deref(),
            voice.as_deref(),
        )
        .await
        {
            Ok(res) => (Some(res), None),
            Err(err) => (None, Some(err)),
        }
    } else {
        (None, None)
    };

    Ok(GameUpdateCheckResult {
        client,
        resources,
        resources_error,
    })
}

#[tauri::command]
pub async fn run_game_client_update(
    app_handle: AppHandle,
    state: tauri::State<'_, crate::AppState>,
    channel: Option<String>,
    apply: Option<bool>,
    on_event: Channel<updater::game_client::GameUpdateEvent>,
) -> Result<updater::game_client::GameClientUpdateResult, String> {
    let _guard = GAME_UPDATE_LOCK
        .try_lock()
        .map_err(|_| "Another game update operation is already running.".to_string())?;
    let cancel = game_update_cancel_flag();
    cancel.store(false, std::sync::atomic::Ordering::Relaxed);

    let hint = game_dir_hint(&state);
    let parsed_channel =
        updater::game_client::GameChannel::parse(channel.as_deref(), hint.as_deref())?;
    let cache_dir = tauri::Manager::path(&app_handle)
        .app_data_dir()
        .map_err(|e| format!("Failed to resolve app data dir: {e}"))?
        .join("game-updater")
        .join("packages");

    updater::game_client::run_client_update(
        parsed_channel,
        cache_dir,
        apply.unwrap_or(true),
        cancel,
        move |event| {
            let _ = on_event.send(event);
        },
    )
    .await
}

#[tauri::command]
pub async fn run_game_resources_update(
    state: tauri::State<'_, crate::AppState>,
    channel: Option<String>,
    resource_version: Option<String>,
    voice: Option<String>,
    jobs: Option<usize>,
    on_event: Channel<updater::game_client::GameUpdateEvent>,
) -> Result<updater::game_resources::GameResourcesUpdateResult, String> {
    let _guard = GAME_UPDATE_LOCK
        .try_lock()
        .map_err(|_| "Another game update operation is already running.".to_string())?;
    let cancel = game_update_cancel_flag();
    cancel.store(false, std::sync::atomic::Ordering::Relaxed);

    let hint = game_dir_hint(&state);
    let parsed_channel =
        updater::game_client::GameChannel::parse(channel.as_deref(), hint.as_deref())?;

    updater::game_resources::run_resources_update(
        parsed_channel,
        resource_version.as_deref(),
        voice.as_deref(),
        jobs.unwrap_or(12),
        cancel,
        move |event| {
            let _ = on_event.send(event);
        },
    )
    .await
}

#[tauri::command]
pub fn cancel_game_update() -> Result<(), String> {
    game_update_cancel_flag().store(true, std::sync::atomic::Ordering::Relaxed);
    Ok(())
}

#[tauri::command]
pub async fn shared_cache_location(
    channel: String,
) -> Result<(std::path::PathBuf, std::path::PathBuf, bool), String> {
    let channel =
        updater::game_client::GameChannel::parse(Some(&channel), None).map_err(|_| "invalid")?;
    let (root, _) = updater::game_client::read_installed(channel).map_err(|_| "invalid")?;
    let (path, default) = updater::shared_cache::location(&root)?;
    Ok((path, default, updater::shared_cache::configured(&root)?))
}

#[tauri::command]
pub async fn set_shared_cache_location(
    channel: String,
    parent: Option<std::path::PathBuf>,
) -> Result<Option<std::path::PathBuf>, String> {
    let channel =
        updater::game_client::GameChannel::parse(Some(&channel), None).map_err(|_| "invalid")?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = GAME_UPDATE_LOCK.try_lock().map_err(|_| "busy")?;
        let (root, _) = updater::game_client::read_installed(channel).map_err(|_| "invalid")?;
        updater::shared_cache::change(&root, parent)
    })
    .await
    .map_err(|_| "io")?
}
