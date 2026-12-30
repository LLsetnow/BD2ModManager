use std::{
    fs,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use base64::{engine::general_purpose::STANDARD, Engine};
use minisign_verify::{PublicKey, Signature};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Manager};

const RELEASE_LIST_URL: &str = "https://api.github.com/repos/LLsetnow/BrownDustPlugin/releases?per_page=100";
const RELEASES_URL: &str = "https://github.com/LLsetnow/BrownDustPlugin/releases/download";
const MAX_PACKAGE: usize = 8 * 1024 * 1024;
const MAX_METADATA: usize = 64 * 1024;
const CHECK_INTERVAL: Duration = Duration::from_secs(300);
static LAST_CHECK: tokio::sync::Mutex<Option<Instant>> = tokio::sync::Mutex::const_new(None);

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Plugin {
    Dating,
    Skins,
}

impl Plugin {
    pub(crate) fn id(self) -> &'static str {
        match self { Self::Dating => "dating", Self::Skins => "skins" }
    }

    fn dll_name(self) -> &'static str {
        match self {
            Self::Dating => "BD2PreviewInteractions.dll",
            Self::Skins => "BD2CostumeSkins.dll",
        }
    }

    pub(crate) fn installed(self, game: &Path) -> bool {
        game.join("BepInEx/plugins").join(self.dll_name().trim_end_matches(".dll"))
            .join(self.dll_name()).is_file()
    }

    pub(crate) fn legacy_version(self, dll: &[u8]) -> Option<&'static str> {
        // Old bundled DLLs used the default assembly version. Match their exact bytes.
        let (version, hash) = match self {
            Self::Dating => ("0.5.3", "9886379439e8ac6bec300be20749ea80980ee0136bbdb2651a9d1de1d863f0d3"),
            Self::Skins => ("0.1.2", "ebaad2c9edf269e49b64d06498e85e2b8a36397e43690549ce296d04f4af17be"),
        };
        (format!("{:x}", Sha256::digest(dll)) == hash).then_some(version)
    }

    fn archive_url(self, version: &Version) -> String {
        let name = self.dll_name().trim_end_matches(".dll");
        format!("{RELEASES_URL}/{}-v{version}/{name}-{version}.zip", self.id())
    }
}

pub(crate) struct Package {
    pub version: Version,
    pub dll: Vec<u8>,
    pub mappings: Option<Vec<u8>>,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<ReleaseAsset>,
}

#[derive(Deserialize)]
struct ReleaseAsset {
    name: String,
}

impl Release {
    fn plugin_version(&self, plugin: Plugin) -> Option<Version> {
        if self.draft || self.prerelease {
            return None;
        }
        let prefix = format!("{}-v", plugin.id());
        let version = Version::parse(self.tag_name.strip_prefix(&prefix)?).ok()?;
        let dll = plugin.dll_name().trim_end_matches(".dll");
        let archive = format!("{dll}-{version}.zip");
        let signature = format!("{archive}.sig");
        (version.pre.is_empty()
            && self.assets.iter().any(|asset| asset.name == archive)
            && self.assets.iter().any(|asset| asset.name == signature))
            .then_some(version)
    }
}

#[derive(Deserialize)]
struct PackageMetadata {
    schema: u32,
    plugin: String,
    version: Version,
}

fn cache_path(app: &AppHandle, plugin: Plugin) -> Result<PathBuf, String> {
    let directory = app.path().app_data_dir().map_err(|error| error.to_string())?;
    Ok(directory.join("game-plugins").join(format!("{}.pkg", plugin.id())))
}

pub(crate) fn verify_signature(bytes: &[u8], signature: &[u8], public_key: &[u8]) -> Result<(), String> {
    let decode = |text: &[u8]| -> Result<String, String> {
        let text = std::str::from_utf8(text).map_err(|error| error.to_string())?;
        let decoded = STANDARD.decode(text.trim()).map_err(|error| error.to_string())?;
        String::from_utf8(decoded).map_err(|error| error.to_string())
    };
    let key = decode(public_key)?;
    let key = PublicKey::decode(&key).map_err(|error| error.to_string())?;
    let signature = Signature::decode(&decode(signature)?).map_err(|error| error.to_string())?;
    key.verify(bytes, &signature, false).map_err(|error| error.to_string())
}

fn load_package(plugin: Plugin, bytes: &[u8], signature: &[u8]) -> Result<Package, String> {
    verify_signature(bytes, signature, include_bytes!("../../data/plugin-signing.pub"))?;
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|error| error.to_string())?;
    let mut read_file = |name: &str, limit: usize| -> Result<Vec<u8>, String> {
        let file = archive.by_name(name).map_err(|error| error.to_string())?;
        if file.size() > limit as u64 { return Err(format!("{name} is too large")); }
        let mut buffer = Vec::new();
        file.take((limit + 1) as u64).read_to_end(&mut buffer).map_err(|error| error.to_string())?;
        if buffer.len() > limit { return Err(format!("{name} is too large")); }
        Ok(buffer)
    };
    let metadata: PackageMetadata = serde_json::from_slice(&read_file("plugin.json", MAX_METADATA)?)
        .map_err(|error| error.to_string())?;
    if metadata.schema != 1 || metadata.plugin != plugin.id() {
        return Err("Unexpected plugin package metadata".into());
    }
    let dll = read_file(plugin.dll_name(), MAX_PACKAGE)?;
    if !dll.starts_with(b"MZ") { return Err("Invalid Windows plugin DLL".into()); }
    let mappings = if matches!(plugin, Plugin::Skins) {
        let bytes = read_file("costume-skins-default.json", MAX_METADATA)?;
        crate::skins::parse_plugin_mappings(&bytes)?;
        Some(bytes)
    } else {
        None
    };
    Ok(Package { version: metadata.version, dll, mappings })
}

fn load_cached(path: &Path, plugin: Plugin) -> Result<Package, String> {
    // Store signature length, signature and ZIP in one atomically replaced file.
    let mut file = fs::File::open(path).map_err(|error| error.to_string())?;
    let mut length = [0; 4];
    file.read_exact(&mut length).map_err(|error| error.to_string())?;
    let length = u32::from_le_bytes(length) as usize;
    if length == 0 || length > MAX_METADATA { return Err("Invalid signature size".into()); }
    let mut signature = vec![0; length];
    file.read_exact(&mut signature).map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    file.take((MAX_PACKAGE + 1) as u64).read_to_end(&mut bytes).map_err(|error| error.to_string())?;
    if bytes.len() > MAX_PACKAGE { return Err("Cached plugin is too large".into()); }
    load_package(plugin, &bytes, &signature)
}

pub(crate) fn available(app: &AppHandle, plugin: Plugin) -> Option<Package> {
    load_cached(&cache_path(app, plugin).ok()?, plugin).ok()
}

async fn download(client: &reqwest::Client, url: &str, limit: usize) -> Result<Vec<u8>, String> {
    let response = client.get(url).send().await.and_then(reqwest::Response::error_for_status)
        .map_err(|error| error.without_url().to_string())?;
    read_limited(response, limit).await
}

pub(crate) async fn read_limited(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| error.without_url().to_string())? {
        if bytes.len() + chunk.len() > limit { return Err("Plugin download is too large".into()); }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn update_package(app: &AppHandle, client: &reqwest::Client, plugin: Plugin, version: &Version) -> Result<(), String> {
    if available(app, plugin).is_some_and(|current| version <= &current.version) { return Ok(()); }
    let url = plugin.archive_url(version);
    let sig_url = format!("{url}.sig");
    let (bytes, signature) = tokio::try_join!(
        download(client, &url, MAX_PACKAGE),
        download(client, &sig_url, MAX_METADATA),
    )?;
    let package = load_package(plugin, &bytes, &signature)?;
    if &package.version != version { return Err("Plugin version does not match its release".into()); }

    let path = cache_path(app, plugin)?;
    let directory = path.parent().ok_or("Invalid plugin cache path")?;
    fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    let mut file = tempfile::NamedTempFile::new_in(directory).map_err(|error| error.to_string())?;
    file.write_all(&(signature.len() as u32).to_le_bytes())
        .and_then(|_| file.write_all(&signature))
        .and_then(|_| file.write_all(&bytes))
        .map_err(|error| error.to_string())?;
    file.persist(path).map_err(|error| error.to_string())?;
    Ok(())
}

async fn release_list() -> Result<(reqwest::Client, Vec<Release>), String> {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(12))
        .user_agent("BD2ModManager").build().map_err(|error| error.to_string())?;
    let index = download(&client, RELEASE_LIST_URL, MAX_PACKAGE).await?;
    let releases = serde_json::from_slice(&index).map_err(|error| error.to_string())?;
    Ok((client, releases))
}

async fn refresh_package(app: &AppHandle, client: &reqwest::Client, releases: &[Release], plugin: Plugin, tag: Option<&str>) -> Result<(), String> {
    let version = releases.iter()
        .filter(|release| tag.is_none_or(|tag| tag == release.tag_name))
        .filter_map(|release| release.plugin_version(plugin))
        .max()
        .ok_or("No published signed plugin release found")?;
    update_package(app, client, plugin, &version).await
}

pub(crate) async fn download_selected(app: &AppHandle, plugin: Plugin, tag: Option<&str>) -> Result<(), String> {
    let _operation = LAST_CHECK.lock().await;
    let (client, releases) = release_list().await?;
    refresh_package(app, &client, &releases, plugin, tag).await
}

pub(crate) async fn refresh_installed(app: &AppHandle, game: &Path, config: &crate::config::AppConfig) {
    let dating_installed = config.auto_update_dating && Plugin::Dating.installed(game);
    let skins_installed = config.auto_update_skins && Plugin::Skins.installed(game);
    if !dating_installed && !skins_installed { return; }
    let mut last_check = LAST_CHECK.lock().await;
    if last_check.is_some_and(|time| time.elapsed() < CHECK_INTERVAL) { return; }
    *last_check = Some(Instant::now());
    for (enabled, plugin) in [(dating_installed, Plugin::Dating), (skins_installed, Plugin::Skins)] {
        if enabled {
            let handle = app.clone();
            tauri::async_runtime::spawn(async move {
                let status = crate::plugin_pages::refresh(&handle, plugin).await;
                log::debug!("Page check for {}: {:?}", plugin.id(), status);
            });
        }
    }
    let result = async {
        let (client, releases) = release_list().await?;
        let (dating, skins) = tokio::join!(
            async {
                if dating_installed { refresh_package(app, &client, &releases, Plugin::Dating, None).await?; }
                Ok::<_, String>(())
            },
            async {
                if skins_installed { refresh_package(app, &client, &releases, Plugin::Skins, None).await?; }
                Ok::<_, String>(())
            },
        );
        dating.and(skins)
    }.await;
    if let Err(error) = result { log::warn!("Could not refresh game plugins: {error}"); }
}

#[cfg(test)]
mod release_tests {
    use super::*;

    #[test]
    fn only_considers_stable_published_releases_with_signed_archives() {
        let releases: Vec<Release> = serde_json::from_value(serde_json::json!([
            { "tag_name": "dating-v0.5.4", "draft": false, "prerelease": false, "assets": [] },
            { "tag_name": "dating-v0.5.5", "draft": true, "prerelease": false, "assets": [
                { "name": "BD2PreviewInteractions-0.5.5.zip" },
                { "name": "BD2PreviewInteractions-0.5.5.zip.sig" }
            ] },
            { "tag_name": "dating-v0.5.3", "draft": false, "prerelease": false, "assets": [
                { "name": "BD2PreviewInteractions-0.5.3.zip" },
                { "name": "BD2PreviewInteractions-0.5.3.zip.sig" }
            ] }
        ])).unwrap();
        assert_eq!(releases.iter().filter_map(|release| release.plugin_version(Plugin::Dating)).max(),
            Some(Version::new(0, 5, 3)));
    }
}
