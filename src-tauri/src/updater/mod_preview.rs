use crate::config::{is_valid_plugin_repo, read_repo_package_version, DebugModeConfig};
use crate::utils::path::mod_preview_launch_path;
use crate::AppState;
use pelite::{FileMap, PeFile};
use semver::Version;
use serde::{Deserialize, Serialize};
use tauri::Manager;

#[derive(Debug, thiserror::Error)]
pub enum ModPreviewUpdateError {
    #[error("failed to check for Mod Preview updates: {reason}")]
    CheckFailed { reason: String },
    #[error("BD2ModPreview.exe was not found in the latest release")]
    ReleaseFileNotFound,
    #[error("the Mod Preview installation path could not be found")]
    InstallationPathNotFound,
    #[error("failed to download the release: {reason}")]
    DownloadFailed { reason: String },
    #[error("failed to install the downloaded executable: {source}")]
    InstallFailed { source: std::io::Error },
    #[error("failed to save the executable to '{path}': {source}")]
    SaveFailed {
        path: String,
        #[source]
        source: std::io::Error,
    },
}

impl Serialize for ModPreviewUpdateError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        use serde_json::json;

        let (type_, details) = match self {
            ModPreviewUpdateError::CheckFailed { reason } => {
                ("CheckFailed", Some(json!({ "reason": reason })))
            }
            ModPreviewUpdateError::ReleaseFileNotFound => ("ReleaseFileNotFound", None),
            ModPreviewUpdateError::InstallationPathNotFound => ("InstallationPathNotFound", None),
            ModPreviewUpdateError::DownloadFailed { reason } => {
                ("DownloadFailed", Some(json!({ "reason": reason })))
            }
            ModPreviewUpdateError::InstallFailed { source } => (
                "InstallFailed",
                Some(json!({ "kind": format!("{:?}", source.kind()) })),
            ),
            ModPreviewUpdateError::SaveFailed { path, source } => (
                "SaveFailed",
                Some(json!({
                    "path": path,
                    "kind": format!("{:?}", source.kind()),
                })),
            ),
        };

        let mut state = serializer.serialize_struct("ModPreviewUpdateError", 4)?;
        state.serialize_field("parent", "ModPreviewUpdateError")?;
        state.serialize_field("type", type_)?;
        state.serialize_field("details", &details)?;
        state.serialize_field("message", &self.to_string())?;
        state.end()
    }
}

pub struct ModPreviewUpdate {
    pub version: String,
    pub download_url: String,
    pub api_url: Option<String>,
    pub digest: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    assets: Vec<GitHubAsset>,
}

#[derive(Debug, Deserialize)]
struct GitHubAsset {
    name: String,
    url: Option<String>,
    browser_download_url: String,
    digest: Option<String>,
}

const RELEASES_URL: &str = "https://api.github.com/repos/LLsetnow/BD2ModPreview/releases/latest";
const API_ASSET_BASE: &str = "https://api.github.com/repos/LLsetnow/BD2ModPreview/releases/assets/";

fn debug_mode(app_handle: &tauri::AppHandle) -> Option<DebugModeConfig> {
    let state = app_handle.try_state::<AppState>()?;
    let config = state.config.lock().ok()?;
    Some(config.debug_mode.clone())
}

pub fn get_mod_preview_version(app_handle: tauri::AppHandle) -> Option<String> {
    if let Some(debug) = debug_mode(&app_handle).filter(|d| d.mod_preview_dev_mode()) {
        let repo = debug
            .mod_preview_repo()
            .filter(|repo| is_valid_plugin_repo("modPreview", repo))?;
        return Some(
            read_repo_package_version(&repo)
                .map(|version| format!("{version}-dev"))
                .unwrap_or_else(|| "dev".into()),
        );
    }
    let exe_path = mod_preview_launch_path(&app_handle)?;

    if !exe_path.exists() {
        return None;
    }

    let file_map = FileMap::open(&exe_path).ok()?;
    let pe = PeFile::from_bytes(&file_map).ok()?;
    let resources = pe.resources().ok()?;
    let version_info = resources.version_info().ok()?;

    let file_info = version_info.file_info();
    for (_lang, strings) in file_info.strings {
        for (key, value) in strings {
            if key == "FileVersion" || key == "ProductVersion" {
                return Some(value.to_string());
            }
        }
    }

    log::warn!(
        "Version not found in mod preview executable at {:?}",
        exe_path
    );
    None
}

async fn get_latest_mod_preview_version() -> Result<(Version, String, Option<String>, Option<String>), ModPreviewUpdateError> {
    let client = reqwest::Client::new();

    let release: GitHubRelease = client
        .get(RELEASES_URL)
        .header("User-Agent", "BD2ModManager")
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| ModPreviewUpdateError::CheckFailed {
            reason: format!("request failed: {e}"),
        })?
        .error_for_status()
        .map_err(|error| ModPreviewUpdateError::CheckFailed { reason: error.to_string() })?
        .json()
        .await
        .map_err(|e| ModPreviewUpdateError::CheckFailed {
            reason: format!("invalid response: {e}"),
        })?;

    let latest_version = release.tag_name.trim_start_matches('v');

    let asset = release
        .assets
        .iter()
        .find(|a| a.name == "BD2ModPreview.exe")
        .ok_or(ModPreviewUpdateError::ReleaseFileNotFound)?;

    let version =
        Version::parse(latest_version).map_err(|e| ModPreviewUpdateError::CheckFailed {
            reason: format!("invalid remote version: {e}"),
        })?;

    let api_url = asset
        .url
        .clone()
        .filter(|url| url.starts_with(API_ASSET_BASE));

    Ok((version, asset.browser_download_url.clone(), api_url, asset.digest.clone()))
}

pub async fn check_for_update(
    app_handle: &tauri::AppHandle,
) -> Result<Option<ModPreviewUpdate>, ModPreviewUpdateError> {
    if debug_mode(app_handle).is_some_and(|d| d.mod_preview_dev_mode()) {
        return Ok(None);
    }
    let local_version = get_mod_preview_version(app_handle.clone());
    let (latest_version, download_url, api_url, digest) = get_latest_mod_preview_version().await?;

    log::info!(
        "Mod preview update check; local: {}, latest: {}",
        local_version.as_deref().unwrap_or("not installed"),
        latest_version
    );

    if let Some(local) = local_version {
        let local_ver = Version::parse(&local).ok().or_else(|| local.strip_suffix(".0").and_then(|value| Version::parse(value).ok()));
        if local_ver.is_some_and(|version| latest_version <= version) {
            log::info!("Mod preview is up to date");
            return Ok(None);
        }
    }

    log::info!("Mod preview update available: {}", latest_version);

    Ok(Some(ModPreviewUpdate {
        version: latest_version.to_string(),
        download_url,
        api_url,
        digest,
    }))
}
