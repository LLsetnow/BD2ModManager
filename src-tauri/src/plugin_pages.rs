use crate::game::plugin_releases::{read_limited, verify_signature, Plugin};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs, io::Write, path::Path, time::Duration};
use tauri::{http, AppHandle, Manager};

const LIMIT: usize = 1024 * 1024;
const BASE: &str = "https://raw.githubusercontent.com/LLsetnow/BrownDustPlugin/main/manager-pages";
const KEY: &[u8] = include_bytes!("../data/plugin-signing.pub");
static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
type Messages = BTreeMap<String, BTreeMap<String, String>>;

#[derive(Deserialize)]
struct Page {
    schema: u32,
    id: String,
    version: Version,
    namespace: String,
    #[serde(default)]
    module: String,
    #[serde(default)]
    css: String,
    #[serde(default)]
    messages: Messages,
    settings: Option<crate::skins::SkinSettings>,
}

fn decode(raw: &[u8], id: &str, key: &[u8]) -> Result<Page, String> {
    if raw.len() > LIMIT + 8196 { return Err("Oversized page".into()); }
    let (sig, bytes) = raw.split_at_checked(4).ok_or("Missing page size")?;
    let size = u32::from_le_bytes(sig.try_into().unwrap()) as usize;
    if !(1..=8192).contains(&size) { return Err("Invalid signature length".into()); }
    let (signature, content) = bytes.split_at_checked(size).ok_or("Truncated page")?;
    verify_signature(content, signature, key)?;
    let page: Page = serde_json::from_slice(content).map_err(|e| e.to_string())?;
    if page.schema != 1 || page.id != id || !page.version.pre.is_empty() {
        return Err("Unexpected package identity".into());
    }
    if id == "skin-mappings" {
        if page.namespace != "mappings" || !page.module.is_empty() || !page.css.is_empty() {
            return Err("Unexpected mapping format".into());
        }
        let settings = page.settings.as_ref().ok_or("Missing mappings")?;
        crate::skins::parse_plugin_mappings(&serde_json::to_vec(settings).map_err(|e| e.to_string())?)?;
        return Ok(page);
    }
    if !page.module.starts_with("export default function createPage(sdk)")
        || page.css.is_empty() || page.namespace.is_empty() || page.settings.is_some() {
        return Err("Incompatible plugin page".into());
    }
    let base = page.messages.get("en_US").ok_or("Missing base locale")?;
    for locale in ["zh_CN","zh_TW","en_US","ja_JP","ko_KR","pt_BR"] {
        let dict = page.messages.get(locale).ok_or("Missing locale")?;
        if base.is_empty() || !dict.keys().eq(base.keys()) || dict.values().any(|v| v.trim().is_empty()) {
            return Err("Incomplete page translations".into());
        }
    }
    Ok(page)
}

fn cached(path: &Path, id: &str, key: &[u8]) -> Option<(Page, String)> {
    if fs::metadata(path).ok()?.len() > (LIMIT + 8196) as u64 { return None; }
    let raw = fs::read(path).ok()?;
    Some((decode(&raw, id, key).ok()?, format!("{:x}", Sha256::digest(&raw))))
}

fn install(path: &Path, id: &str, key: &[u8], bytes: &[u8], sig: &[u8]) -> Result<bool, String> {
    if bytes.len() > LIMIT || sig.len() > 8192 { return Err("Page exceeds limit".into()); }
    let raw = [&(sig.len() as u32).to_le_bytes()[..], sig, bytes].concat();
    let page = decode(&raw, id, key)?;
    if cached(path, id, key).is_some_and(|(old, _)| old.version >= page.version) {
        return Ok(false);
    }
    let dir = path.parent().ok_or("Missing page directory")?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut file = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    file.write_all(&raw).map_err(|e| e.to_string())?;
    file.persist(path).map_err(|e| e.to_string())?;
    Ok(true)
}

fn path(app: &AppHandle, plugin: Plugin) -> Result<std::path::PathBuf, String> {
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?
        .join("manager-pages").join(format!("{}.pkg", plugin.id())))
}

fn mapping_path(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    Ok(path(app, Plugin::Skins)?.with_file_name("skin-mappings.pkg"))
}

pub(crate) fn mappings(app: &AppHandle) -> Option<crate::skins::SkinSettings> {
    cached(&mapping_path(app).ok()?, "skin-mappings", KEY)?.0.settings
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Status {
    Missing, Network, Unsigned, Invalid, Unavailable, Updated, Current,
}

fn classify(status: reqwest::StatusCode, signature: bool) -> Result<(), Status> {
    if status == reqwest::StatusCode::NOT_FOUND {
        return Err(if signature { Status::Unsigned } else { Status::Missing });
    }
    if !status.is_success() { return Err(Status::Network); }
    Ok(())
}

async fn request(client: &reqwest::Client, url: &str, signature: bool) -> Result<Vec<u8>, Status> {
    let mut retried = false;
    let response = loop {
        match client.get(url).send().await {
            Ok(response) => {
                let status = response.status();
                if !status.is_success() {
                    log::debug!("Plugin resource {url}: HTTP {status}");
                }
                if !retried && status.is_server_error() {
                    retried = true;
                } else {
                    classify(status, signature)?;
                    break response;
                }
            }
            Err(error) => {
                log::warn!("Plugin resource {url}: {error:?}");
                if retried || !(error.is_connect() || error.is_timeout()) {
                    return Err(Status::Network);
                }
                retried = true;
            }
        }
        tokio::time::sleep(Duration::from_millis(350)).await;
    };
    read_limited(response, if signature { 8192 } else { LIMIT }).await.map_err(|_| Status::Unavailable)
}

async fn fetch(app: &AppHandle, id: &str, target: Result<std::path::PathBuf, String>) -> Result<Status, Status> {
    let target = target.map_err(|_| Status::Unavailable)?;
    let client = reqwest::Client::builder().timeout(Duration::from_secs(8))
        .user_agent("BD2ModManager").build().map_err(|_| Status::Network)?;
    let url = format!("{BASE}/{id}.json");
    let bytes = request(&client, &url, false).await?;
    let sig = request(&client, &format!("{url}.sig"), true).await?;
    verify_signature(&bytes, &sig, KEY).map_err(|_| Status::Invalid)?;
    if id == "skin-mappings" {
        let page: Page = serde_json::from_slice(&bytes).map_err(|_| Status::Unavailable)?;
        let settings = page.settings.as_ref().ok_or(Status::Unavailable)?;
        crate::skins::validate_download(app, settings).map_err(|_| Status::Unavailable)?;
    }
    let _guard = LOCK.lock().await;
    let changed = install(&target, id, KEY, &bytes, &sig).map_err(|_| Status::Unavailable)?;
    Ok(if changed { Status::Updated } else { Status::Current })
}

pub(crate) async fn refresh(app: &AppHandle, plugin: Plugin) -> BTreeMap<&'static str, Status> {
    let page = fetch(app, plugin.id(), path(app, plugin));
    let mut result = BTreeMap::new();
    let ui = if matches!(plugin, Plugin::Skins) {
        let (ui, data) = tokio::join!(page, fetch(app, "skin-mappings", mapping_path(app)));
        result.insert("mappings", data.unwrap_or_else(|e| e));
        ui
    } else { page.await };
    result.insert("page", ui.unwrap_or_else(|e| e));
    result
}

#[tauri::command]
pub(crate) async fn refresh_plugin_page(app: AppHandle, plugin: Plugin) -> BTreeMap<&'static str, Status> {
    refresh(&app, plugin).await
}

#[tauri::command]
pub(crate) fn plugin_page(app: AppHandle, plugin: Plugin) -> Option<serde_json::Value> {
    let (page, digest) = cached(&path(&app, plugin).ok()?, plugin.id(), KEY)?;
    Some(serde_json::json!({"version": page.version, "digest": digest,
        "namespace": page.namespace, "messages": page.messages}))
}

// The protocol accepts only an indexed plugin and the digest of its verified cache entry.
pub(crate) fn asset(app: &AppHandle, uri: &str) -> http::Response<Vec<u8>> {
    let load = || {
        let mut parts = uri.trim_start_matches('/').split('/');
        let plugin: Plugin = serde_json::from_value(parts.next()?.into()).ok()?;
        let (page, hash) = cached(&path(app, plugin).ok()?, plugin.id(), KEY)?;
        if parts.next()? != hash { return None; }
        let data = match parts.next()? {
            "page.js" => ("text/javascript", page.module),
            "page.css" => ("text/css", page.css),
            _ => return None,
        };
        if parts.next().is_some() { return None; }
        Some(data)
    };
    let Some((mime, data)) = load() else {
        return http::Response::builder().status(404).body(vec![]).unwrap();
    };
    http::Response::builder().header("Content-Type", mime)
        .header("X-Content-Type-Options", "nosniff")
        .header("Access-Control-Allow-Origin", if cfg!(debug_assertions) { "http://localhost:1421" } else { "http://tauri.localhost" })
        .header("Cache-Control", "no-store").body(data.into_bytes()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distinguish_missing_page_from_missing_signature_and_network_errors() {
        use reqwest::StatusCode as Code;
        assert_eq!(classify(Code::NOT_FOUND, false), Err(Status::Missing));
        assert_eq!(classify(Code::NOT_FOUND, true), Err(Status::Unsigned));
        assert_eq!(classify(Code::FORBIDDEN, false), Err(Status::Network));
        assert_eq!(classify(Code::BAD_GATEWAY, false), Err(Status::Network));
        assert_eq!(classify(Code::OK, false), Ok(()));
    }

    #[test]
    fn reject_unsigned_page() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("skins.pkg");
        assert!(install(&path, "skins", KEY, b"{}", b"invalid").is_err());
        assert!(!path.exists());
    }

    #[test]
    #[ignore = "requires isolated test signer; run node scripts/test-pages.mjs"]
    fn signed_update() {
        let root = std::path::PathBuf::from(std::env::var_os("BD2_TEST_PAGES").unwrap());
        let key = fs::read(root.join("test.key.pub")).unwrap();
        for id in ["dating", "skins", "skin-mappings"] {
            let path = root.join(format!("{id}.pkg"));
            let read = |suffix: &str| fs::read(root.join(format!("{id}{suffix}"))).unwrap();
            let bytes = read(".json");
            let sig = read(".json.sig");
            assert!(install(&path, id, KEY, &bytes, &sig).is_err());
            assert!(install(&path, "other", &key, &bytes, &sig).is_err());
            assert!(install(&path, id, &key, &bytes, &sig).unwrap());
            let old = cached(&path, id, &key).unwrap().0.version;
            assert!(install(&path, id, &key, &read(".new"), &read(".new.sig")).unwrap());
            assert!(!install(&path, id, &key, &bytes, &sig).unwrap());
            assert!(install(&path, id, &key, &bytes, &read(".new.sig")).is_err());
            assert!(cached(&path, id, &key).unwrap().0.version > old);
            fs::write(&path, b"broken").unwrap();
            assert!(cached(&path, id, &key).is_none());
        }
    }
}
