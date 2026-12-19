use crate::config::{is_valid_plugin_repo, read_repo_package_version, DebugModeConfig};
use crate::utils::path::mod_preview_launch_path;
use crate::AppState;
use pelite::{FileMap, PeFile};
use semver::Version;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;
use std::time::Duration;
use tauri::Manager;

#[derive(Debug, thiserror::Error)]
pub enum ModPreviewUpdateError {
    #[error("failed to check for Mod Preview updates: {reason}")]
    CheckFailed { reason: String },
    #[error("BD2ModPreview.exe was not found in the latest release")]
    ReleaseFileNotFound,
    #[error("the Mod Preview installation path could not be found")]
    InstallationPathNotFound,
    #[error("the selected file is not a valid BD2ModPreview executable")]
    InvalidExecutable,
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
            ModPreviewUpdateError::InvalidExecutable => ("InvalidExecutable", None),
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
const WEB_RELEASES_LATEST_URL: &str = "https://github.com/LLsetnow/BD2ModPreview/releases/latest";
const WEB_RELEASE_DOWNLOAD_BASE: &str = "https://github.com/LLsetnow/BD2ModPreview/releases/download";
const MAX_LOCAL_TOOL_BYTES: u64 = 256 * 1024 * 1024;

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

fn read_pe_version_validated(exe_path: &Path) -> Result<String, ModPreviewUpdateError> {
    if let Some(name) = exe_path.file_name().and_then(|n| n.to_str()) {
        let lower = name.to_ascii_lowercase();
        if lower.contains("-setup") || lower.starts_with("unins") {
            return Err(ModPreviewUpdateError::InvalidExecutable);
        }
    }

    let file_map = FileMap::open(exe_path).map_err(|_| ModPreviewUpdateError::InvalidExecutable)?;
    let pe = PeFile::from_bytes(&file_map).map_err(|_| ModPreviewUpdateError::InvalidExecutable)?;
    let resources = pe.resources().map_err(|_| ModPreviewUpdateError::InvalidExecutable)?;
    let version_info = resources
        .version_info()
        .map_err(|_| ModPreviewUpdateError::InvalidExecutable)?;

    let mut version: Option<String> = None;
    let file_info = version_info.file_info();
    for (_lang, strings) in file_info.strings {
        for (key, value) in strings {
            if matches!(
                key.as_str(),
                "ProductName" | "InternalName" | "OriginalFilename" | "FileDescription"
            ) {
                let lower = value.to_ascii_lowercase();
                if lower.contains("bd2modmanager")
                    || lower.contains("browndust")
                    || lower.contains("installer")
                    || lower.contains("inno setup")
                    || lower.contains("nsis")
                {
                    return Err(ModPreviewUpdateError::InvalidExecutable);
                }
            }
            if (key == "FileVersion" || key == "ProductVersion") && version.is_none() {
                let trimmed = value.trim();
                if !trimmed.is_empty() {
                    version = Some(trimmed.to_string());
                }
            }
        }
    }

    version.ok_or(ModPreviewUpdateError::InvalidExecutable)
}

fn copy_local_tool_to_stage(source_path: &Path, stage_path: &Path) -> Result<(), ModPreviewUpdateError> {
    let ext = source_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    if ext == "zip" {
        let file = std::fs::File::open(source_path)
            .map_err(|source| ModPreviewUpdateError::SaveFailed {
                path: source_path.to_string_lossy().into_owned(),
                source,
            })?;
        let mut archive =
            zip::ZipArchive::new(file).map_err(|_| ModPreviewUpdateError::InvalidExecutable)?;
        let mut target_index = None;
        for i in 0..archive.len() {
            let entry = archive
                .by_index(i)
                .map_err(|_| ModPreviewUpdateError::InvalidExecutable)?;
            if entry.is_dir() {
                continue;
            }
            let entry_name = entry.name().map_err(|_| ModPreviewUpdateError::InvalidExecutable)?;
            let base = entry_name
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or(entry_name.as_ref());
            if base.eq_ignore_ascii_case("BD2ModPreview.exe") {
                if entry.size() == 0 || entry.size() > MAX_LOCAL_TOOL_BYTES {
                    return Err(ModPreviewUpdateError::InvalidExecutable);
                }
                target_index = Some(i);
                break;
            }
        }
        let idx = target_index.ok_or(ModPreviewUpdateError::ReleaseFileNotFound)?;
        let mut entry = archive
            .by_index(idx)
            .map_err(|_| ModPreviewUpdateError::InvalidExecutable)?;
        let mut out = std::fs::File::create(stage_path).map_err(|source| {
            ModPreviewUpdateError::SaveFailed {
                path: stage_path.to_string_lossy().into_owned(),
                source,
            }
        })?;
        let mut limited = (&mut entry).take(MAX_LOCAL_TOOL_BYTES + 1);
        let copied = std::io::copy(&mut limited, &mut out).map_err(|source| {
            ModPreviewUpdateError::SaveFailed {
                path: stage_path.to_string_lossy().into_owned(),
                source,
            }
        })?;
        if copied == 0 || copied > MAX_LOCAL_TOOL_BYTES {
            return Err(ModPreviewUpdateError::InvalidExecutable);
        }
        return Ok(());
    }

    if ext != "exe" {
        return Err(ModPreviewUpdateError::InvalidExecutable);
    }

    let meta = std::fs::metadata(source_path).map_err(|source| ModPreviewUpdateError::SaveFailed {
        path: source_path.to_string_lossy().into_owned(),
        source,
    })?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_LOCAL_TOOL_BYTES {
        return Err(ModPreviewUpdateError::InvalidExecutable);
    }

    std::fs::copy(source_path, stage_path).map_err(|source| ModPreviewUpdateError::SaveFailed {
        path: stage_path.to_string_lossy().into_owned(),
        source,
    })?;
    Ok(())
}

pub(crate) fn install_local_executable_to_dest(
    source_path: &Path,
    dest_path: &Path,
) -> Result<String, ModPreviewUpdateError> {
    if !source_path.is_file() {
        return Err(ModPreviewUpdateError::InvalidExecutable);
    }

    if let (Ok(src_canon), Ok(dst_canon)) = (
        std::fs::canonicalize(source_path),
        std::fs::canonicalize(dest_path),
    ) {
        if src_canon == dst_canon {
            return read_pe_version_validated(dest_path);
        }
    }

    if let Some(parent) = dest_path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| ModPreviewUpdateError::SaveFailed {
            path: parent.to_string_lossy().into_owned(),
            source,
        })?;
    }

    let stage_path = dest_path.with_extension("exe.local.tmp");
    let _ = std::fs::remove_file(&stage_path);

    let result = (|| {
        copy_local_tool_to_stage(source_path, &stage_path)?;
        let version = read_pe_version_validated(&stage_path)?;
        std::fs::rename(&stage_path, dest_path)
            .map_err(|source| ModPreviewUpdateError::InstallFailed { source })?;
        Ok(version)
    })();

    if result.is_err() {
        let _ = std::fs::remove_file(&stage_path);
    }
    result
}

pub fn install_from_local_file(
    app_handle: &tauri::AppHandle,
    source_path: &Path,
) -> Result<String, ModPreviewUpdateError> {
    let dest_path = mod_preview_launch_path(app_handle)
        .ok_or(ModPreviewUpdateError::InstallationPathNotFound)?;
    install_local_executable_to_dest(source_path, &dest_path)
}

fn parse_release_tag_from_location(location: &str) -> Option<&str> {
    let trimmed = location
        .split(['?', '#'])
        .next()?
        .trim_end_matches('/');
    let (_, tag) = trimmed.rsplit_once("/releases/tag/")?;
    (!tag.is_empty() && !tag.contains('/')).then_some(tag)
}

fn parse_sha256_sums(contents: &str, filename: &str) -> Option<String> {
    for line in contents.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?;
        let clean_name = name.trim_start_matches('*').trim_start_matches("./");
        if clean_name == filename && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

async fn fetch_release_from_api(
) -> Result<(Version, String, Option<String>, Option<String>), ModPreviewUpdateError> {
    let client = super::http::build_github_client(
        RELEASES_URL,
        Duration::from_secs(15),
        None,
        Some(Duration::from_secs(25)),
        None,
    )
    .await
    .map_err(|e| ModPreviewUpdateError::CheckFailed {
        reason: super::download::format_error_chain(&e),
    })?;

    let mut last_error: Option<ModPreviewUpdateError> = None;
    let mut release: Option<GitHubRelease> = None;

    for attempt in 0..3 {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_millis(600 * attempt as u64)).await;
        }
        let resp = match client.get(RELEASES_URL).send().await {
            Ok(resp) => resp,
            Err(e) => {
                last_error = Some(ModPreviewUpdateError::CheckFailed {
                    reason: format!("request failed: {}", super::download::format_error_chain(&e)),
                });
                continue;
            }
        };

        let status = resp.status();
        if status == reqwest::StatusCode::FORBIDDEN || status == reqwest::StatusCode::TOO_MANY_REQUESTS
        {
            return Err(ModPreviewUpdateError::CheckFailed {
                reason: format!("GitHub API HTTP {status}"),
            });
        }
        if let Err(error) = resp.error_for_status_ref() {
            last_error = Some(ModPreviewUpdateError::CheckFailed {
                reason: error.to_string(),
            });
            continue;
        }
        match resp.json::<GitHubRelease>().await {
            Ok(parsed) => {
                release = Some(parsed);
                break;
            }
            Err(e) => {
                last_error = Some(ModPreviewUpdateError::CheckFailed {
                    reason: format!("invalid response: {e}"),
                });
            }
        }
    }

    let release = release.ok_or_else(|| {
        last_error.unwrap_or_else(|| ModPreviewUpdateError::CheckFailed {
            reason: "GitHub API request failed".into(),
        })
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

    Ok((
        version,
        asset.browser_download_url.clone(),
        api_url,
        asset.digest.clone(),
    ))
}

async fn fetch_release_from_web(
) -> Result<(Version, String, Option<String>, Option<String>), ModPreviewUpdateError> {
    let no_redirect_client = super::http::build_github_client(
        WEB_RELEASES_LATEST_URL,
        Duration::from_secs(15),
        None,
        Some(Duration::from_secs(20)),
        Some(reqwest::redirect::Policy::none()),
    )
    .await
    .map_err(|e| ModPreviewUpdateError::CheckFailed {
        reason: super::download::format_error_chain(&e),
    })?;

    let response = no_redirect_client
        .get(WEB_RELEASES_LATEST_URL)
        .send()
        .await
        .map_err(|e| ModPreviewUpdateError::CheckFailed {
            reason: format!("web fallback failed: {}", super::download::format_error_chain(&e)),
        })?;

    let tag = response
        .headers()
        .get(reqwest::header::LOCATION)
        .and_then(|v| v.to_str().ok())
        .and_then(parse_release_tag_from_location)
        .map(str::to_string)
        .ok_or_else(|| ModPreviewUpdateError::CheckFailed {
            reason: format!(
                "could not resolve release tag from GitHub (HTTP {})",
                response.status()
            ),
        })?;

    let version =
        Version::parse(tag.trim_start_matches('v')).map_err(|e| ModPreviewUpdateError::CheckFailed {
            reason: format!("invalid remote version: {e}"),
        })?;

    let download_url = format!("{WEB_RELEASE_DOWNLOAD_BASE}/{tag}/BD2ModPreview.exe");
    let sums_url = format!("{WEB_RELEASE_DOWNLOAD_BASE}/{tag}/SHA256SUMS.txt");

    let web_client = super::http::build_github_client(
        &sums_url,
        Duration::from_secs(15),
        None,
        Some(Duration::from_secs(20)),
        None,
    )
    .await
    .map_err(|e| ModPreviewUpdateError::CheckFailed {
        reason: super::download::format_error_chain(&e),
    })?;

    let sums_text = web_client
        .get(&sums_url)
        .send()
        .await
        .and_then(|resp| resp.error_for_status())
        .map_err(|e| ModPreviewUpdateError::CheckFailed {
            reason: format!(
                "failed to fetch SHA256SUMS.txt: {}",
                super::download::format_error_chain(&e)
            ),
        })?
        .text()
        .await
        .map_err(|e| ModPreviewUpdateError::CheckFailed {
            reason: format!("invalid SHA256SUMS.txt: {e}"),
        })?;

    let hash = parse_sha256_sums(&sums_text, "BD2ModPreview.exe").ok_or_else(|| {
        ModPreviewUpdateError::CheckFailed {
            reason: "BD2ModPreview.exe checksum missing from SHA256SUMS.txt".into(),
        }
    })?;

    Ok((version, download_url, None, Some(format!("sha256:{hash}"))))
}

async fn get_latest_mod_preview_version(
) -> Result<(Version, String, Option<String>, Option<String>), ModPreviewUpdateError> {
    match fetch_release_from_api().await {
        Ok(result) => Ok(result),
        Err(api_err) => {
            log::warn!(
                "GitHub API check for BD2ModPreview failed ({api_err}); trying github.com release fallback"
            );
            match fetch_release_from_web().await {
                Ok(result) => Ok(result),
                Err(web_err) => {
                    log::warn!("GitHub web fallback for BD2ModPreview also failed: {web_err}");
                    Err(api_err)
                }
            }
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_release_tag_from_github_redirect_location() {
        assert_eq!(
            parse_release_tag_from_location(
                "https://github.com/LLsetnow/BD2ModPreview/releases/tag/v1.0.19"
            ),
            Some("v1.0.19")
        );
        assert_eq!(
            parse_release_tag_from_location(
                "/LLsetnow/BD2ModPreview/releases/tag/v1.0.19/?foo=bar"
            ),
            Some("v1.0.19")
        );
        assert_eq!(
            parse_release_tag_from_location("https://github.com/LLsetnow/BD2ModPreview/releases"),
            None
        );
    }

    #[test]
    fn parses_sha256sums_entry_for_mod_preview() {
        let content = "\
36879c7b67aa0c01106a85e8712f668aae03100b4112e270608d8dc3f5cfa012  BD2ModPreview_1.0.19_x64_en-US.msi
abc0f1182eafb0e769df5a8988b2f58f14e8bc9428e34cf2c56ea95147de119f *BD2ModPreview_1.0.19_x64-setup.exe
C3F0D60F746B7A58DA0D86096946DC7926D2E33C66B328D401466B55E5BA40AB  ./BD2ModPreview.exe
";
        assert_eq!(
            parse_sha256_sums(content, "BD2ModPreview.exe").as_deref(),
            Some("c3f0d60f746b7a58da0d86096946dc7926d2e33c66b328d401466b55e5ba40ab")
        );
        assert_eq!(parse_sha256_sums(content, "Missing.exe"), None);
    }

    #[test]
    fn rejects_invalid_or_installer_local_files() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("tools").join("BD2ModPreview.exe");

        let bad_exe = dir.path().join("BD2ModPreview.exe");
        std::fs::write(&bad_exe, b"not a valid PE").unwrap();
        assert!(matches!(
            install_local_executable_to_dest(&bad_exe, &dest),
            Err(ModPreviewUpdateError::InvalidExecutable)
        ));
        assert!(!dest.exists());

        let setup_exe = dir.path().join("BD2ModPreview_1.0.19_x64-setup.exe");
        std::fs::write(&setup_exe, b"MZfake").unwrap();
        assert!(matches!(
            install_local_executable_to_dest(&setup_exe, &dest),
            Err(ModPreviewUpdateError::InvalidExecutable)
        ));
    }
}
