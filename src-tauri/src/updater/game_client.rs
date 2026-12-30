use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crc32fast::Hasher as Crc32Hasher;
use futures_util::StreamExt;
use log::{info, warn};
use regex::bytes::Regex as BytesRegex;
use reqwest::header::{CACHE_CONTROL, CONTENT_LENGTH, CONTENT_RANGE, RANGE};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use tempfile::TempDir;
use zip::ZipArchive;

pub const CDN_BASE: &str = "https://pc.bd2.pmang.cloud/browndust2starter/games";
pub const MANIFEST_BASE: &str = "https://pc.bd2.pmang.cloud/browndust2starter/games/10000001";
pub const META_PATH: &str = "BrownDust II_Data/globalgamemanagers";
const BLOCK_SIZE: usize = 1024 * 1024;
const SIZE_LIMIT: u64 = 4 * 1024 * 1024 * 1024;
const META_MAX_SIZE: u64 = 32 * 1024 * 1024;

const REQUIRED_FILES: [&str; 5] = [
    "BrownDust II.exe",
    META_PATH,
    "BrownDust II_Data/Managed/Assembly-CSharp.dll",
    "BrownDust II_Data/StreamingAssets/aa/catalog.json",
    "UnityPlayer.dll",
];

const ALLOWED_DIRS: [&str; 3] = [
    "BrownDust II_Data",
    "MonoBleedingEdge",
    "BrownDust II_BurstDebugInformation_DoNotShip",
];

const ALLOWED_FILES: [&str; 4] = [
    "BrownDust II.exe",
    "UnityPlayer.dll",
    "UnityCrashHandler64.exe",
    "manifest.xml",
];

const BUSY_PROCESSES: [&str; 4] = [
    "browndust ii.exe",
    "browndust2starter.exe",
    "bd2startersetup.exe",
    "bd2startersetup_gpg_240430.exe",
];

const RESERVED_WINDOWS_NAMES: [&str; 22] = [
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GameChannel {
    Pc,
    Gpg,
    Pc2,
}

impl GameChannel {
    pub fn parse(raw: Option<&str>, game_dir_hint: Option<&str>) -> Result<Self, String> {
        match raw.map(str::trim).filter(|s| !s.is_empty()) {
            Some("pc") | Some("10000002") => Ok(Self::Pc),
            Some("gpg") | Some("10000001") => Ok(Self::Gpg),
            Some("pc2") | Some("10000003") => Ok(Self::Pc2),
            Some(other) => Err(format!("Unsupported channel: {other}")),
            None => Ok(channel_from_path_hint(game_dir_hint).unwrap_or(Self::Pc)),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pc => "pc",
            Self::Gpg => "gpg",
            Self::Pc2 => "pc2",
        }
    }

    pub fn ssn(self) -> &'static str {
        match self {
            Self::Pc => "10000002",
            Self::Gpg => "10000001",
            Self::Pc2 => "10000003",
        }
    }

    pub fn service(self) -> &'static str {
        match self {
            Self::Pc => "bd2",
            Self::Gpg => "bd2_gpg",
            Self::Pc2 => "bd2_pc2",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LastFileInfo {
    pub version: String,
    pub file: String,
    pub file_size: u64,
    pub unziped_size: u64,
    pub tied_crc: String,
}

#[derive(Debug, Deserialize)]
struct ChannelConfigResponse {
    extends: String,
    environment: String,
    install_path: String,
    settings: ServiceSettings,
}

#[derive(Debug, Deserialize)]
struct ServiceSettings {
    service: String,
}

#[derive(Debug, Deserialize)]
struct PatchEntry {
    version: String,
    tied_crc: String,
}

#[derive(Debug, Deserialize)]
struct GameManifestResponse {
    result: i64,
    environment: String,
    download_url: String,
    last_version: String,
    last_file: LastFileInfo,
    #[serde(default)]
    patchs: Vec<PatchEntry>,
    settings: Option<ServiceSettings>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameClientStatus {
    pub channel: GameChannel,
    pub game_root: String,
    pub installed_version: String,
    pub installed_build: String,
    pub official_build: String,
    pub update_available: bool,
    pub package_size_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameClientUpdateResult {
    pub channel: GameChannel,
    pub game_root: String,
    pub previous_version: String,
    pub previous_build: String,
    pub target_version: String,
    pub target_build: String,
    pub changed_files: usize,
    pub added_files: usize,
    pub removed_files: usize,
    pub applied: bool,
    pub already_latest: bool,
    pub cache_path: Option<String>,
    pub backup_path: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", content = "data", rename_all_fields = "camelCase")]
pub enum GameUpdateEvent {
    #[serde(rename_all = "camelCase")]
    Stage {
        stage: String,
        message: String,
    },
    #[serde(rename_all = "camelCase")]
    ClientDownloadProgress {
        downloaded_bytes: u64,
        total_bytes: u64,
        speed_bytes_per_sec: f64,
    },
    #[serde(rename_all = "camelCase")]
    ClientDiffPreview {
        target_version: String,
        changed_files: usize,
        added_files: usize,
        removed_files: usize,
    },
    #[serde(rename_all = "camelCase")]
    ResourcesProgress {
        completed_bundles: usize,
        total_bundles: usize,
        failed_bundles: usize,
        downloaded_bytes: u64,
        total_bytes: u64,
        speed_bytes_per_sec: f64,
    },
    #[serde(rename_all = "camelCase")]
    Log {
        message: String,
    },
}

pub fn build_strict_http_client(timeout: Duration) -> Result<Client, String> {
    Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(timeout)
        .user_agent("BD2ModManager-GameUpdater")
        .build()
        .map_err(|e| format!("Failed to build HTTP client: {e}"))
}

fn is_valid_build(s: &str) -> bool {
    s.len() == 11 && s.starts_with("20") && s.bytes().all(|b| b.is_ascii_digit())
}

fn is_hex_n(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn validate_channel_config(cfg: &ChannelConfigResponse, channel: GameChannel) -> Result<(), String> {
    let expected_extends = format!("{MANIFEST_BASE}/game.json");
    let expected_dir = format!("BrownDust2_{}", channel.ssn());
    if cfg.extends != expected_extends
        || cfg.settings.service != channel.service()
        || cfg.environment != "LIVE"
        || !cfg.install_path.eq_ignore_ascii_case(&expected_dir)
    {
        return Err(format!("Unexpected official channel metadata: {}", channel.ssn()));
    }
    Ok(())
}

fn validate_game_manifest(data: &GameManifestResponse, channel: GameChannel) -> Result<(), String> {
    // The verified PC and PC2 channel configs both extend the GPG base manifest.
    let service = data.settings.as_ref().map(|s| s.service.as_str()).unwrap_or("");
    if service != GameChannel::Gpg.service() {
        return Err(format!("Unexpected common manifest service for channel {}", channel.ssn()));
    }

    let info = &data.last_file;
    let ver = &data.last_version;
    let expected_file = format!("/{ver}.tied.dat");
    if data.result != 0
        || data.environment != "LIVE"
        || data.download_url != MANIFEST_BASE
        || !is_valid_build(ver)
        || ver != &info.version
        || info.file != expected_file
        || !(0 < info.file_size && info.file_size < SIZE_LIMIT)
        || !(0 < info.unziped_size && info.unziped_size < SIZE_LIMIT)
        || !is_hex_n(&info.tied_crc, 8)
    {
        return Err(format!("Unexpected official manifest metadata: {ver}"));
    }
    Ok(())
}

pub async fn fetch_manifest(
    client: &Client,
    channel: GameChannel,
) -> Result<(LastFileInfo, HashMap<String, String>), String> {
    if channel != GameChannel::Gpg {
        let cfg_url = format!("{CDN_BASE}/{}.json", channel.ssn());
        let resp = client
            .get(&cfg_url)
            .header(CACHE_CONTROL, "no-cache")
            .send()
            .await
            .map_err(|e| format!("Failed to fetch channel config: {e}"))?;
        if resp.status() != StatusCode::OK {
            return Err(format!("Unexpected channel config status: {}", resp.status()));
        }
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("Failed to read channel config: {e}"))?;
        if bytes.len() > BLOCK_SIZE {
            return Err("Channel config response exceeds size limit".to_string());
        }
        let cfg: ChannelConfigResponse = serde_json::from_slice(&bytes)
            .map_err(|e| format!("Invalid channel config JSON: {e}"))?;
        validate_channel_config(&cfg, channel)?;
    }

    let game_url = format!("{MANIFEST_BASE}/game.json");
    let resp = client
        .get(&game_url)
        .header(CACHE_CONTROL, "no-cache")
        .send()
        .await
        .map_err(|e| format!("Failed to fetch official game manifest: {e}"))?;
    if resp.status() != StatusCode::OK {
        return Err(format!("Unexpected game manifest status: {}", resp.status()));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("Failed to read game manifest: {e}"))?;
    if bytes.len() > BLOCK_SIZE {
        return Err("Game manifest response exceeds size limit".to_string());
    }
    let data: GameManifestResponse = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Invalid game manifest JSON: {e}"))?;

    validate_game_manifest(&data, channel)?;
    let info = data.last_file;
    let history = data
        .patchs
        .into_iter()
        .map(|p| (p.version, p.tied_crc))
        .collect();
    Ok((info, history))
}

#[cfg(windows)]
fn normalize_windows_path(path: &Path) -> String {
    let s = path.to_string_lossy();
    let stripped = s.strip_prefix(r"\\?\").unwrap_or(&s);
    stripped.replace('/', "\\").trim_end_matches('\\').to_ascii_lowercase()
}

pub fn ensure_real_path(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    #[cfg(windows)]
    {
        let canonical = fs::canonicalize(path)
            .map_err(|e| format!("Failed to resolve path {}: {e}", path.display()))?;
        if normalize_windows_path(&canonical) != normalize_windows_path(path) {
            return Err(format!("Local path conflict or symlink detected: {}", path.display()));
        }
    }
    Ok(())
}

#[cfg(windows)]
pub fn read_installed(channel: GameChannel) -> Result<(PathBuf, String), String> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};
    use winreg::RegKey;

    let subkey = format!(r"SOFTWARE\NEOWIZ\Browndust2Starter\{}", channel.ssn());
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .open_subkey_with_flags(&subkey, KEY_READ)
        .map_err(|_| {
            format!(
                "Missing BrownDust2 registry entry for channel {} ({})",
                channel.as_str(),
                channel.ssn()
            )
        })?;
    let root_str: String = key
        .get_value("path")
        .map_err(|e| format!("Failed to read game path from registry: {e}"))?;
    let build: String = key
        .get_value("version")
        .map_err(|e| format!("Failed to read game build from registry: {e}"))?;
    let env_val: String = key
        .get_value("environment")
        .map_err(|e| format!("Failed to read game environment from registry: {e}"))?;

    let root = PathBuf::from(&root_str);
    if env_val != "LIVE" {
        return Err(format!("Unsupported game environment: {env_val}"));
    }

    let expected_dir_name = format!("browndust2_{}", channel.ssn());
    let dir_matches = root
        .file_name()
        .and_then(|n| n.to_str())
        .map(|n| n.eq_ignore_ascii_case(&expected_dir_name))
        .unwrap_or(false);

    if !root.is_absolute() || !dir_matches || !is_valid_build(&build) {
        return Err(format!(
            "Installation directory or registry channel mismatch: {}",
            root.display()
        ));
    }
    ensure_real_path(&root)?;
    if !root.is_dir() {
        return Err(format!(
            "Missing installation directory for channel {} ({}) at {}",
            channel.as_str(),
            channel.ssn(),
            root.display()
        ));
    }

    for req in REQUIRED_FILES.iter().chain(std::iter::once(&"launcher.settings")) {
        if !root.join(req).is_file() {
            return Err(format!(
                "Incomplete installation (missing {req}) at {}",
                root.display()
            ));
        }
    }

    let settings_raw = fs::read_to_string(root.join("launcher.settings"))
        .map_err(|e| format!("Failed to read launcher.settings: {e}"))?;
    let settings_clean = settings_raw.trim_start_matches('\u{feff}');
    let settings: ServiceSettings = serde_json::from_str(settings_clean)
        .map_err(|e| format!("Invalid launcher.settings JSON: {e}"))?;
    if settings.service != channel.service() {
        return Err(format!(
            "Channel service mismatch in launcher.settings: expected {}, got {}",
            channel.service(),
            settings.service
        ));
    }

    let mut tied_files = Vec::new();
    for entry in fs::read_dir(&root)
        .map_err(|e| format!("Failed to read game directory {}: {e}", root.display()))?
    {
        let entry = entry.map_err(|e| format!("Failed to read directory entry: {e}"))?;
        let name = entry.file_name();
        if let Some(name_str) = name.to_str() {
            if name_str.to_ascii_lowercase().ends_with(".tied.dat") {
                tied_files.push(entry.path());
            }
        }
    }
    let expected_tied = root.join(format!("{build}.tied.dat"));
    if tied_files.len() != 1
        || normalize_windows_path(&tied_files[0]) != normalize_windows_path(&expected_tied)
    {
        return Err(format!(
            "Version package mismatch in {}: expected only {}",
            root.display(),
            expected_tied.display()
        ));
    }

    Ok((root, build))
}

#[cfg(not(windows))]
pub fn read_installed(_channel: GameChannel) -> Result<(PathBuf, String), String> {
    Err("Game client updater is only supported on Windows.".to_string())
}

// Match only a complete installation directory name, not an arbitrary string containing an ID.
fn channel_from_path_hint(game_dir_hint: Option<&str>) -> Option<GameChannel> {
    let last_component = game_dir_hint?
        .trim()
        .trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()?;
    if last_component.eq_ignore_ascii_case("BrownDust2_10000001") {
        Some(GameChannel::Gpg)
    } else if last_component.eq_ignore_ascii_case("BrownDust2_10000002") {
        Some(GameChannel::Pc)
    } else if last_component.eq_ignore_ascii_case("BrownDust2_10000003") {
        Some(GameChannel::Pc2)
    } else {
        None
    }
}

fn select_channel_from_roots(
    game_dir_hint: Option<&str>,
    pc_root: Option<&str>,
    gpg_root: Option<&str>,
    pc2_root: Option<&str>,
) -> GameChannel {
    let order = [GameChannel::Pc, GameChannel::Gpg, GameChannel::Pc2];
    let root_for = |ch: GameChannel| match ch {
        GameChannel::Pc => pc_root,
        GameChannel::Gpg => gpg_root,
        GameChannel::Pc2 => pc2_root,
    };

    if let Some(hint_norm) = game_dir_hint.map(str::trim).filter(|s| !s.is_empty()) {
        for ch in order {
            if root_for(ch).is_some_and(|root| root.eq_ignore_ascii_case(hint_norm)) {
                return ch;
            }
        }
    }
    // If the configured path names a specific official channel, never fall back to
    // another installation merely because that channel's registry entry/files are broken.
    // The status check should surface the actual channel's diagnostic error instead.
    if let Some(ch) = channel_from_path_hint(game_dir_hint) {
        return ch;
    }
    for ch in order {
        if root_for(ch).is_some() {
            return ch;
        }
    }
    order[0]
}

#[cfg(windows)]
pub fn detect_installed_channel(game_dir_hint: Option<&str>) -> GameChannel {
    let normalized_hint = game_dir_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| normalize_windows_path(Path::new(s)));
    let pc_root = read_installed(GameChannel::Pc)
        .ok()
        .map(|(root, _)| normalize_windows_path(&root));
    let gpg_root = read_installed(GameChannel::Gpg)
        .ok()
        .map(|(root, _)| normalize_windows_path(&root));
    let pc2_root = read_installed(GameChannel::Pc2)
        .ok()
        .map(|(root, _)| normalize_windows_path(&root));

    select_channel_from_roots(
        normalized_hint.as_deref(),
        pc_root.as_deref(),
        gpg_root.as_deref(),
        pc2_root.as_deref(),
    )
}

#[cfg(not(windows))]
pub fn detect_installed_channel(game_dir_hint: Option<&str>) -> GameChannel {
    channel_from_path_hint(game_dir_hint).unwrap_or(GameChannel::Pc)
}

#[cfg(windows)]
fn set_registry_version(
    channel: GameChannel,
    root: &Path,
    before: &str,
    after: &str,
) -> Result<(), String> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};
    use winreg::RegKey;

    let subkey = format!(r"SOFTWARE\NEOWIZ\Browndust2Starter\{}", channel.ssn());
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key = hkcu
        .open_subkey_with_flags(&subkey, KEY_READ | KEY_SET_VALUE)
        .map_err(|e| format!("Failed to open registry key for writing: {e}"))?;

    let current_path: String = key
        .get_value("path")
        .map_err(|e| format!("Failed to verify registry path: {e}"))?;
    let current_ver: String = key
        .get_value("version")
        .map_err(|e| format!("Failed to verify registry version: {e}"))?;
    if normalize_windows_path(Path::new(&current_path)) != normalize_windows_path(root)
        || current_ver != before
    {
        return Err("Registry state changed unexpectedly during update".to_string());
    }
    key.set_value("version", &after)
        .map_err(|e| format!("Failed to update registry version: {e}"))?;
    Ok(())
}

#[cfg(windows)]
fn check_registry_writable(channel: GameChannel) -> Result<(), String> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE};
    use winreg::RegKey;
    let subkey = format!(r"SOFTWARE\NEOWIZ\Browndust2Starter\{}", channel.ssn());
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    hkcu.open_subkey_with_flags(&subkey, KEY_READ | KEY_SET_VALUE)
        .map_err(|e| format!("Registry key is not writable: {e}"))?;
    Ok(())
}

#[cfg(windows)]
pub fn check_game_idle() -> Result<(), String> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };

    let mut busy = HashSet::new();
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Err("Failed to enumerate running processes".to_string());
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snapshot, &mut entry) != 0 {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = OsString::from_wide(&entry.szExeFile[..len])
                    .to_string_lossy()
                    .to_ascii_lowercase();
                if BUSY_PROCESSES.contains(&name.as_str()) {
                    busy.insert(name);
                }
                if Process32NextW(snapshot, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snapshot);
    }

    if !busy.is_empty() {
        let mut list: Vec<String> = busy.into_iter().collect();
        list.sort();
        return Err(format!(
            "Close the game and launcher first: {}",
            list.join(", ")
        ));
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn check_game_idle() -> Result<(), String> {
    Ok(())
}

#[cfg(windows)]
pub fn free_disk_space(path: &Path) -> Result<u64, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    wide.push(0);
    let mut free_bytes_available: u64 = 0;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free_bytes_available,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(format!(
            "Failed to query free disk space for {}",
            path.display()
        ));
    }
    Ok(free_bytes_available)
}

#[cfg(not(windows))]
pub fn free_disk_space(_path: &Path) -> Result<u64, String> {
    Ok(u64::MAX)
}

pub fn extract_game_version(data: &[u8]) -> Result<String, String> {
    let re = BytesRegex::new(r"2\.[0-9]{1,3}\.[0-9]{1,3}").unwrap();
    let mut versions = HashSet::new();
    for m in re.find_iter(data) {
        let start = m.start();
        let end = m.end();
        if start < 4 {
            continue;
        }
        if start > 0 && (data[start - 1].is_ascii_digit() || data[start - 1] == b'.') {
            continue;
        }
        if end < data.len() && (data[end].is_ascii_digit() || data[end] == b'.') {
            continue;
        }
        let prefix = u32::from_le_bytes([
            data[start - 4],
            data[start - 3],
            data[start - 2],
            data[start - 1],
        ]) as usize;
        if prefix == m.as_bytes().len() {
            if let Ok(ver) = std::str::from_utf8(m.as_bytes()) {
                versions.insert(ver.to_string());
            }
        }
    }
    if versions.len() != 1 {
        return Err(format!(
            "Could not uniquely determine game version from {META_PATH}"
        ));
    }
    Ok(versions.into_iter().next().unwrap())
}

pub fn safe_zip_name(raw_name: &str, unix_mode: Option<u32>) -> Result<String, String> {
    let name = raw_name.trim_end_matches('/');
    if name.is_empty()
        || !name.is_ascii()
        || name.contains('\\')
        || name.contains(':')
        || name.starts_with('/')
    {
        return Err(format!("Unsafe archive entry path: {raw_name}"));
    }
    if let Some(mode) = unix_mode {
        if (mode & 0o170000) == 0o120000 {
            return Err(format!("Symlink not allowed in archive: {raw_name}"));
        }
    }

    let parts: Vec<&str> = name.split('/').collect();
    for part in &parts {
        if part.is_empty()
            || *part == "."
            || *part == ".."
            || part.ends_with('.')
            || part.ends_with(' ')
        {
            return Err(format!("Invalid archive path component: {raw_name}"));
        }
        let stem = part.split('.').next().unwrap_or(part).to_ascii_uppercase();
        if RESERVED_WINDOWS_NAMES.contains(&stem.as_str()) {
            return Err(format!("Reserved Windows name in archive: {raw_name}"));
        }
    }

    if !ALLOWED_FILES.contains(&name) && !ALLOWED_DIRS.contains(&parts[0]) {
        return Err(format!("Unexpected file in official archive: {raw_name}"));
    }
    Ok(name.to_string())
}

pub fn fingerprint_file(path: &Path) -> Result<(u64, u32), String> {
    let mut file =
        File::open(path).map_err(|e| format!("Failed to open {}: {e}", path.display()))?;
    let mut hasher = Crc32Hasher::new();
    let mut buf = vec![0u8; BLOCK_SIZE];
    let mut total = 0u64;
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((total, hasher.finalize()))
}

struct InnerZipPackage {
    inner_file: File,
    index: BTreeMap<String, (u64, u32)>,
}

fn open_two_layer_package(
    package_path: &Path,
    build: &str,
    expected_crc_hex: Option<&str>,
    scratch_dir: &Path,
    expected_info: Option<&LastFileInfo>,
) -> Result<InnerZipPackage, String> {
    let outer_file = File::open(package_path)
        .map_err(|e| format!("Failed to open package {}: {e}", package_path.display()))?;
    let outer_len = outer_file
        .metadata()
        .map_err(|e| format!("Failed to stat package {}: {e}", package_path.display()))?
        .len();
    let mut outer = ZipArchive::new(outer_file)
        .map_err(|e| format!("Invalid outer ZIP {}: {e}", package_path.display()))?;

    if outer.len() != 1 {
        return Err(format!(
            "Expected 1 entry in outer package {}, found {}",
            package_path.display(),
            outer.len()
        ));
    }

    let mut inner_temp = tempfile::tempfile_in(scratch_dir)
        .map_err(|e| format!("Failed to create temporary inner ZIP file: {e}"))?;

    {
        let mut item = outer
            .by_index(0)
            .map_err(|e| format!("Failed to read outer ZIP entry: {e}"))?;
        let expected_inner_name = format!("{build}.tied");
        let item_name = item
            .name()
            .map_err(|e| format!("Invalid outer entry name in {}: {e}", package_path.display()))?;
        if item_name.as_ref() != expected_inner_name || !(0 < item.size() && item.size() <= SIZE_LIMIT) {
            return Err(format!(
                "Unexpected outer package entry in {}",
                package_path.display()
            ));
        }
        if let Some(crc_hex) = expected_crc_hex {
            let expected_crc = u32::from_str_radix(crc_hex, 16)
                .map_err(|_| format!("Invalid CRC hex: {crc_hex}"))?;
            if item.crc32() != expected_crc {
                return Err(format!(
                    "Outer package CRC mismatch for {}",
                    package_path.display()
                ));
            }
        }
        if let Some(info) = expected_info {
            if item.size() != info.unziped_size
                || !(info.file_size <= outer_len && outer_len <= info.file_size + BLOCK_SIZE as u64)
            {
                return Err(format!(
                    "Outer package size mismatch for {}",
                    package_path.display()
                ));
            }
        }

        let expected_size = item.size();
        let expected_crc = item.crc32();
        let mut hasher = Crc32Hasher::new();
        let mut buf = vec![0u8; BLOCK_SIZE];
        let mut copied = 0u64;
        loop {
            let n = item
                .read(&mut buf)
                .map_err(|e| format!("Failed to decompress outer package: {e}"))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            inner_temp
                .write_all(&buf[..n])
                .map_err(|e| format!("Failed to write inner package temp file: {e}"))?;
            copied += n as u64;
        }
        if copied != expected_size || hasher.finalize() != expected_crc {
            return Err(format!(
                "Inner package verification failed for {}",
                package_path.display()
            ));
        }
    }

    inner_temp
        .seek(SeekFrom::Start(0))
        .map_err(|e| format!("Failed to rewind inner package: {e}"))?;

    let mut inner = ZipArchive::new(&mut inner_temp)
        .map_err(|e| format!("Invalid inner ZIP {}: {e}", package_path.display()))?;
    let mut index = BTreeMap::new();
    let mut seen_lower = HashSet::new();
    let mut total_uncompressed = 0u64;

    for i in 0..inner.len() {
        let entry = inner
            .by_index_raw(i)
            .map_err(|e| format!("Failed to inspect inner ZIP entry: {e}"))?;
        let entry_name = entry
            .name()
            .map_err(|e| format!("Invalid inner entry name: {e}"))?;
        let name = safe_zip_name(entry_name.as_ref(), entry.unix_mode())?;
        let lower = name.to_ascii_lowercase();
        if !seen_lower.insert(lower) {
            return Err(format!("Case-insensitive duplicate entry in archive: {name}"));
        }
        if !entry.is_dir() {
            total_uncompressed = total_uncompressed.saturating_add(entry.size());
            index.insert(name, (entry.size(), entry.crc32()));
        }
    }

    for req in REQUIRED_FILES {
        if !index.contains_key(req) {
            return Err(format!(
                "Official package {} is missing required file {req}",
                package_path.display()
            ));
        }
    }
    if total_uncompressed > SIZE_LIMIT {
        return Err("Inner package total size exceeds safety limit".to_string());
    }
    if index[META_PATH].0 >= META_MAX_SIZE {
        return Err("globalgamemanagers exceeds size limit".to_string());
    }

    drop(inner);
    inner_temp
        .seek(SeekFrom::Start(0))
        .map_err(|e| format!("Failed to rewind inner package: {e}"))?;

    Ok(InnerZipPackage {
        inner_file: inner_temp,
        index,
    })
}

fn verify_paths(
    root: &Path,
    expected: &BTreeMap<String, (u64, u32)>,
    absent: &HashSet<String>,
) -> Result<(), String> {
    let mut all_names: Vec<&str> = expected
        .keys()
        .map(String::as_str)
        .chain(absent.iter().map(String::as_str))
        .collect();
    all_names.sort_unstable();
    all_names.dedup();

    for name in all_names {
        let path = root.join(name);
        ensure_real_path(&path)?;
        if absent.contains(name) {
            if path.symlink_metadata().is_ok() {
                return Err(format!("Local file conflict (unexpected file): {}", path.display()));
            }
        } else if let Some(&expected_fp) = expected.get(name) {
            if !path.is_file() || fingerprint_file(&path)? != expected_fp {
                return Err(format!(
                    "Local official file modified or missing: {}",
                    path.display()
                ));
            }
        }
    }
    Ok(())
}

async fn download_package_with_resume<F>(
    client: &Client,
    info: &LastFileInfo,
    dest_part: &Path,
    cancel: &Arc<AtomicBool>,
    emit: &F,
) -> Result<(), String>
where
    F: Fn(GameUpdateEvent) + Send + Sync,
{
    let url = format!("{MANIFEST_BASE}{}", info.file);
    let mut total_size: Option<u64> = None;

    for attempt in 0..4u32 {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".to_string());
        }
        let mut offset = dest_part.metadata().map(|m| m.len()).unwrap_or(0);
        let mut req = client.get(&url);
        if offset > 0 {
            req = req.header(RANGE, format!("bytes={offset}-"));
        }

        let res = match req.send().await {
            Ok(r) => r,
            Err(err) => {
                if attempt == 3 {
                    return Err(format!("Failed to download package: {err}"));
                }
                warn!("Client package download attempt {} failed: {err}", attempt + 1);
                tokio::time::sleep(Duration::from_secs(1 << attempt)).await;
                continue;
            }
        };

        let content_len = res
            .headers()
            .get(CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok())
            .ok_or_else(|| "Missing Content-Length header on package response".to_string())?;

        match res.status() {
            StatusCode::OK => {
                total_size = Some(content_len);
                offset = 0;
            }
            StatusCode::PARTIAL_CONTENT => {
                let expected_total = total_size
                    .ok_or_else(|| "Unexpected 206 without known total size".to_string())?;
                let expected_range =
                    format!("bytes {offset}-{}/{expected_total}", expected_total - 1);
                let actual_range = res
                    .headers()
                    .get(CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                if offset == 0 || offset + content_len != expected_total || actual_range != expected_range {
                    return Err(format!("Unexpected Content-Range header: {actual_range}"));
                }
            }
            other => {
                return Err(format!("Unexpected package HTTP status: {other}"));
            }
        }

        let expected_size = total_size.unwrap();
        if !(info.file_size <= expected_size && expected_size <= info.file_size + BLOCK_SIZE as u64)
        {
            return Err(format!(
                "Downloaded package size {expected_size} out of expected range for {}",
                info.version
            ));
        }

        let mut file = if offset > 0 {
            OpenOptions::new()
                .append(true)
                .open(dest_part)
                .map_err(|e| format!("Failed to open partial package: {e}"))?
        } else {
            File::create(dest_part)
                .map_err(|e| format!("Failed to create partial package: {e}"))?
        };

        let mut written = offset;
        let mut last_emit = Instant::now();
        let mut last_bytes = written;
        let mut stream = res.bytes_stream();
        let mut stream_err = None;

        while let Some(chunk_res) = stream.next().await {
            if cancel.load(Ordering::Relaxed) {
                return Err("Cancelled".to_string());
            }
            match chunk_res {
                Ok(chunk) => {
                    written += chunk.len() as u64;
                    if written > expected_size {
                        return Err("Downloaded data exceeded expected package size".to_string());
                    }
                    file.write_all(&chunk)
                        .map_err(|e| format!("Failed to write package data: {e}"))?;
                    let elapsed = last_emit.elapsed();
                    if elapsed >= Duration::from_millis(250) {
                        let speed = (written - last_bytes) as f64 / elapsed.as_secs_f64();
                        emit(GameUpdateEvent::ClientDownloadProgress {
                            downloaded_bytes: written,
                            total_bytes: expected_size,
                            speed_bytes_per_sec: speed,
                        });
                        last_emit = Instant::now();
                        last_bytes = written;
                    }
                }
                Err(err) => {
                    stream_err = Some(err);
                    break;
                }
            }
        }

        file.flush()
            .map_err(|e| format!("Failed to flush package file: {e}"))?;

        if let Some(err) = stream_err {
            if attempt == 3 {
                return Err(format!("Package download interrupted: {err}"));
            }
            warn!("Package stream interrupted (attempt {}): {err}", attempt + 1);
            tokio::time::sleep(Duration::from_secs(1 << attempt)).await;
            continue;
        }

        if written != expected_size {
            if attempt == 3 {
                return Err("Package download ended prematurely".to_string());
            }
            tokio::time::sleep(Duration::from_secs(1 << attempt)).await;
            continue;
        }

        emit(GameUpdateEvent::ClientDownloadProgress {
            downloaded_bytes: written,
            total_bytes: expected_size,
            speed_bytes_per_sec: 0.0,
        });
        return Ok(());
    }

    Err("Failed to download game package after retries".to_string())
}

#[derive(Serialize)]
struct BackupPlan<'a> {
    root: String,
    before: &'a str,
    after: &'a str,
    added: Vec<String>,
    saved: Vec<String>,
}

fn commit_update(
    channel: GameChannel,
    root: &Path,
    stage: &Path,
    old: &BTreeMap<String, (u64, u32)>,
    new: &BTreeMap<String, (u64, u32)>,
    before: &str,
    after: &str,
) -> Result<PathBuf, String> {
    let added: HashSet<String> = new
        .keys()
        .filter(|k| !old.contains_key(*k))
        .cloned()
        .collect();
    let removed: HashSet<String> = old
        .keys()
        .filter(|k| !new.contains_key(*k))
        .cloned()
        .collect();
    let changed: HashSet<String> = old
        .iter()
        .filter(|(k, v)| new.get(*k).is_some_and(|nv| nv != *v))
        .map(|(k, _)| k.clone())
        .collect();

    check_game_idle()?;
    let (cur_root, cur_build) = read_installed(channel)?;
    if cur_root != root || cur_build != before {
        return Err("Game installation changed before commit".to_string());
    }
    verify_paths(root, old, &added)?;
    #[cfg(windows)]
    check_registry_writable(channel)?;

    let backups_parent = stage
        .parent()
        .ok_or_else(|| "Invalid staging parent directory".to_string())?;
    let suffix = &uuid::Uuid::new_v4().simple().to_string()[..8];
    let backup = backups_parent.join(format!("backup-{before}-{suffix}"));
    fs::create_dir_all(&backup)
        .map_err(|e| format!("Failed to create backup directory {}: {e}", backup.display()))?;

    let mut saved_sorted: Vec<String> = changed.union(&removed).cloned().collect();
    saved_sorted.sort();
    let mut added_sorted: Vec<String> = added.iter().cloned().collect();
    added_sorted.sort();
    let mut to_place_sorted: Vec<String> = changed.union(&added).cloned().collect();
    to_place_sorted.sort();

    let plan = BackupPlan {
        root: root.to_string_lossy().to_string(),
        before,
        after,
        added: added_sorted,
        saved: saved_sorted.clone(),
    };
    let plan_json =
        serde_json::to_string_pretty(&plan).map_err(|e| format!("Failed to serialize plan: {e}"))?;
    fs::write(backup.join("plan.json"), plan_json)
        .map_err(|e| format!("Failed to write backup plan.json: {e}"))?;

    let mut moved: Vec<String> = Vec::new();
    let mut placed: Vec<String> = Vec::new();

    let apply_result: Result<(), String> = (|| {
        for name in &saved_sorted {
            let dst = backup.join(name);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("Failed to create backup dir for {name}: {e}"))?;
            }
            fs::rename(root.join(name), &dst)
                .map_err(|e| format!("Failed to move original {name} to backup: {e}"))?;
            moved.push(name.clone());
        }

        for name in &to_place_sorted {
            let dst = root.join(name);
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("Failed to create game dir for {name}: {e}"))?;
            }
            fs::rename(stage.join(name), &dst)
                .map_err(|e| format!("Failed to place updated {name}: {e}"))?;
            placed.push(name.clone());
        }

        verify_paths(root, new, &removed)?;
        #[cfg(windows)]
        set_registry_version(channel, root, before, after)?;
        let (after_root, after_build) = read_installed(channel)?;
        if after_root != root || after_build != after {
            return Err("Post-commit installation verification failed".to_string());
        }
        Ok(())
    })();

    if let Err(err) = apply_result {
        let mut rollback_failures = Vec::new();
        for name in placed.iter().rev() {
            if let Err(e) = fs::rename(root.join(name), stage.join(name)) {
                rollback_failures.push(format!("unplace {name}: {e}"));
            }
        }
        for name in moved.iter().rev() {
            if let Err(e) = fs::rename(backup.join(name), root.join(name)) {
                rollback_failures.push(format!("restore {name}: {e}"));
            }
        }
        #[cfg(windows)]
        {
            if let Ok((_, reg_ver)) = read_installed(channel) {
                if reg_ver == after {
                    if let Err(e) = set_registry_version(channel, root, after, before) {
                        rollback_failures.push(format!("registry rollback: {e}"));
                    }
                }
            }
        }
        if let Err(e) = verify_paths(root, old, &added) {
            rollback_failures.push(format!("verify rollback: {e}"));
        }
        if !rollback_failures.is_empty() {
            return Err(format!(
                "{err} (Rollback incomplete, keep backup at {}: {})",
                backup.display(),
                rollback_failures.join("; ")
            ));
        }
        return Err(format!("{err} (File changes were rolled back cleanly)"));
    }

    Ok(backup)
}

pub async fn check_client_status(channel: GameChannel) -> Result<GameClientStatus, String> {
    let (root, before) = read_installed(channel)?;
    let meta_bytes = fs::read(root.join(META_PATH))
        .map_err(|e| format!("Failed to read {META_PATH}: {e}"))?;
    let installed_version = extract_game_version(&meta_bytes)?;

    let client = build_strict_http_client(Duration::from_secs(30))?;
    let (info, _) = fetch_manifest(&client, channel).await?;
    let after = info.version.clone();
    if after < before {
        return Err(format!(
            "Official build ({after}) is older than installed build ({before})"
        ));
    }

    Ok(GameClientStatus {
        channel,
        game_root: root.to_string_lossy().to_string(),
        installed_version,
        installed_build: before.clone(),
        official_build: after.clone(),
        update_available: after != before,
        package_size_bytes: info.file_size,
    })
}

pub async fn run_client_update<F>(
    channel: GameChannel,
    cache_dir: PathBuf,
    apply: bool,
    cancel: Arc<AtomicBool>,
    emit: F,
) -> Result<GameClientUpdateResult, String>
where
    F: Fn(GameUpdateEvent) + Send + Sync + 'static,
{
    emit(GameUpdateEvent::Stage {
        stage: "checking".to_string(),
        message: "Checking installed game client and official manifest...".to_string(),
    });

    let (root, before) = read_installed(channel)?;
    let meta_bytes = fs::read(root.join(META_PATH))
        .map_err(|e| format!("Failed to read {META_PATH}: {e}"))?;
    let previous_version = extract_game_version(&meta_bytes)?;

    let client = build_strict_http_client(Duration::from_secs(75))?;
    let (info, history) = fetch_manifest(&client, channel).await?;
    let after = info.version.clone();
    if after < before {
        return Err(format!(
            "Official build ({after}) is older than installed build ({before})"
        ));
    }

    if after == before {
        return Ok(GameClientUpdateResult {
            channel,
            game_root: root.to_string_lossy().to_string(),
            previous_version: previous_version.clone(),
            previous_build: before.clone(),
            target_version: previous_version,
            target_build: after,
            changed_files: 0,
            added_files: 0,
            removed_files: 0,
            applied: false,
            already_latest: true,
            cache_path: None,
            backup_path: None,
        });
    }

    if apply {
        check_game_idle()?;
    }

    fs::create_dir_all(&cache_dir)
        .map_err(|e| format!("Failed to create package cache dir: {e}"))?;
    ensure_real_path(&cache_dir)?;

    let work_dir = if apply {
        root.parent()
            .ok_or_else(|| "Invalid game root parent directory".to_string())?
            .join(".bd2-backups")
            .join(channel.ssn())
    } else {
        cache_dir.clone()
    };
    fs::create_dir_all(&work_dir)
        .map_err(|e| format!("Failed to create work dir {}: {e}", work_dir.display()))?;
    ensure_real_path(&work_dir)?;

    let new_name = format!("{after}.tied.dat");
    let old_name = format!("{before}.tied.dat");
    let cached_pkg = cache_dir.join(&new_name);
    ensure_real_path(&cached_pkg)?;

    let mut need = if apply {
        2 * info.unziped_size + info.file_size
    } else {
        info.unziped_size
    } + 256 * BLOCK_SIZE as u64;

    if !cached_pkg.exists() {
        let cache_free = free_disk_space(&cache_dir)?;
        if cache_free < info.file_size + BLOCK_SIZE as u64 {
            return Err(format!(
                "Insufficient free disk space in {}",
                cache_dir.display()
            ));
        }
        if cache_dir.components().next() == work_dir.components().next() {
            need += info.file_size;
        }
    }
    let work_free = free_disk_space(&work_dir)?;
    if work_free < need {
        return Err(format!(
            "Insufficient free disk space in {}",
            work_dir.display()
        ));
    }

    let transfer_dir = TempDir::with_prefix_in("transfer-", &cache_dir)
        .map_err(|e| format!("Failed to create transfer temp dir: {e}"))?;

    let pkg_path = if cached_pkg.exists() {
        cached_pkg.clone()
    } else {
        emit(GameUpdateEvent::Stage {
            stage: "downloadingClient".to_string(),
            message: format!("Downloading official package {after}..."),
        });
        let part_path = transfer_dir.path().join(&new_name);
        download_package_with_resume(&client, &info, &part_path, &cancel, &emit).await?;
        part_path
    };

    if cancel.load(Ordering::Relaxed) {
        return Err("Cancelled".to_string());
    }

    emit(GameUpdateEvent::Stage {
        stage: "verifyingClient".to_string(),
        message: "Verifying package archives and local game files...".to_string(),
    });

    // Run blocking archive verification, extraction, and commit on spawn_blocking
    let emit_arc = Arc::new(emit);
    let emit_blocking = Arc::clone(&emit_arc);
    let info_clone = info.clone();
    let root_clone = root.clone();
    let cached_clone = cached_pkg.clone();
    let pkg_clone = pkg_path.clone();
    let work_clone = work_dir.clone();
    let cancel_blocking = Arc::clone(&cancel);
    let old_crc = history.get(&before).cloned();

    let before_blocking = before.clone();
    let after_blocking = after.clone();

    let (target_version, changed_count, added_count, removed_count, stage_tmp, old_index, new_index) =
        tokio::task::spawn_blocking(move || -> Result<_, String> {
            let stage_tmp = TempDir::with_prefix_in("stage-", &work_clone)
                .map_err(|e| format!("Failed to create stage dir: {e}"))?;
            let stage = stage_tmp.path();

            let old_pkg = open_two_layer_package(
                &root_clone.join(&old_name),
                &before_blocking,
                old_crc.as_deref(),
                stage,
                None,
            )?;
            let mut old = old_pkg.index;
            drop(old_pkg.inner_file);

            if cancel_blocking.load(Ordering::Relaxed) {
                return Err("Cancelled".to_string());
            }

            let mut new_pkg = open_two_layer_package(
                &pkg_clone,
                &after_blocking,
                Some(&info_clone.tied_crc),
                stage,
                Some(&info_clone),
            )?;
            let mut new = new_pkg.index;
            let mut inner = ZipArchive::new(&mut new_pkg.inner_file)
                .map_err(|e| format!("Failed to reopen inner archive: {e}"))?;

            let target_version = {
                let mut meta_entry = inner
                    .by_name(META_PATH)
                    .map_err(|e| format!("Missing {META_PATH} in package: {e}"))?;
                let mut buf = Vec::new();
                meta_entry
                    .read_to_end(&mut buf)
                    .map_err(|e| format!("Failed to read {META_PATH} from package: {e}"))?;
                extract_game_version(&buf)?
            };

            let changed: HashSet<String> = old
                .iter()
                .filter(|(k, v)| new.get(*k).is_some_and(|nv| nv != *v))
                .map(|(k, _)| k.clone())
                .collect();
            let added: HashSet<String> = new
                .keys()
                .filter(|k| !old.contains_key(*k))
                .cloned()
                .collect();
            let removed: HashSet<String> = old
                .keys()
                .filter(|k| !new.contains_key(*k))
                .cloned()
                .collect();

            emit_blocking(GameUpdateEvent::ClientDiffPreview {
                target_version: target_version.clone(),
                changed_files: changed.len(),
                added_files: added.len(),
                removed_files: removed.len(),
            });

            let mut absent = added.clone();
            absent.insert(new_name.clone());
            verify_paths(&root_clone, &old, &absent)?;

            let to_write: HashSet<String> = if apply {
                changed.union(&added).cloned().collect()
            } else {
                HashSet::new()
            };

            let mut buf = vec![0u8; BLOCK_SIZE];
            for (name, &expected_fp) in &new {
                if cancel_blocking.load(Ordering::Relaxed) {
                    return Err("Cancelled".to_string());
                }
                let mut entry = inner
                    .by_name(name)
                    .map_err(|e| format!("Failed to open {name} in inner archive: {e}"))?;
                if to_write.contains(name) {
                    let dest = stage.join(name);
                    if let Some(parent) = dest.parent() {
                        fs::create_dir_all(parent)
                            .map_err(|e| format!("Failed to create stage dir for {name}: {e}"))?;
                    }
                    let mut dst_file = OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(&dest)
                        .map_err(|e| format!("Failed to create staged file {name}: {e}"))?;
                    let mut hasher = Crc32Hasher::new();
                    let mut total = 0u64;
                    loop {
                        let n = entry
                            .read(&mut buf)
                            .map_err(|e| format!("Failed to extract {name}: {e}"))?;
                        if n == 0 {
                            break;
                        }
                        dst_file
                            .write_all(&buf[..n])
                            .map_err(|e| format!("Failed to write staged {name}: {e}"))?;
                        hasher.update(&buf[..n]);
                        total += n as u64;
                    }
                    if (total, hasher.finalize()) != expected_fp {
                        return Err(format!("Staged file verification failed: {name}"));
                    }
                } else {
                    loop {
                        let n = entry
                            .read(&mut buf)
                            .map_err(|e| format!("Failed to verify {name} in archive: {e}"))?;
                        if n == 0 {
                            break;
                        }
                    }
                }
            }

            if pkg_clone != cached_clone {
                fs::rename(&pkg_clone, &cached_clone)
                    .map_err(|e| format!("Failed to move verified package to cache: {e}"))?;
            }

            if apply {
                fs::copy(&cached_clone, stage.join(&new_name))
                    .map_err(|e| format!("Failed to stage {new_name}: {e}"))?;
                old.insert(old_name.clone(), fingerprint_file(&root_clone.join(&old_name))?);
                let new_fp = fingerprint_file(&cached_clone)?;
                new.insert(new_name.clone(), new_fp);
                if fingerprint_file(&stage.join(&new_name))? != new_fp {
                    return Err(format!("Staged package verification failed: {new_name}"));
                }
            }

            Ok((
                target_version,
                changed.len(),
                added.len(),
                removed.len(),
                stage_tmp,
                old,
                new,
            ))
        })
        .await
        .map_err(|e| format!("Client verification task panicked: {e}"))??;

    if !apply {
        return Ok(GameClientUpdateResult {
            channel,
            game_root: root.to_string_lossy().to_string(),
            previous_version,
            previous_build: before,
            target_version,
            target_build: after,
            changed_files: changed_count,
            added_files: added_count,
            removed_files: removed_count,
            applied: false,
            already_latest: false,
            cache_path: Some(cached_pkg.to_string_lossy().to_string()),
            backup_path: None,
        });
    }

    // Re-check manifest right before committing
    let (latest_info, _) = fetch_manifest(&client, channel).await?;
    if latest_info != info {
        return Err("Official manifest changed during update; please retry.".to_string());
    }

    emit_arc(GameUpdateEvent::Stage {
        stage: "applyingClient".to_string(),
        message: "Backing up original files and applying update...".to_string(),
    });

    let root_commit = root.clone();
    let before_commit = before.clone();
    let after_commit = after.clone();
    let backup_path = tokio::task::spawn_blocking(move || {
        let backup = commit_update(
            channel,
            &root_commit,
            stage_tmp.path(),
            &old_index,
            &new_index,
            &before_commit,
            &after_commit,
        )?;
        drop(stage_tmp);
        Ok::<PathBuf, String>(backup)
    })
    .await
    .map_err(|e| format!("Client commit task panicked: {e}"))??;

    info!(
        "Updated BrownDust2 client ({}) from {} to {} ({})",
        channel.as_str(),
        before,
        target_version,
        after
    );

    Ok(GameClientUpdateResult {
        channel,
        game_root: root.to_string_lossy().to_string(),
        previous_version,
        previous_build: before,
        target_version,
        target_build: after,
        changed_files: changed_count,
        added_files: added_count,
        removed_files: removed_count,
        applied: true,
        already_latest: false,
        cache_path: Some(cached_pkg.to_string_lossy().to_string()),
        backup_path: Some(backup_path.to_string_lossy().to_string()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_length_prefixed_game_version() {
        let mut blob = Vec::new();
        blob.extend_from_slice(b"noise2.1.0");
        blob.extend_from_slice(&(7u32.to_le_bytes()));
        blob.extend_from_slice(b"2.41.12");
        blob.extend_from_slice(b"\0trailing");
        assert_eq!(extract_game_version(&blob).unwrap(), "2.41.12");
    }

    #[test]
    fn rejects_ambiguous_game_versions() {
        let mut blob = Vec::new();
        blob.extend_from_slice(&(7u32.to_le_bytes()));
        blob.extend_from_slice(b"2.40.15");
        blob.extend_from_slice(&(7u32.to_le_bytes()));
        blob.extend_from_slice(b"2.41.12");
        assert!(extract_game_version(&blob).is_err());
    }

    #[test]
    fn validates_safe_zip_names() {
        assert_eq!(
            safe_zip_name("BrownDust II.exe", None).unwrap(),
            "BrownDust II.exe"
        );
        assert_eq!(
            safe_zip_name("BrownDust II_Data/Managed/Assembly-CSharp.dll", None).unwrap(),
            "BrownDust II_Data/Managed/Assembly-CSharp.dll"
        );
        assert!(safe_zip_name("../evil.exe", None).is_err());
        assert!(safe_zip_name("BrownDust II_Data/CON.txt", None).is_err());
        assert!(safe_zip_name("BepInEx/core/BepInEx.dll", None).is_err());
        assert!(safe_zip_name("BrownDust II.exe", Some(0o120777)).is_err());
    }

    #[test]
    fn selects_valid_installed_channel_matching_hint_or_available_install() {
        assert_eq!(
            select_channel_from_roots(
                Some(r"d:\games\browndust2_10000001"),
                Some(r"e:\neowiz\browndust2_10000002"),
                Some(r"d:\games\browndust2_10000001"),
                None,
            ),
            GameChannel::Gpg
        );
        // Falls back to the actually installed channel when the hinted one is broken.
        assert_eq!(
            select_channel_from_roots(
                Some(r"d:\steam\browndust ii"),
                None,
                Some(r"d:\games\browndust2_10000001"),
                None,
            ),
            GameChannel::Gpg
        );
        assert_eq!(
            select_channel_from_roots(
                Some(r"d:\games\browndust2_10000001"),
                None,
                None,
                None,
            ),
            GameChannel::Gpg
        );
    }

    #[test]
    fn parses_all_official_channels_and_respects_explicit_selection() {
        for (raw, ssn, service, ch) in [
            ("pc", "10000002", "bd2", GameChannel::Pc),
            ("gpg", "10000001", "bd2_gpg", GameChannel::Gpg),
            ("pc2", "10000003", "bd2_pc2", GameChannel::Pc2),
        ] {
            assert_eq!(GameChannel::parse(Some(raw), None).unwrap(), ch);
            assert_eq!(GameChannel::parse(Some(ssn), None).unwrap(), ch);
            assert_eq!(ch.as_str(), raw);
            assert_eq!(ch.ssn(), ssn);
            assert_eq!(ch.service(), service);
            let hint = format!("E:/Neowiz/Browndust2/BrownDust2_{ssn}/");
            assert_eq!(GameChannel::parse(None, Some(&hint)).unwrap(), ch);
        }
        let pc2 = Some(r"E:\Neowiz\Browndust2\BrownDust2_10000003");
        assert_eq!(GameChannel::parse(Some("pc"), pc2).unwrap(), GameChannel::Pc);
        assert_eq!(GameChannel::parse(Some("gpg"), pc2).unwrap(), GameChannel::Gpg);
        assert!(GameChannel::parse(Some("10000004"), pc2).is_err());
        assert_eq!(channel_from_path_hint(Some("E:/10000003-backups/other")), None);
    }

    #[test]
    fn pc2_path_never_falls_back_to_old_pc_install_and_is_detected_as_only_install() {
        let pc = Some(r"e:\neowiz\browndust2_10000002");
        let gpg = Some(r"d:\games\browndust2_10000001");
        let pc2 = Some(r"e:\neowiz\browndust2_10000003");
        assert_eq!(select_channel_from_roots(pc2, pc, gpg, pc2), GameChannel::Pc2);
        assert_eq!(select_channel_from_roots(pc2, pc, gpg, None), GameChannel::Pc2);
        assert_eq!(select_channel_from_roots(None, None, None, pc2), GameChannel::Pc2);
        assert_eq!(select_channel_from_roots(None, pc, gpg, pc2), GameChannel::Pc);
        assert_eq!(select_channel_from_roots(gpg, pc, None, pc2), GameChannel::Gpg);
        assert_eq!(select_channel_from_roots(pc, None, gpg, pc2), GameChannel::Pc);
    }

    #[test]
    fn pc_and_pc2_validate_exact_official_config_and_reject_cross_channel_metadata() {
        for (channel, service) in [(GameChannel::Pc, "bd2"), (GameChannel::Pc2, "bd2_pc2")] {
            let mut cfg = ChannelConfigResponse {
                extends: format!("{MANIFEST_BASE}/game.json"),
                environment: "LIVE".into(),
                install_path: format!("BrownDust2_{}", channel.ssn()),
                settings: ServiceSettings { service: service.into() },
            };
            assert!(validate_channel_config(&cfg, channel).is_ok());
            let other = if channel == GameChannel::Pc2 { GameChannel::Pc } else { GameChannel::Pc2 };
            assert!(validate_channel_config(&cfg, other).is_err());
            let original_path = cfg.install_path.clone();
            cfg.install_path = format!("BrownDust2_{}", other.ssn());
            assert!(validate_channel_config(&cfg, channel).is_err());
            cfg.install_path = original_path;
            cfg.settings.service = other.service().into();
            assert!(validate_channel_config(&cfg, channel).is_err());
            cfg.settings.service = service.into();
            cfg.environment = "TEST".into();
            assert!(validate_channel_config(&cfg, channel).is_err());
            cfg.environment = "LIVE".into();
            cfg.extends = "https://other.invalid/game.json".into();
            assert!(validate_channel_config(&cfg, channel).is_err());
        }
    }

    #[test]
    fn all_three_channels_validate_shared_base_manifest() {
        // Values observed on official shared game.json on 2026-12-28.
        let mut data = GameManifestResponse {
            result: 0, environment: "LIVE".into(), download_url: MANIFEST_BASE.into(),
            last_version: "20261217000".into(),
            last_file: LastFileInfo {
                version: "20261217000".into(), file: "/20261217000.tied.dat".into(),
                file_size: 396486520, unziped_size: 865729236, tied_crc: "2CA2740E".into(),
            },
            patchs: vec![], settings: Some(ServiceSettings { service: "bd2_gpg".into() }),
        };
        for channel in [GameChannel::Pc, GameChannel::Gpg, GameChannel::Pc2] {
            assert!(validate_game_manifest(&data, channel).is_ok());
        }
        data.download_url = "https://other.invalid".into();
        for channel in [GameChannel::Pc, GameChannel::Gpg, GameChannel::Pc2] {
            assert!(validate_game_manifest(&data, channel).is_err());
        }
        data.download_url = MANIFEST_BASE.into();
        data.last_file.file = "/../bad.tied.dat".into();
        assert!(validate_game_manifest(&data, GameChannel::Pc2).is_err());
        data.last_file.file = "/20261217000.tied.dat".into();
        data.settings = Some(ServiceSettings { service: "bd2_pc2".into() });
        assert!(validate_game_manifest(&data, GameChannel::Pc2).is_err());
    }
}
