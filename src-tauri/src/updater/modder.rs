use super::commands::{install_tool_release, remove_tool_files, DownloadEvent};
use crate::config::{is_valid_plugin_repo, read_repo_package_version, DebugModeConfig};
use crate::utils::path::{bundled_tool_path, get_mod_preview_path};
use crate::AppState;
use pelite::{FileMap, PeFile};
use semver::Version;
use serde::Deserialize;
use std::{path::{Path, PathBuf}, process::Command, time::Duration};
use tauri::{ipc::Channel, AppHandle, Manager};

const RELEASES: &str = "https://api.github.com/repos/LLsetnow/BD2Modder/releases?per_page=30";
const ASSET_BASE: &str = "https://github.com/LLsetnow/BD2Modder/releases/download/";
const API_ASSET_BASE: &str = "https://api.github.com/repos/LLsetnow/BD2Modder/releases/assets/";
static INSTALL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Deserialize)]
struct Release {
    draft: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    url: String,
    browser_download_url: String,
    digest: Option<String>,
}

fn install_path(app: &AppHandle) -> Option<PathBuf> {
    get_mod_preview_path(app).map(|path| path.with_file_name("BDModder.exe"))
}

pub fn path(app: &AppHandle) -> Option<PathBuf> {
    bundled_tool_path("BDModder.exe").or_else(|| install_path(app))
}

fn parse_version(raw: &str) -> Option<Version> {
    let trimmed = raw.trim().trim_start_matches('v');
    Version::parse(trimmed)
        .ok()
        .or_else(|| trimmed.strip_suffix(".0").and_then(|value| Version::parse(value).ok()))
}

fn read_pe_version(exe_path: &Path) -> Option<String> {
    if !exe_path.is_file() {
        return None;
    }
    let file_map = FileMap::open(exe_path).ok()?;
    let pe = PeFile::from_bytes(&file_map).ok()?;
    let resources = pe.resources().ok()?;
    let version_info = resources.version_info().ok()?;
    let file_info = version_info.file_info();
    for (_lang, strings) in file_info.strings {
        for (key, value) in strings {
            if key == "FileVersion" || key == "ProductVersion" {
                let value = value.trim();
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
        }
    }
    if let Some(fixed) = file_info.fixed {
        let v = fixed.dwFileVersion;
        if v.Major != 0 || v.Minor != 0 || v.Patch != 0 {
            return Some(format!("{}.{}.{}", v.Major, v.Minor, v.Patch));
        }
    }
    None
}

async fn latest_release() -> Result<(Version, Asset), String> {
    let client = super::http::build_github_client(
        RELEASES,
        Duration::from_secs(15),
        None,
        Some(Duration::from_secs(20)),
        None,
    )
    .await
    .map_err(|error| format!("Could not check BD Modder releases: {error}"))?;
    let mut last_error = String::new();
    let mut releases: Option<Vec<Release>> = None;
    for attempt in 0..3 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(600 * attempt as u64)).await;
        }
        match client
            .get(RELEASES)
            .header("User-Agent", "BD2ModManager")
            .send()
            .await
            .and_then(|response| response.error_for_status())
        {
            Ok(response) => {
                releases = Some(response.json::<Vec<Release>>().await.map_err(|error| error.to_string())?);
                break;
            }
            Err(error) => {
                last_error = format!("Could not check BD Modder releases: {error}");
            }
        }
    }
    let releases = releases.ok_or(last_error)?;
    releases.into_iter().filter(|release| !release.draft)
        .flat_map(|release| release.assets)
        .filter_map(|asset| {
            let version = asset.name.strip_prefix("BD-Modder-")?.strip_suffix("-win-x64.exe")?;
            let version = Version::parse(version).ok()?;
            let url = asset.browser_download_url.strip_prefix(ASSET_BASE)?;
            let (_, file) = url.split_once('/')?;
            (file == asset.name && asset.digest.is_some()).then_some((version, asset))
        })
        .max_by(|(a, _), (b, _)| a.cmp(b))
        .ok_or_else(|| "No Windows x64 BD Modder release with a checksum is available.".to_string())
}

fn debug_mode(app: &AppHandle) -> Option<DebugModeConfig> {
    let state = app.try_state::<AppState>()?;
    let config = state.config.lock().ok()?;
    Some(config.debug_mode.clone())
}

#[tauri::command]
pub fn is_modder_installed(app: AppHandle) -> bool {
    if let Some(debug) = debug_mode(&app).filter(|d| d.modder_dev_mode()) {
        return debug
            .modder_repo()
            .is_some_and(|repo| is_valid_plugin_repo("modder", &repo));
    }
    path(&app).is_some_and(|path| path.is_file())
}

#[tauri::command]
pub fn get_modder_version(app: AppHandle) -> Option<String> {
    if let Some(debug) = debug_mode(&app).filter(|d| d.modder_dev_mode()) {
        let repo = debug.modder_repo().filter(|repo| is_valid_plugin_repo("modder", repo))?;
        return Some(
            read_repo_package_version(&repo)
                .map(|version| format!("{version}-dev"))
                .unwrap_or_else(|| "dev".into()),
        );
    }
    let executable = path(&app)?;
    read_pe_version(&executable)
}

#[tauri::command]
pub async fn check_for_modder_update(app: AppHandle) -> Result<Option<String>, String> {
    if debug_mode(&app).is_some_and(|d| d.modder_dev_mode()) {
        return Ok(None);
    }
    let local_version = get_modder_version(app);
    let (latest_version, _) = latest_release().await?;
    if let Some(local) = local_version {
        if parse_version(&local).is_some_and(|version| latest_version <= version) {
            return Ok(None);
        }
    }
    Ok(Some(latest_version.to_string()))
}

#[tauri::command]
pub fn launch_modder(app: AppHandle) -> Result<(), String> {
    if let Some(debug) = debug_mode(&app).filter(|d| d.modder_dev_mode()) {
        let repo = debug
            .modder_repo()
            .filter(|repo| is_valid_plugin_repo("modder", repo))
            .ok_or("BD Modder developer mode is enabled, but the repository path is not configured or invalid.")?;
        let node_exe = crate::utils::dev_launch::find_node_executable();
        let node_dir = node_exe.as_deref().and_then(Path::parent);
        let launch_script = repo.join("scripts").join("launch.cjs");
        let mut command = if launch_script.is_file() {
            let mut cmd = Command::new(node_exe.as_deref().unwrap_or_else(|| Path::new("node")));
            cmd.arg(launch_script);
            cmd
        } else {
            let npm_bin = if cfg!(windows) {
                node_dir
                    .map(|dir| dir.join("npm.cmd"))
                    .filter(|p| p.is_file())
                    .unwrap_or_else(|| PathBuf::from("npm.cmd"))
            } else {
                node_dir
                    .map(|dir| dir.join("npm"))
                    .filter(|p| p.is_file())
                    .unwrap_or_else(|| PathBuf::from("npm"))
            };
            let mut cmd = Command::new(npm_bin);
            cmd.arg("start");
            cmd
        };
        crate::utils::dev_launch::prepare_dev_command(&mut command, &repo, node_dir);
        command
            .spawn()
            .map_err(|error| format!("Failed to launch BD Modder in developer mode: {error}"))?;
        return Ok(());
    }
    let executable = path(&app).filter(|path| path.is_file())
        .ok_or("BD Modder is not installed.")?;
    Command::new(executable).spawn().map_err(|error| error.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn download_modder(app: AppHandle, state: tauri::State<'_, crate::AppState>, on_event: Channel<DownloadEvent>, automatic: Option<bool>, expected_version: Option<String>) -> Result<(), String> {
    let _installation = INSTALL.lock().await;
    let config = state.config.lock().map_err(|error| error.to_string())?.get_config().clone();
    if config.debug_mode.modder_dev_mode() { return Err("ToolDeveloperMode".into()); }
    if automatic == Some(true) {
        if !config.auto_update_modder || !path(&app).is_some_and(|path| path.is_file()) {
            return Ok(());
        }
    }
    let destination = path(&app).or_else(|| install_path(&app))
        .ok_or("BD Modder installation folder is unavailable.")?;
    let (version, asset) = latest_release().await?;
    if expected_version.is_some_and(|expected| expected != version.to_string()) {
        return Err("PluginReleaseChanged".into());
    }
    let mut urls = Vec::with_capacity(2);
    if asset.url.starts_with(API_ASSET_BASE) {
        urls.push(asset.url.as_str());
    }
    urls.push(asset.browser_download_url.as_str());
    install_tool_release(destination, &urls, asset.digest.as_deref(), on_event)
        .await.map_err(|error| format!("Could not install BD Modder: {error}"))
}

#[tauri::command]
pub async fn uninstall_modder(app: AppHandle, state: tauri::State<'_, crate::AppState>) -> Result<(), String> {
    let _operation = INSTALL.lock().await;
    if state.config.lock().map_err(|error| error.to_string())?.debug_mode.modder_dev_mode() {
        return Err("ToolDeveloperMode".into());
    }
    remove_tool_files([install_path(&app), bundled_tool_path("BDModder.exe")])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_modder_versions() {
        assert_eq!(parse_version("1.2.5"), Some(Version::new(1, 2, 5)));
        assert_eq!(parse_version("v1.2.5"), Some(Version::new(1, 2, 5)));
        assert_eq!(parse_version("1.2.5.0"), Some(Version::new(1, 2, 5)));
        assert_eq!(parse_version("invalid"), None);
    }

    #[test]
    fn reads_pe_version_when_exe_provided() {
        if let Ok(exe) = std::env::var("BD_MODDER_TEST_EXE") {
            let expected = std::env::var("BD_MODDER_TEST_EXPECTED").unwrap_or_else(|_| "1.2.5".into());
            let detected = read_pe_version(Path::new(&exe));
            assert_eq!(detected.as_deref(), Some(expected.as_str()));
        }
    }
}
