use super::commands::{install_tool_release, DownloadEvent};
use crate::utils::path::{bundled_tool_path, get_mod_preview_path};
use semver::Version;
use serde::Deserialize;
use std::{path::PathBuf, process::Command, time::Duration};
use tauri::{ipc::Channel, AppHandle};

const RELEASES: &str = "https://api.github.com/repos/LLsetnow/BD2Modder/releases?per_page=30";
const ASSET_BASE: &str = "https://github.com/LLsetnow/BD2Modder/releases/download/";
static INSTALL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Deserialize)]
struct Release {
    draft: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
}

fn install_path(app: &AppHandle) -> Option<PathBuf> {
    get_mod_preview_path(app).map(|path| path.with_file_name("BDModder.exe"))
}

pub fn path(app: &AppHandle) -> Option<PathBuf> {
    bundled_tool_path("BDModder.exe").or_else(|| install_path(app))
}

#[tauri::command]
pub fn is_modder_installed(app: AppHandle) -> bool {
    path(&app).is_some_and(|path| path.is_file())
}

#[tauri::command]
pub fn launch_modder(app: AppHandle) -> Result<(), String> {
    let executable = path(&app).filter(|path| path.is_file())
        .ok_or("BD Modder is not installed.")?;
    Command::new(executable).spawn().map_err(|error| error.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn download_modder(app: AppHandle, on_event: Channel<DownloadEvent>) -> Result<(), String> {
    let _installation = INSTALL.lock().await;
    let destination = install_path(&app).ok_or("BD Modder installation folder is unavailable.")?;
    let releases = reqwest::Client::new()
        .get(RELEASES)
        .header("User-Agent", "BD2ModManager")
        .timeout(Duration::from_secs(15))
        .send().await.and_then(|response| response.error_for_status())
        .map_err(|error| format!("Could not check BD Modder releases: {error}"))?
        .json::<Vec<Release>>().await.map_err(|error| error.to_string())?;
    let (_, asset) = releases.into_iter().filter(|release| !release.draft)
        .flat_map(|release| release.assets)
        .filter_map(|asset| {
            let version = asset.name.strip_prefix("BD-Modder-")?.strip_suffix("-win-x64.exe")?;
            let version = Version::parse(version).ok()?;
            let url = asset.browser_download_url.strip_prefix(ASSET_BASE)?;
            let (_, file) = url.split_once('/')?;
            (file == asset.name && asset.digest.is_some()).then_some((version, asset))
        })
        .max_by(|(a, _), (b, _)| a.cmp(b))
        .ok_or("No Windows x64 BD Modder release with a checksum is available.")?;
    install_tool_release(destination, &asset.browser_download_url, asset.digest.as_deref(), on_event)
        .await.map_err(|error| format!("Could not install BD Modder: {error}"))
}
