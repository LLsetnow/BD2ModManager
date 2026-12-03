use crate::{
    updater::{self, game_data::GameDataUpdateError, mod_preview::ModPreviewUpdateError},
    utils::path::mod_preview_launch_path,
};
use log::{debug, info};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use tauri::ipc::Channel;
use tauri::AppHandle;
#[cfg(not(feature = "portable"))]
use tauri::State;
use tauri_plugin_updater::Update;
use tokio::io::AsyncWriteExt;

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
    on_event: Channel<DownloadEvent>,
) -> Result<bool, ModPreviewUpdateError> {
    let _download = MOD_PREVIEW_DOWNLOAD.lock().await;
    let Some(update) = updater::mod_preview::check_for_update(&app_handle).await? else {
        return Ok(false);
    };
    let dest_path = mod_preview_launch_path(&app_handle)
        .ok_or(ModPreviewUpdateError::InstallationPathNotFound)?;
    install_tool_release(dest_path, &[update.download_url.as_str()], update.digest.as_deref(), on_event).await?;
    Ok(true)
}

fn format_error_chain(error: &(dyn std::error::Error + 'static)) -> String {
    let mut parts = vec![error.to_string()];
    let mut current = error.source();
    while let Some(source) = current {
        let text = source.to_string();
        if !parts.last().is_some_and(|prev| prev.contains(&text)) {
            parts.push(text);
        }
        current = source.source();
    }
    parts.join(": ")
}

pub(crate) async fn install_tool_release(
    dest_path: std::path::PathBuf,
    download_urls: &[&str],
    digest: Option<&str>,
    on_event: Channel<DownloadEvent>,
) -> Result<(), ModPreviewUpdateError> {
    use futures_util::StreamExt;
    use sha2::{Digest, Sha256};

    let download_path = dest_path.with_extension("exe.download");
    let expected_hash = digest
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .filter(|hash| hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or_else(|| ModPreviewUpdateError::CheckFailed {
            reason: "The release does not provide a SHA-256 hash".into(),
        })?;

    if let Some(parent) = dest_path.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(|source| {
            ModPreviewUpdateError::SaveFailed {
                path: parent.to_string_lossy().into_owned(), source,
            }
        })?;
    }

    // use a completed download
    let download_matches = match tokio::fs::read(&download_path).await {
        Ok(bytes) => format!("{:x}", Sha256::digest(&bytes)).eq_ignore_ascii_case(expected_hash),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(source) => return Err(ModPreviewUpdateError::SaveFailed {
            path: download_path.to_string_lossy().into_owned(), source,
        }),
    };

    if !download_matches {
        if download_urls.is_empty() {
            return Err(ModPreviewUpdateError::DownloadFailed {
                reason: "No download URL is available".into(),
            });
        }
        let client = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(20))
            .read_timeout(std::time::Duration::from_secs(30))
            .build()
            .map_err(|error| ModPreviewUpdateError::DownloadFailed {
                reason: format_error_chain(&error),
            })?;

        let max_attempts = 4usize;
        let mut last_error: Option<ModPreviewUpdateError> = None;
        for attempt in 0..max_attempts {
            let download_url = download_urls[attempt % download_urls.len()];
            if attempt > 0 {
                tokio::time::sleep(std::time::Duration::from_millis(800 * attempt as u64)).await;
            }
            let mut request = client
                .get(download_url)
                .header("User-Agent", "BD2ModManager");
            if download_url.starts_with("https://api.github.com/") {
                request = request.header("Accept", "application/octet-stream");
            }
            let response = match request.send().await.and_then(|response| response.error_for_status()) {
                Ok(response) => response,
                Err(error) => {
                    log::warn!(
                        "Tool download attempt {}/{} failed for {}: {}",
                        attempt + 1,
                        max_attempts,
                        download_url,
                        format_error_chain(&error)
                    );
                    last_error = Some(ModPreviewUpdateError::DownloadFailed {
                        reason: format_error_chain(&error),
                    });
                    continue;
                }
            };
            let _ = on_event.send(DownloadEvent::Started { total_size: response.content_length() });
            let mut file = tokio::fs::File::create(&download_path).await
                .map_err(|source| ModPreviewUpdateError::SaveFailed {
                    path: download_path.to_string_lossy().into_owned(), source,
                })?;
            let mut hash = Sha256::new();
            let mut stream = response.bytes_stream();
            let mut stream_err = None;
            while let Some(chunk) = stream.next().await {
                match chunk {
                    Ok(chunk) => {
                        file.write_all(&chunk).await.map_err(|source| ModPreviewUpdateError::SaveFailed {
                            path: download_path.to_string_lossy().into_owned(), source,
                        })?;
                        hash.update(&chunk);
                        let _ = on_event.send(DownloadEvent::Progress { chunk_length: chunk.len() });
                    }
                    Err(error) => {
                        log::warn!(
                            "Tool download stream attempt {}/{} failed for {}: {}",
                            attempt + 1,
                            max_attempts,
                            download_url,
                            format_error_chain(&error)
                        );
                        stream_err = Some(ModPreviewUpdateError::DownloadFailed {
                            reason: format_error_chain(&error),
                        });
                        break;
                    }
                }
            }
            if let Some(error) = stream_err {
                drop(file);
                let _ = tokio::fs::remove_file(&download_path).await;
                last_error = Some(error);
                continue;
            }
            file.flush().await.map_err(|source| ModPreviewUpdateError::SaveFailed {
                path: download_path.to_string_lossy().into_owned(), source,
            })?;
            drop(file);
            if !format!("{:x}", hash.finalize()).eq_ignore_ascii_case(expected_hash) {
                let _ = tokio::fs::remove_file(&download_path).await;
                return Err(ModPreviewUpdateError::DownloadFailed {
                    reason: "The downloaded file does not match the release hash".into(),
                });
            }
            last_error = None;
            break;
        }
        if let Some(error) = last_error {
            return Err(error);
        }
    }

    tokio::fs::rename(&download_path, &dest_path).await
        .map_err(|source| ModPreviewUpdateError::InstallFailed { source })?;
    let _ = on_event.send(DownloadEvent::Finished);
    Ok(())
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
    update_channel: Option<String>,
    dev_return_version: Option<String>,
) -> AppUpdateResult<Option<AppUpdateMetadata>> {
    let _ = dev_return_version;

    let channel: &str = match update_channel.as_deref() {
        Some("beta") => "beta",
        _ => "stable"
    };

    match portable::fetch_app_latest_version(&app_handle, channel).await {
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
    update_channel: Option<String>,
    dev_return_version: Option<String>,
) -> AppUpdateResult<Option<AppUpdateMetadata>> {
    let _ = dev_return_version;

    let channel = match update_channel.as_deref() {
        Some("beta") => "beta",
        _ => "stable",
    };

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
