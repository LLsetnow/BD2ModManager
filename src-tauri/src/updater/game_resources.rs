use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::StreamExt;
use md5::{Digest, Md5};
use regex::Regex;
use reqwest::header::{CONTENT_LENGTH, CONTENT_RANGE, ETAG, IF_RANGE, RANGE};
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, Semaphore};

use super::game_client::{
    build_strict_http_client, check_game_idle, ensure_real_path, free_disk_space, read_installed,
    GameChannel, GameUpdateEvent,
};

const RESOURCE_HOST: &str = "https://dl.bd2.pmang.cloud";
const RESOURCE_BASE: &str = "/ServerData/StandaloneWindows64/";
const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * MIB;
const CHUNK_RANGE_SIZE: u64 = 4 * MIB;

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BundleRow {
    pub bundle_type: String,
    pub readable_name: String,
    pub bundle_name: String,
    pub hash: String,
    pub file_hash: String,
    pub size: u64,
}

#[derive(Debug, Deserialize)]
struct BundleManifestFile {
    bundles: Vec<BundleRow>,
}

#[derive(Debug, Deserialize)]
struct LocalAddressablesCatalog {
    #[serde(rename = "m_InternalIds")]
    m_internal_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameResourcesStatus {
    pub catalog_version: Option<String>,
    pub voice: Option<String>,
    pub cache_dir: String,
    pub total_bundles: usize,
    pub cached_bundles: usize,
    pub missing_bundles: usize,
    pub missing_bytes: u64,
    pub needs_game_refresh: bool,
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GameResourcesUpdateResult {
    pub catalog_version: String,
    pub voice: String,
    pub cache_dir: String,
    pub total_bundles: usize,
    pub downloaded_bundles: usize,
    pub downloaded_bytes: u64,
}

fn is_hex32(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_hex32_lower(bytes: &[u8]) -> bool {
    bytes.len() == 32
        && bytes
            .iter()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
}

fn is_valid_catalog_version(version: &str) -> bool {
    let re = Regex::new(r"^(HD|SD)/20[0-9]{12}$").unwrap();
    re.is_match(version)
}

pub fn selected_for_voice(readable_name: &str, voice: &str) -> bool {
    if voice == "all" {
        return true;
    }
    let group = readable_name.split("_assets").next().unwrap_or(readable_name);
    if group.ends_with("-localvoice_jp") || group.ends_with("_localvoice_jp") {
        return voice == "jp";
    }
    if group.ends_with("-localvoice") || group.ends_with("_localvoice") {
        return voice == "kr";
    }
    true
}

pub fn validate_bundle_rows(
    rows: Vec<BundleRow>,
    voice: &str,
) -> Result<(HashSet<String>, Vec<BundleRow>), String> {
    if rows.len() > 100_000 {
        return Err(format!("Unexpected bundle manifest size: {}", rows.len()));
    }
    let name_re = Regex::new(r"^[a-z0-9_.\-/]{1,480}$").unwrap();
    let mut names = HashSet::new();
    let mut ids = HashSet::new();
    let mut selected = Vec::new();

    for row in rows {
        if row.bundle_type == "Local" {
            continue;
        }
        let name = &row.readable_name;
        let bad_segment = name.split('/').any(|s| s.is_empty() || s == "." || s == "..");
        let lower_id = row.bundle_name.to_ascii_lowercase();
        if row.bundle_type != "Remote"
            || !(0 < row.size && row.size < 2 * GIB)
            || !is_hex32(&row.file_hash)
            || !is_hex32(&row.bundle_name)
            || !is_hex32(&row.hash)
            || !name_re.is_match(name)
            || bad_segment
            || names.contains(name)
            || ids.contains(&lower_id)
        {
            return Err(format!("Invalid bundle manifest entry: {name}"));
        }
        names.insert(name.clone());
        ids.insert(lower_id);
        if selected_for_voice(name, voice) {
            selected.push(row);
        }
    }

    if selected.is_empty() {
        return Err("Bundle manifest contains no matching remote bundles".to_string());
    }
    Ok((names, selected))
}

#[cfg(windows)]
pub fn read_game_prefs(
    version_override: Option<&str>,
    voice_override: Option<&str>,
) -> Result<(String, String), String> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};
    use winreg::RegKey;

    let mut version = version_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let mut voice = voice_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase());

    if version.is_none() || voice.is_none() {
        let hkcu = RegKey::predef(HKEY_CURRENT_USER);
        let key = hkcu
            .open_subkey_with_flags(r"SOFTWARE\Gamfs\BrownDust II", KEY_READ)
            .map_err(|_| {
                if version.is_none() {
                    "NEEDS_REFRESH".to_string()
                } else {
                    "Unable to detect game voice setting; please choose jp or kr.".to_string()
                }
            })?;

        if version.is_none() {
            let raw = key
                .get_raw_value("bundle_catalog_version_h3949374808")
                .map_err(|_| "NEEDS_REFRESH".to_string())?;
            let bytes: Vec<u8> = raw
                .bytes
                .into_iter()
                .take_while(|&b| b != 0)
                .collect();
            let parsed = String::from_utf8(bytes)
                .map_err(|_| "Invalid catalog version in registry".to_string())?;
            version = Some(parsed);
        }
        if voice.is_none() {
            let sound_code: u32 = key
                .get_value("LanguageSound_h2467403444")
                .map_err(|_| "Unable to detect game voice setting; please choose jp or kr.".to_string())?;
            voice = match sound_code {
                3 => Some("jp".to_string()),
                1 => Some("kr".to_string()),
                _ => None,
            };
        }
    }

    let version = version.ok_or_else(|| "NEEDS_REFRESH".to_string())?;
    let voice = voice.ok_or_else(|| {
        "Unable to detect game voice setting; please choose jp or kr.".to_string()
    })?;

    if !is_valid_catalog_version(&version) {
        return Err(format!("Invalid resource catalog version: {version}"));
    }
    if voice != "jp" && voice != "kr" && voice != "all" {
        return Err(format!("Unsupported voice setting: {voice}"));
    }
    Ok((version, voice))
}

#[cfg(not(windows))]
pub fn read_game_prefs(
    _version_override: Option<&str>,
    _voice_override: Option<&str>,
) -> Result<(String, String), String> {
    Err("Game resource preloading is only supported on Windows.".to_string())
}

async fn read_metadata(client: &Client, path: &str, limit: usize) -> Result<Vec<u8>, String> {
    let mut buffer: Vec<u8> = Vec::new();
    let mut expected: Option<usize> = None;
    let mut etag: Option<String> = None;
    let url = format!("{RESOURCE_HOST}{path}");

    for attempt in 0..6u32 {
        let mut req = client.get(&url);
        let used_range = if !buffer.is_empty() && etag.is_some() && expected.is_some() {
            req = req
                .header(RANGE, format!("bytes={}-", buffer.len()))
                .header(IF_RANGE, etag.as_deref().unwrap());
            true
        } else {
            false
        };

        let result: Result<Vec<u8>, String> = async {
            let resp = req
                .send()
                .await
                .map_err(|e| format!("Metadata request failed: {e}"))?;
            let status = resp.status();
            let content_len = resp
                .headers()
                .get(CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<usize>().ok());
            let resp_etag = resp
                .headers()
                .get(ETAG)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);

            if status == StatusCode::OK {
                buffer.clear();
                expected = content_len;
                etag = resp_etag;
                if let Some(exp) = expected {
                    if exp == 0 || exp > limit {
                        return Err(format!("Invalid metadata size for {path}"));
                    }
                }
            } else if status == StatusCode::PARTIAL_CONTENT && used_range {
                let exp = expected.ok_or_else(|| format!("Unexpected 206 for {path}"))?;
                let expected_range = format!("bytes {}-{}/{}", buffer.len(), exp - 1, exp);
                let actual_range = resp
                    .headers()
                    .get(CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                if actual_range != expected_range || resp_etag != etag {
                    buffer.clear();
                    return Err(format!("Range mismatch for {path}"));
                }
            } else {
                buffer.clear();
                return Err(format!("Unexpected HTTP status {status} for {path}"));
            }

            let mut stream = resp.bytes_stream();
            while let Some(chunk_res) = stream.next().await {
                let chunk = chunk_res.map_err(|e| format!("Failed reading metadata stream: {e}"))?;
                if buffer.len() + chunk.len() > limit {
                    return Err(format!("Metadata exceeded limit for {path}"));
                }
                buffer.extend_from_slice(&chunk);
            }

            if let Some(exp) = expected {
                if buffer.len() != exp {
                    return Err(format!("Truncated metadata for {path}"));
                }
            }
            if path.ends_with(".json") {
                serde_json::from_slice::<serde_json::Value>(&buffer)
                    .map_err(|e| format!("Invalid JSON metadata {path}: {e}"))?;
            } else {
                let trimmed = buffer
                    .iter()
                    .copied()
                    .filter(|b| !b.is_ascii_whitespace())
                    .collect::<Vec<u8>>();
                if !is_hex32_lower(&trimmed) {
                    buffer.clear();
                    return Err(format!("Invalid hash marker for {path}"));
                }
            }
            Ok(buffer.clone())
        }
        .await;

        match result {
            Ok(bytes) => return Ok(bytes),
            Err(err) => {
                if attempt == 5 {
                    return Err(err);
                }
                tokio::time::sleep(Duration::from_secs((attempt + 1).min(4) as u64)).await;
            }
        }
    }

    Err(format!("Failed to fetch metadata {path}"))
}

fn shared_cache_root(game_root: &Path) -> Result<PathBuf, String> {
    let mut comps = game_root.components();
    let prefix = comps
        .next()
        .ok_or_else(|| format!("Invalid game root path: {}", game_root.display()))?;
    let mut disk = PathBuf::new();
    disk.push(prefix.as_os_str());
    disk.push(std::path::MAIN_SEPARATOR_STR);
    disk.push("Gamfs_BrownDust II");
    ensure_real_path(&disk)?;
    Ok(disk)
}

fn bundle_destination(disk: &Path, row: &BundleRow) -> PathBuf {
    disk.join(&row.bundle_name).join(&row.hash)
}

pub fn is_valid_info_bytes(bytes: &[u8]) -> bool {
    if bytes.len() >= 256 {
        return false;
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return false;
    };
    let mut lines = text.split('\n');
    let Some(l1) = lines.next() else { return false };
    let Some(l2) = lines.next() else { return false };
    let Some(l3) = lines.next() else { return false };
    let Some(l4) = lines.next() else { return false };
    let Some(l5) = lines.next() else { return false };
    l1 == "-1"
        && !l2.is_empty()
        && l2.bytes().all(|b| b.is_ascii_digit())
        && l3 == "1"
        && l4 == "__data"
        && l5.is_empty()
        && lines.next().is_none()
}

pub fn is_valid_bundle_data(path: &Path, expected_size: u64, expected_md5_hex: &str) -> Result<bool, String> {
    let meta = fs::metadata(path)
        .map_err(|e| format!("Failed to stat {}: {e}", path.display()))?;
    if meta.len() != expected_size {
        return Ok(false);
    }
    let mut file =
        File::open(path).map_err(|e| format!("Failed to open {}: {e}", path.display()))?;
    let mut header = [0u8; 8];
    if file.read_exact(&mut header).is_err() || &header != b"UnityFS\0" {
        return Ok(false);
    }
    file.seek(SeekFrom::Start(0))
        .map_err(|e| format!("Failed to seek {}: {e}", path.display()))?;

    let mut hasher = Md5::new();
    let mut buf = vec![0u8; MIB as usize];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = format!("{:x}", hasher.finalize());
    Ok(digest == expected_md5_hex.to_ascii_lowercase())
}

fn is_bundle_cached(disk: &Path, row: &BundleRow, deep: bool) -> Result<bool, String> {
    let folder = bundle_destination(disk, row);
    if !folder.exists() {
        return Ok(false);
    }
    ensure_real_path(&folder)?;
    let data = folder.join("__data");
    let info = folder.join("__info");
    ensure_real_path(&data)?;
    ensure_real_path(&info)?;

    if data.is_file() && info.is_file() {
        let info_bytes = fs::read(&info)
            .map_err(|e| format!("Failed to read {}: {e}", info.display()))?;
        let data_size = fs::metadata(&data)
            .map_err(|e| format!("Failed to stat {}: {e}", data.display()))?
            .len();
        if is_valid_info_bytes(&info_bytes)
            && data_size == row.size
            && (!deep || is_valid_bundle_data(&data, row.size, &row.file_hash)?)
        {
            return Ok(true);
        }
    }
    Err(format!(
        "Incomplete or conflicting cache entry (not overwritten): {}",
        folder.display()
    ))
}

async fn plan_resources(
    client: &Client,
    game_root: &Path,
    version: &str,
    voice: &str,
    explicit: bool,
) -> Result<(String, Vec<BundleRow>, Vec<u8>), String> {
    let base = format!("{RESOURCE_BASE}{version}/");
    let marker_raw = read_metadata(client, &format!("{base}catalog_alpha.hash"), 128).await?;
    let marker: Vec<u8> = marker_raw
        .into_iter()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if !is_hex32_lower(&marker) {
        return Err(format!("Invalid remote catalog marker for {version}"));
    }

    let mut local_catalog_path: Option<PathBuf> = None;
    if !explicit {
        let home = dirs::home_dir().ok_or_else(|| "Unable to locate user home directory".to_string())?;
        let addr_dir = home
            .join("AppData")
            .join("LocalLow")
            .join("Gamfs")
            .join("BrownDust II")
            .join("com.unity.addressables");
        let hash_file = addr_dir.join("catalog_alpha.hash");
        let catalog_file = addr_dir.join("catalog_alpha.json");
        let tied_file = fs::read_dir(game_root)
            .map_err(|e| format!("Failed to scan game directory: {e}"))?
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .find(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.to_ascii_lowercase().ends_with(".tied.dat"))
            })
            .ok_or_else(|| "Missing .tied.dat package in game root".to_string())?;

        if !hash_file.is_file() || !catalog_file.is_file() {
            return Err("NEEDS_REFRESH".to_string());
        }
        let local_hash: Vec<u8> = fs::read(&hash_file)
            .map_err(|e| format!("Failed to read local catalog_alpha.hash: {e}"))?
            .into_iter()
            .filter(|b| !b.is_ascii_whitespace())
            .collect();
        let catalog_mtime = fs::metadata(&catalog_file)
            .and_then(|m| m.modified())
            .map_err(|e| format!("Failed to stat catalog_alpha.json: {e}"))?;
        let pkg_mtime = fs::metadata(&tied_file)
            .and_then(|m| m.modified())
            .map_err(|e| format!("Failed to stat .tied.dat: {e}"))?;

        if local_hash != marker || catalog_mtime < pkg_mtime {
            return Err("NEEDS_REFRESH".to_string());
        }
        local_catalog_path = Some(catalog_file);
    }

    let raw = read_metadata(
        client,
        &format!("{base}catalog_alpha_file_hash.json"),
        (24 * MIB) as usize,
    )
    .await?;
    let manifest: BundleManifestFile = serde_json::from_slice(&raw)
        .map_err(|e| format!("Invalid catalog_alpha_file_hash.json: {e}"))?;
    let (names, selected_rows) = validate_bundle_rows(manifest.bundles, voice)?;

    if let Some(catalog_file) = local_catalog_path {
        let catalog_bytes = fs::read(&catalog_file)
            .map_err(|e| format!("Failed to read local catalog_alpha.json: {e}"))?;
        let current: LocalAddressablesCatalog = serde_json::from_slice(&catalog_bytes)
            .map_err(|e| format!("Invalid local catalog_alpha.json: {e}"))?;
        let mut local_bundle_names = HashSet::new();
        for s in current.m_internal_ids {
            if s.starts_with("{BDNetwork.CdnInfo.Info}") && s.ends_with(".bundle") {
                let normalized = s.replace('\\', "/");
                let parts: Vec<&str> = normalized.splitn(5, '/').collect();
                if let Some(last) = parts.last() {
                    if let Some(stripped) = last.strip_suffix(".bundle") {
                        local_bundle_names.insert(stripped.to_string());
                    }
                }
            }
        }
        if !names.is_subset(&local_bundle_names) {
            return Err("NEEDS_REFRESH".to_string());
        }
    }

    Ok((base, selected_rows, marker))
}

pub async fn check_resources_status(
    channel: GameChannel,
    resource_version: Option<&str>,
    voice_override: Option<&str>,
) -> Result<GameResourcesStatus, String> {
    let (root, _) = read_installed(channel)?;
    let disk = shared_cache_root(&root)?;
    let disk_str = disk.to_string_lossy().to_string();

    let (version, voice) = match read_game_prefs(resource_version, voice_override) {
        Ok(v) => v,
        Err(err) if err == "NEEDS_REFRESH" => {
            return Ok(GameResourcesStatus {
                catalog_version: None,
                voice: voice_override.map(str::to_string),
                cache_dir: disk_str,
                total_bundles: 0,
                cached_bundles: 0,
                missing_bundles: 0,
                missing_bytes: 0,
                needs_game_refresh: true,
                message: None,
            });
        }
        Err(err) => return Err(err),
    };

    let client = build_strict_http_client(Duration::from_secs(35))?;
    let explicit = resource_version.is_some_and(|s| !s.trim().is_empty());
    let (_, rows, _) = match plan_resources(&client, &root, &version, &voice, explicit).await {
        Ok(p) => p,
        Err(err) if err == "NEEDS_REFRESH" => {
            return Ok(GameResourcesStatus {
                catalog_version: Some(version),
                voice: Some(voice),
                cache_dir: disk_str,
                total_bundles: 0,
                cached_bundles: 0,
                missing_bundles: 0,
                missing_bytes: 0,
                needs_game_refresh: true,
                message: None,
            });
        }
        Err(err) => return Err(err),
    };

    let mut missing_bundles = 0usize;
    let mut missing_bytes = 0u64;
    for row in &rows {
        if !is_bundle_cached(&disk, row, false)? {
            missing_bundles += 1;
            missing_bytes += row.size;
        }
    }

    Ok(GameResourcesStatus {
        catalog_version: Some(version),
        voice: Some(voice),
        cache_dir: disk_str,
        total_bundles: rows.len(),
        cached_bundles: rows.len() - missing_bundles,
        missing_bundles,
        missing_bytes,
        needs_game_refresh: false,
        message: None,
    })
}

async fn download_single_bundle(
    client: &Client,
    base: &str,
    disk: &Path,
    stage: &Path,
    row: &BundleRow,
    cancel: &Arc<AtomicBool>,
    in_flight_bytes: &Arc<AtomicU64>,
) -> Result<u64, String> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(0);
    }
    if is_bundle_cached(disk, row, true)? {
        return Ok(0);
    }

    let temp_dir = stage.join(format!("{}-{}", row.bundle_name, row.hash));
    ensure_real_path(&temp_dir)?;
    fs::create_dir_all(&temp_dir)
        .map_err(|e| format!("Failed to create stage dir {}: {e}", temp_dir.display()))?;

    let part = temp_dir.join("__data");
    let info = temp_dir.join("__info");
    ensure_real_path(&part)?;
    ensure_real_path(&info)?;

    for entry in fs::read_dir(&temp_dir)
        .map_err(|e| format!("Failed to inspect stage dir {}: {e}", temp_dir.display()))?
    {
        let entry = entry.map_err(|e| format!("Failed to read stage entry: {e}"))?;
        let fname = entry.file_name();
        let fname_str = fname.to_string_lossy();
        if (fname_str != "__data" && fname_str != "__info") || !entry.path().is_file() {
            return Err(format!("Unexpected file in stage dir: {}", temp_dir.display()));
        }
    }

    let url = format!("{RESOURCE_HOST}{base}{}.bundle", row.readable_name);
    let size = row.size;
    let mut failures = 0u32;
    let mut requests = 0u64;
    let mut corrupt = 0u32;
    let mut tracked_part_bytes = part.metadata().map(|m| m.len()).unwrap_or(0);
    if tracked_part_bytes > 0 {
        in_flight_bytes.fetch_add(tracked_part_bytes, Ordering::Relaxed);
    }

    let res = loop {
        if cancel.load(Ordering::Relaxed) {
            break Ok(0);
        }
        let pos = part.metadata().map(|m| m.len()).unwrap_or(0);
        if pos > size {
            break Err(format!("Corrupt partial file (too large): {}", part.display()));
        }

        let step_result: Result<bool, String> = async {
            if pos < size {
                let end = (pos + CHUNK_RANGE_SIZE).min(size) - 1;
                let mut req = client.get(&url);
                if pos > 0 || end < size - 1 {
                    let tail = if end != size - 1 {
                        end.to_string()
                    } else {
                        String::new()
                    };
                    req = req.header(RANGE, format!("bytes={pos}-{tail}"));
                }
                requests += 1;

                let resp = req
                    .send()
                    .await
                    .map_err(|e| format!("{}: {e}", row.readable_name))?;
                let status = resp.status();
                let (start, actual_end) = if status == StatusCode::OK {
                    (0u64, size - 1)
                } else if status == StatusCode::PARTIAL_CONTENT {
                    let expected_range = format!("bytes {pos}-{end}/{size}");
                    let actual_range = resp
                        .headers()
                        .get(CONTENT_RANGE)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    if actual_range != expected_range {
                        return Err(format!(
                            "HTTP 206 Content-Range mismatch for {}: {actual_range}",
                            row.readable_name
                        ));
                    }
                    (pos, end)
                } else {
                    return Err(format!("HTTP {status}: {}", row.readable_name));
                };

                let amount = actual_end + 1 - start;
                if let Some(cl) = resp
                    .headers()
                    .get(CONTENT_LENGTH)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok())
                {
                    if cl != amount {
                        return Err(format!("Content-Length mismatch for {}", row.readable_name));
                    }
                }

                let mut file = if start > 0 {
                    OpenOptions::new()
                        .append(true)
                        .open(&part)
                        .map_err(|e| format!("Failed to open {}: {e}", part.display()))?
                } else {
                    if tracked_part_bytes > 0 {
                        in_flight_bytes.fetch_sub(tracked_part_bytes, Ordering::Relaxed);
                        tracked_part_bytes = 0;
                    }
                    File::create(&part)
                        .map_err(|e| format!("Failed to create {}: {e}", part.display()))?
                };

                let mut written = start;
                let mut stream = resp.bytes_stream();
                while let Some(chunk_res) = stream.next().await {
                    if cancel.load(Ordering::Relaxed) {
                        return Ok(false);
                    }
                    let chunk = chunk_res.map_err(|e| format!("{}: {e}", row.readable_name))?;
                    if written + chunk.len() as u64 > actual_end + 1 {
                        return Err(format!("Chunk overflow for {}", row.readable_name));
                    }
                    file.write_all(&chunk)
                        .map_err(|e| format!("Failed to write {}: {e}", part.display()))?;
                    written += chunk.len() as u64;
                    tracked_part_bytes += chunk.len() as u64;
                    in_flight_bytes.fetch_add(chunk.len() as u64, Ordering::Relaxed);
                }
                if written != actual_end + 1 {
                    return Err(format!("Truncated chunk for {}", row.readable_name));
                }
                if actual_end + 1 < size {
                    return Ok(false); // continue next range
                }
            }

            let part_clone = part.clone();
            let expected_hash = row.file_hash.clone();
            let valid = tokio::task::spawn_blocking(move || {
                is_valid_bundle_data(&part_clone, size, &expected_hash)
            })
            .await
            .map_err(|e| format!("Verification task error: {e}"))??;

            if !valid {
                let _ = fs::remove_file(&part);
                if tracked_part_bytes > 0 {
                    in_flight_bytes.fetch_sub(tracked_part_bytes, Ordering::Relaxed);
                    tracked_part_bytes = 0;
                }
                corrupt += 1;
                if corrupt > 2 {
                    return Err(format!(
                        "Bundle size, format or MD5 mismatch: {}",
                        row.readable_name
                    ));
                }
                return Err(format!("Transient hash mismatch: {}", row.readable_name));
            }
            Ok(true)
        }
        .await;

        match step_result {
            Ok(true) => break Ok(size),
            Ok(false) => {
                if cancel.load(Ordering::Relaxed) {
                    break Ok(0);
                }
                failures = 0;
                continue;
            }
            Err(err) => {
                let new_pos = part.metadata().map(|m| m.len()).unwrap_or(0);
                let made_progress = new_pos > pos;
                failures = if made_progress { 0 } else { failures + 1 };
                if failures >= 7 || requests > 60 + size / (128 * 1024) || corrupt > 2 {
                    break Err(err);
                }
                if !made_progress {
                    let wait_secs = (1u64 << (failures - 1)).min(10);
                    tokio::time::sleep(Duration::from_secs(wait_secs)).await;
                }
            }
        }
    };

    if tracked_part_bytes > 0 {
        in_flight_bytes.fetch_sub(tracked_part_bytes, Ordering::Relaxed);
    }

    let downloaded = res?;
    if cancel.load(Ordering::Relaxed) || downloaded == 0 {
        return Ok(0);
    }

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    fs::write(&info, format!("-1\n{ts}\n1\n__data\n"))
        .map_err(|e| format!("Failed to write {}: {e}", info.display()))?;

    let dst = bundle_destination(disk, row);
    if let Some(parent) = dst.parent() {
        ensure_real_path(parent)?;
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create cache dir {}: {e}", parent.display()))?;
    }
    if is_bundle_cached(disk, row, true)? {
        let _ = fs::remove_dir_all(&temp_dir);
        return Ok(0);
    }
    fs::rename(&temp_dir, &dst).map_err(|e| {
        format!(
            "Failed to move verified bundle to {}: {e}",
            dst.display()
        )
    })?;
    Ok(size)
}

pub async fn run_resources_update<F>(
    channel: GameChannel,
    resource_version: Option<&str>,
    voice_override: Option<&str>,
    jobs: usize,
    cancel: Arc<AtomicBool>,
    emit: F,
) -> Result<GameResourcesUpdateResult, String>
where
    F: Fn(GameUpdateEvent) + Send + Sync + 'static,
{
    let jobs = jobs.clamp(1, 24);
    emit(GameUpdateEvent::Stage {
        stage: "checking".to_string(),
        message: "Checking game resource catalog and local cache...".to_string(),
    });

    let (root, build) = read_installed(channel)?;
    let (version, voice) = read_game_prefs(resource_version, voice_override).map_err(|e| {
        if e == "NEEDS_REFRESH" {
            "No matching game catalog yet. Launch the game to its download confirmation screen, close it, then retry.".to_string()
        } else {
            e
        }
    })?;
    let disk = shared_cache_root(&root)?;
    check_game_idle()?;

    let client = build_strict_http_client(Duration::from_secs(35))?;
    let explicit = resource_version.is_some_and(|s| !s.trim().is_empty());
    let (base, rows, marker) = plan_resources(&client, &root, &version, &voice, explicit)
        .await
        .map_err(|e| {
            if e == "NEEDS_REFRESH" {
                "No matching game catalog yet. Launch the game to its download confirmation screen, close it, then retry.".to_string()
            } else {
                e
            }
        })?;

    if !(disk.is_dir() && disk.join("__info").is_file()) {
        return Err(
            "Shared resource cache is not initialized yet. Launch the game to its download confirmation screen, close it, then retry.".to_string(),
        );
    }

    let stage = root
        .parent()
        .ok_or_else(|| "Invalid game root parent directory".to_string())?
        .join(".bd2-resource-stage");
    ensure_real_path(&stage)?;
    fs::create_dir_all(&stage)
        .map_err(|e| format!("Failed to create resource staging dir: {e}"))?;

    let mut missing: Vec<BundleRow> = Vec::new();
    for row in &rows {
        if !is_bundle_cached(&disk, row, false)? {
            missing.push(row.clone());
        }
    }
    missing.sort_by(|a, b| b.size.cmp(&a.size));

    let total_missing_bytes: u64 = missing.iter().map(|r| r.size).sum();
    let free = free_disk_space(&stage)?;
    if free <= total_missing_bytes + 512 * MIB {
        return Err(format!(
            "Insufficient free disk space in {}",
            stage.display()
        ));
    }

    emit(GameUpdateEvent::Stage {
        stage: "verifyingResources".to_string(),
        message: "Verifying existing cached bundles...".to_string(),
    });

    // Deep-verify existing cache entries before downloading
    let disk_verify = disk.clone();
    let rows_verify = rows.clone();
    let cancel_verify = Arc::clone(&cancel);
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        for r in &rows_verify {
            if cancel_verify.load(Ordering::Relaxed) {
                return Err("Cancelled".to_string());
            }
            let _ = is_bundle_cached(&disk_verify, r, true)?;
        }
        Ok(())
    })
    .await
    .map_err(|e| format!("Cache verification task error: {e}"))??;

    check_game_idle()?;

    let total_missing_count = missing.len();
    let completed_count = Arc::new(AtomicUsize::new(0));
    let failed_count = Arc::new(AtomicUsize::new(0));
    let added_bytes = Arc::new(AtomicU64::new(0));
    let in_flight_bytes = Arc::new(AtomicU64::new(0));
    let first_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let emit_arc = Arc::new(emit);

    if total_missing_count > 0 {
        emit_arc(GameUpdateEvent::Stage {
            stage: "downloadingResources".to_string(),
            message: format!("Downloading {total_missing_count} missing resource bundles..."),
        });

        let reporter_cancel = Arc::new(AtomicBool::new(false));
        let reporter_flag = Arc::clone(&reporter_cancel);
        let r_completed = Arc::clone(&completed_count);
        let r_failed = Arc::clone(&failed_count);
        let r_added = Arc::clone(&added_bytes);
        let r_inflight = Arc::clone(&in_flight_bytes);
        let r_emit = Arc::clone(&emit_arc);
        let r_user_cancel = Arc::clone(&cancel);

        let reporter = tokio::spawn(async move {
            let mut last_at = Instant::now();
            let mut last_bytes = 0u64;
            let mut ticks = 0u32;
            while !reporter_flag.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(500)).await;
                if reporter_flag.load(Ordering::Relaxed) {
                    break;
                }
                let done = r_completed.load(Ordering::Relaxed);
                let failed = r_failed.load(Ordering::Relaxed);
                let current_bytes = r_added.load(Ordering::Relaxed)
                    + r_inflight.load(Ordering::Relaxed);
                let now = Instant::now();
                let dt = now.duration_since(last_at).as_secs_f64().max(0.1);
                let speed = current_bytes.saturating_sub(last_bytes) as f64 / dt;
                last_at = now;
                last_bytes = current_bytes;

                r_emit(GameUpdateEvent::ResourcesProgress {
                    completed_bundles: done,
                    total_bundles: total_missing_count,
                    failed_bundles: failed,
                    downloaded_bytes: current_bytes.min(total_missing_bytes),
                    total_bytes: total_missing_bytes,
                    speed_bytes_per_sec: speed,
                });

                ticks += 1;
                if ticks % 20 == 0 && check_game_idle().is_err() {
                    r_user_cancel.store(true, Ordering::Relaxed);
                }
            }
        });

        let sem = Arc::new(Semaphore::new(jobs));
        let mut handles = Vec::with_capacity(total_missing_count);
        for row in missing {
            if cancel.load(Ordering::Relaxed) || failed_count.load(Ordering::Relaxed) >= 20 {
                break;
            }
            let permit = sem
                .clone()
                .acquire_owned()
                .await
                .map_err(|e| format!("Semaphore error: {e}"))?;
            let c = client.clone();
            let b = base.clone();
            let d = disk.clone();
            let s = stage.clone();
            let cancel_c = Arc::clone(&cancel);
            let done_c = Arc::clone(&completed_count);
            let fail_c = Arc::clone(&failed_count);
            let add_c = Arc::clone(&added_bytes);
            let inf_c = Arc::clone(&in_flight_bytes);
            let err_c = Arc::clone(&first_error);

            handles.push(tokio::spawn(async move {
                let _permit = permit;
                if cancel_c.load(Ordering::Relaxed) || fail_c.load(Ordering::Relaxed) >= 20 {
                    return;
                }
                match download_single_bundle(&c, &b, &d, &s, &row, &cancel_c, &inf_c).await {
                    Ok(bytes) => {
                        add_c.fetch_add(bytes, Ordering::Relaxed);
                        done_c.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(err) => {
                        let prev = fail_c.fetch_add(1, Ordering::Relaxed);
                        if prev == 0 {
                            let mut guard = err_c.lock().await;
                            if guard.is_none() {
                                *guard = Some(err);
                            }
                        }
                        if prev + 1 >= 20 {
                            cancel_c.store(true, Ordering::Relaxed);
                        }
                    }
                }
            }));
        }

        for h in handles {
            let _ = h.await;
        }
        reporter_cancel.store(true, Ordering::Relaxed);
        let _ = reporter.await;

        let final_failed = failed_count.load(Ordering::Relaxed);
        let final_done = completed_count.load(Ordering::Relaxed);
        let final_added = added_bytes.load(Ordering::Relaxed);
        emit_arc(GameUpdateEvent::ResourcesProgress {
            completed_bundles: final_done,
            total_bundles: total_missing_count,
            failed_bundles: final_failed,
            downloaded_bytes: final_added.min(total_missing_bytes),
            total_bytes: total_missing_bytes,
            speed_bytes_per_sec: 0.0,
        });

        if final_failed > 0 {
            let first = first_error
                .lock()
                .await
                .clone()
                .unwrap_or_else(|| "Unknown download error".to_string());
            return Err(format!(
                "{final_failed} bundles failed (rerun to resume). First error: {first}"
            ));
        }
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".to_string());
        }
    }

    // Re-check remote marker and installation consistency
    check_game_idle()?;
    if read_installed(channel)? != (root, build) {
        return Err("Game installation changed during resource download.".to_string());
    }
    let marker_after_raw =
        read_metadata(&client, &format!("{base}catalog_alpha.hash"), 128).await?;
    let marker_after: Vec<u8> = marker_after_raw
        .into_iter()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if marker_after != marker {
        return Err("Remote resource catalog changed during download; please check again.".to_string());
    }

    emit_arc(GameUpdateEvent::Stage {
        stage: "verifyingResources".to_string(),
        message: "Final MD5 verification of all selected bundles...".to_string(),
    });

    let disk_final = disk.clone();
    let rows_final = rows.clone();
    let total_bundles = rows.len();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        for r in &rows_final {
            if !is_bundle_cached(&disk_final, r, true)? {
                return Err(format!(
                    "Verification failed: bundle missing after download ({})",
                    r.readable_name
                ));
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| format!("Final verification task error: {e}"))??;

    Ok(GameResourcesUpdateResult {
        catalog_version: version,
        voice,
        cache_dir: disk.to_string_lossy().to_string(),
        total_bundles,
        downloaded_bundles: completed_count.load(Ordering::Relaxed),
        downloaded_bytes: added_bytes.load(Ordering::Relaxed),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_voice_bundles_correctly() {
        assert!(selected_for_voice("story1-localvoice_jp_assets_all.bundle", "jp"));
        assert!(!selected_for_voice("story1-localvoice_jp_assets_all.bundle", "kr"));
        assert!(selected_for_voice("story1-localvoice_jp_assets_all.bundle", "all"));
        assert!(selected_for_voice("story1-localvoice_assets_all.bundle", "kr"));
        assert!(!selected_for_voice("story1-localvoice_assets_all.bundle", "jp"));
        assert!(selected_for_voice("story1-localvoice_assets_all.bundle", "all"));
        assert!(selected_for_voice("shared_sfx_assets_all.bundle", "jp"));
        assert!(selected_for_voice("shared_sfx_assets_all.bundle", "kr"));
        assert!(selected_for_voice("shared_sfx_assets_all.bundle", "all"));
    }

    #[test]
    fn validates_info_file_format() {
        assert!(is_valid_info_bytes(b"-1\n1765948000\n1\n__data\n"));
        assert!(!is_valid_info_bytes(b"0\n1765948000\n1\n__data\n"));
        assert!(!is_valid_info_bytes(b"-1\nabc\n1\n__data\n"));
    }

    #[test]
    fn validates_unityfs_header_and_md5() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("__data");
        let payload = b"UnityFS\0sample-bundle-payload";
        fs::write(&path, payload).unwrap();
        let md5_hex = format!("{:x}", Md5::digest(payload));
        assert!(is_valid_bundle_data(&path, payload.len() as u64, &md5_hex).unwrap());
        assert!(!is_valid_bundle_data(&path, payload.len() as u64, "00000000000000000000000000000000").unwrap());

        let bad_path = dir.path().join("bad");
        fs::write(&bad_path, b"NotUnity").unwrap();
        let bad_md5 = format!("{:x}", Md5::digest(b"NotUnity"));
        assert!(!is_valid_bundle_data(&bad_path, 8, &bad_md5).unwrap());
    }
}
