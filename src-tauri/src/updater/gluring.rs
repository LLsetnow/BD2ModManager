use super::commands::{install_tool_release, remove_tool_files, DownloadEvent};
use crate::config::{is_valid_plugin_repo, read_repo_package_version, DebugModeConfig};
use crate::utils::path::{bundled_tool_path, get_tools_dir, share_asset_library_root};
use crate::AppState;
use pelite::{FileMap, PeFile};
use semver::Version;
use serde::Deserialize;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use tauri::{ipc::Channel, AppHandle, Manager};

const RELEASES_URL: &str = "https://api.github.com/repos/LLsetnow/BD2GluRing/releases/latest";
const API_ASSET_BASE: &str = "https://api.github.com/repos/LLsetnow/BD2GluRing/releases/assets/";
const WEB_RELEASES_LATEST_URL: &str = "https://github.com/LLsetnow/BD2GluRing/releases/latest";
const WEB_RELEASE_DOWNLOAD_BASE: &str = "https://github.com/LLsetnow/BD2GluRing/releases/download";
const EXE_NAME: &str = "BD2GluRing.exe";
const MAX_LOCAL_TOOL_BYTES: u64 = 256 * 1024 * 1024;
static INSTALL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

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

fn install_path() -> Option<PathBuf> {
    get_tools_dir().map(|dir| dir.join(EXE_NAME))
}

pub fn path() -> Option<PathBuf> {
    bundled_tool_path(EXE_NAME).or_else(install_path)
}

fn parse_version(raw: &str) -> Option<Version> {
    let trimmed = raw.trim().trim_start_matches('v');
    Version::parse(trimmed)
        .ok()
        .or_else(|| trimmed.strip_suffix(".0").and_then(|v| Version::parse(v).ok()))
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

fn is_valid_gluring_pe(path: &Path) -> bool {
    let Ok(map) = FileMap::open(path) else {
        return false;
    };
    PeFile::from_bytes(&map).is_ok()
}

fn parse_release_tag_from_location(location: &str) -> Option<&str> {
    let without_query = location.split(['?', '#']).next().unwrap_or(location);
    let (_, tag) = without_query.rsplit_once("/releases/tag/")?;
    let tag = tag.trim_matches('/');
    (!tag.is_empty() && !tag.contains('/')).then_some(tag)
}

fn parse_sha256_sums(content: &str, filename: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*').trim_start_matches("./");
        if name.eq_ignore_ascii_case(filename)
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

async fn fetch_release_from_api() -> Result<(Version, String, Option<String>, Option<String>), String> {
    let client = super::http::build_github_client(
        RELEASES_URL,
        Duration::from_secs(15),
        None,
        Some(Duration::from_secs(20)),
        None,
    )
    .await
    .map_err(|e| format!("Could not check BD2GluRing releases: {e}"))?;

    let mut last_err = String::new();
    let mut release: Option<GitHubRelease> = None;
    for attempt in 0..3 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(600 * attempt as u64)).await;
        }
        match client
            .get(RELEASES_URL)
            .header("User-Agent", "BD2ModManager")
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
            .and_then(|resp| resp.error_for_status())
        {
            Ok(resp) => {
                release = Some(
                    resp.json::<GitHubRelease>()
                        .await
                        .map_err(|e| format!("Invalid BD2GluRing release JSON: {e}"))?,
                );
                break;
            }
            Err(e) => {
                last_err = format!(
                    "Could not check BD2GluRing releases: {}",
                    super::download::format_error_chain(&e)
                );
            }
        }
    }
    let release = release.ok_or(last_err)?;
    let version = parse_version(&release.tag_name)
        .ok_or_else(|| format!("Invalid BD2GluRing release tag: {}", release.tag_name))?;
    let asset = release
        .assets
        .into_iter()
        .find(|a| a.name.eq_ignore_ascii_case(EXE_NAME))
        .ok_or_else(|| format!("{EXE_NAME} was not found in the latest release"))?;
    let api_url = asset
        .url
        .filter(|u| u.starts_with(API_ASSET_BASE));
    Ok((version, asset.browser_download_url, api_url, asset.digest))
}

async fn fetch_release_from_web() -> Result<(Version, String, Option<String>, Option<String>), String> {
    let client = super::http::build_github_client(
        WEB_RELEASES_LATEST_URL,
        Duration::from_secs(15),
        None,
        Some(Duration::from_secs(20)),
        Some(reqwest::redirect::Policy::none()),
    )
    .await
    .map_err(|e| format!("Could not check BD2GluRing releases: {e}"))?;

    let resp = client
        .get(WEB_RELEASES_LATEST_URL)
        .header("User-Agent", "BD2ModManager")
        .send()
        .await
        .map_err(|e| super::download::format_error_chain(&e))?;
    let location = resp
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .ok_or("Missing redirect location for BD2GluRing latest release")?;
    let tag = parse_release_tag_from_location(location)
        .ok_or("Could not parse release tag for BD2GluRing")?;
    let version = parse_version(tag).ok_or_else(|| format!("Invalid release tag: {tag}"))?;
    let download_url = format!("{WEB_RELEASE_DOWNLOAD_BASE}/{tag}/{EXE_NAME}");
    let sums_url = format!("{WEB_RELEASE_DOWNLOAD_BASE}/{tag}/SHA256SUMS.txt");

    let dl_client = super::http::build_github_client(
        &sums_url,
        Duration::from_secs(15),
        None,
        Some(Duration::from_secs(20)),
        None,
    )
    .await
    .map_err(|e| format!("Could not fetch SHA256SUMS.txt: {e}"))?;
    let sums_text = dl_client
        .get(&sums_url)
        .header("User-Agent", "BD2ModManager")
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("Failed to fetch SHA256SUMS.txt: {}", super::download::format_error_chain(&e)))?
        .text()
        .await
        .map_err(|e| format!("Invalid SHA256SUMS.txt: {e}"))?;
    let hash = parse_sha256_sums(&sums_text, EXE_NAME)
        .ok_or_else(|| format!("{EXE_NAME} checksum missing from SHA256SUMS.txt"))?;
    Ok((version, download_url, None, Some(format!("sha256:{hash}"))))
}

async fn latest_release() -> Result<(Version, String, Option<String>, Option<String>), String> {
    match fetch_release_from_api().await {
        Ok(res) => Ok(res),
        Err(api_err) => {
            log::warn!("GitHub API check for BD2GluRing failed ({api_err}); trying web fallback");
            match fetch_release_from_web().await {
                Ok(res) => Ok(res),
                Err(web_err) => {
                    log::warn!("GitHub web fallback for BD2GluRing also failed: {web_err}");
                    Err(api_err)
                }
            }
        }
    }
}

fn debug_mode(app: &AppHandle) -> Option<DebugModeConfig> {
    let state = app.try_state::<AppState>()?;
    let config = state.config.lock().ok()?;
    Some(config.debug_mode.clone())
}

fn install_local_executable_to_dest(source: &Path, dest: &Path) -> Result<(), String> {
    let meta = std::fs::metadata(source)
        .map_err(|e| format!("Failed to read selected file: {e}"))?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_LOCAL_TOOL_BYTES {
        return Err("Selected file is not a valid BD2GluRing executable.".into());
    }
    let file_name = source
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if file_name.contains("setup") || file_name.ends_with(".msi") {
        return Err("Please select the portable BD2GluRing.exe or zip archive, not an installer.".into());
    }

    let parent = dest.parent().ok_or("Invalid BD2GluRing destination")?;
    std::fs::create_dir_all(parent).map_err(|e| format!("Failed to prepare tools folder: {e}"))?;
    let temp = parent.join(format!(".{EXE_NAME}.{}.tmp", std::process::id()));

    if file_name.ends_with(".zip") {
        let file = std::fs::File::open(source)
            .map_err(|e| format!("Failed to open zip archive: {e}"))?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|e| format!("Invalid zip archive: {e}"))?;
        let mut found = false;
        for i in 0..archive.len() {
            let entry = archive.by_index(i).map_err(|e| e.to_string())?;
            if entry.is_dir() {
                continue;
            }
            let Some(enclosed) = entry.enclosed_name() else {
                continue;
            };
            let entry_name = enclosed
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default();
            if entry_name.eq_ignore_ascii_case(EXE_NAME)
                || entry_name.eq_ignore_ascii_case("bd2gluring.exe")
            {
                if entry.size() > MAX_LOCAL_TOOL_BYTES {
                    return Err("BD2GluRing executable in archive is too large.".into());
                }
                let mut bytes = Vec::new();
                entry
                    .take(MAX_LOCAL_TOOL_BYTES + 1)
                    .read_to_end(&mut bytes)
                    .map_err(|e| format!("Failed to extract archive: {e}"))?;
                std::fs::write(&temp, &bytes)
                    .map_err(|e| format!("Failed to write temporary executable: {e}"))?;
                found = true;
                break;
            }
        }
        if !found {
            let _ = std::fs::remove_file(&temp);
            return Err("BD2GluRing.exe was not found in the selected zip archive.".into());
        }
    } else {
        std::fs::copy(source, &temp)
            .map_err(|e| format!("Failed to copy selected file: {e}"))?;
    }

    if !is_valid_gluring_pe(&temp) {
        let _ = std::fs::remove_file(&temp);
        return Err("Selected file is not a valid Windows BD2GluRing executable.".into());
    }

    if dest.exists() {
        let _ = std::fs::remove_file(dest);
    }
    std::fs::rename(&temp, dest).map_err(|e| {
        let _ = std::fs::remove_file(&temp);
        format!("Failed to install BD2GluRing.exe: {e}")
    })
}

#[tauri::command]
pub fn is_gluring_installed(app: AppHandle) -> bool {
    if let Some(debug) = debug_mode(&app).filter(|d| d.gluring_dev_mode()) {
        return debug
            .gluring_repo()
            .is_some_and(|repo| is_valid_plugin_repo("gluring", &repo));
    }
    path().is_some_and(|p| p.is_file())
}

#[tauri::command]
pub fn get_gluring_version(app: AppHandle) -> Option<String> {
    if let Some(debug) = debug_mode(&app).filter(|d| d.gluring_dev_mode()) {
        let repo = debug
            .gluring_repo()
            .filter(|repo| is_valid_plugin_repo("gluring", repo))?;
        return Some(
            read_repo_package_version(&repo)
                .map(|version| format!("{version}-dev"))
                .unwrap_or_else(|| "dev".into()),
        );
    }
    let executable = path()?;
    read_pe_version(&executable)
}

#[tauri::command]
pub async fn check_for_gluring_update(app: AppHandle) -> Result<Option<String>, String> {
    if debug_mode(&app).is_some_and(|d| d.gluring_dev_mode()) {
        return Ok(None);
    }
    let local_version = get_gluring_version(app);
    let (latest_version, _, _, _) = latest_release().await?;
    if let Some(local) = local_version {
        if parse_version(&local).is_some_and(|v| latest_version <= v) {
            return Ok(None);
        }
    }
    Ok(Some(latest_version.to_string()))
}

#[tauri::command]
pub async fn download_gluring(
    _app: AppHandle,
    state: tauri::State<'_, AppState>,
    on_event: Channel<DownloadEvent>,
    automatic: Option<bool>,
    expected_version: Option<String>,
) -> Result<(), String> {
    let _installation = INSTALL.lock().await;
    let config = state
        .config
        .lock()
        .map_err(|e| e.to_string())?
        .get_config()
        .clone();
    if config.debug_mode.gluring_dev_mode() {
        return Err("ToolDeveloperMode".into());
    }
    if automatic == Some(true)
        && (!config.auto_update_gluring || !path().is_some_and(|p| p.is_file()))
    {
        return Ok(());
    }
    let destination = path()
        .or_else(install_path)
        .ok_or("BD2GluRing installation folder is unavailable.")?;
    let (version, download_url, api_url, digest) = latest_release().await?;
    if expected_version.is_some_and(|expected| expected != version.to_string()) {
        return Err("PluginReleaseChanged".into());
    }
    let mut urls = Vec::with_capacity(2);
    if let Some(api) = api_url.as_deref() {
        urls.push(api);
    }
    urls.push(download_url.as_str());
    install_tool_release(destination, &urls, digest.as_deref(), on_event)
        .await
        .map_err(|e| format!("Could not install BD2GluRing: {e}"))
}

#[tauri::command]
pub async fn install_gluring_from_file(
    _app: AppHandle,
    state: tauri::State<'_, AppState>,
    path: String,
) -> Result<(), String> {
    let _installation = INSTALL.lock().await;
    if state
        .config
        .lock()
        .map_err(|e| e.to_string())?
        .debug_mode
        .gluring_dev_mode()
    {
        return Err("ToolDeveloperMode".into());
    }
    let destination = install_path().ok_or("BD2GluRing installation folder is unavailable.")?;
    let source = PathBuf::from(path);
    tauri::async_runtime::spawn_blocking(move || install_local_executable_to_dest(&source, &destination))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn uninstall_gluring(
    _app: AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let _operation = INSTALL.lock().await;
    if state
        .config
        .lock()
        .map_err(|e| e.to_string())?
        .debug_mode
        .gluring_dev_mode()
    {
        return Err("ToolDeveloperMode".into());
    }
    remove_tool_files([install_path(), bundled_tool_path(EXE_NAME)])
}

#[tauri::command]
pub fn launch_gluring(app: AppHandle, state: tauri::State<'_, AppState>) -> Result<(), String> {
    let (debug, asset_root) = {
        let cfg = state.config.lock().map_err(|e| e.to_string())?;
        let app_cfg = cfg.get_config();
        let _ = app_cfg.ensure_default_asset_library();
        (app_cfg.debug_mode.clone(), app_cfg.asset_library_path())
    };
    let _ = share_asset_library_root(&asset_root);

    if debug.gluring_dev_mode() {
        let repo = debug
            .gluring_repo()
            .filter(|repo| is_valid_plugin_repo("gluring", repo))
            .ok_or("BD2GluRing developer mode is enabled, but the repository path is not configured or invalid.")?;
        let node_exe = crate::utils::dev_launch::find_node_executable();
        let node_dir = node_exe.as_deref().and_then(Path::parent);
        let mut command = Command::new(node_exe.as_deref().unwrap_or_else(|| Path::new("node")));
        command.arg("gluring.mjs").arg("--open");
        command.env("BD2_ASSET_ROOT", &asset_root);
        crate::utils::dev_launch::prepare_dev_command(&mut command, &repo, node_dir);
        command
            .spawn()
            .map_err(|e| format!("Failed to launch BD2GluRing in developer mode: {e}"))?;
        return Ok(());
    }

    let _ = app;
    let executable = path()
        .filter(|p| p.is_file())
        .ok_or("BD2GluRing is not installed.")?;
    let mut command = Command::new(executable);
    command.arg("--asset-root").arg(&asset_root);
    command.spawn().map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_gluring_versions_and_tags() {
        assert_eq!(parse_version("1.0.0"), Some(Version::new(1, 0, 0)));
        assert_eq!(parse_version("v1.0.0"), Some(Version::new(1, 0, 0)));
        assert_eq!(parse_version("1.0.0.0"), Some(Version::new(1, 0, 0)));
        assert_eq!(
            parse_release_tag_from_location("https://github.com/LLsetnow/BD2GluRing/releases/tag/v1.0.0"),
            Some("v1.0.0")
        );
    }

    #[test]
    fn parses_sha256sums_for_gluring() {
        let sums = "0de171a336082e950e633d901a29a5166fa31d05ae8920a68849018151a16c4d  BD2GluRing.exe
";
        assert_eq!(
            parse_sha256_sums(sums, EXE_NAME).as_deref(),
            Some("0de171a336082e950e633d901a29a5166fa31d05ae8920a68849018151a16c4d")
        );
    }

    #[test]
    fn rejects_invalid_or_installer_local_files() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("tools").join(EXE_NAME);
        let bad = dir.path().join(EXE_NAME);
        std::fs::write(&bad, b"not a PE").unwrap();
        assert!(install_local_executable_to_dest(&bad, &dest).is_err());
        assert!(!dest.exists());

        let setup = dir.path().join("BD2GluRing_1.0.0_x64-setup.exe");
        std::fs::write(&setup, b"MZfake").unwrap();
        assert!(install_local_executable_to_dest(&setup, &dest).is_err());
    }
}
