use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::utils::path::{get_config_file_path, get_default_asset_library_dir};

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct PluginDevConfig {
    pub enabled: bool,
    pub repo_path: Option<String>,
}

impl PluginDevConfig {
    pub fn trimmed_repo_path(&self) -> Option<PathBuf> {
        self.repo_path
            .as_deref()
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
pub struct DebugModeConfig {
    pub enabled: bool,
    pub mod_preview: PluginDevConfig,
    pub modder: PluginDevConfig,
    pub gluring: PluginDevConfig,
}

impl DebugModeConfig {
    pub fn mod_preview_dev_mode(&self) -> bool {
        self.enabled && self.mod_preview.enabled
    }

    pub fn mod_preview_repo(&self) -> Option<PathBuf> {
        self.mod_preview_dev_mode()
            .then(|| self.mod_preview.trimmed_repo_path())
            .flatten()
    }

    pub fn modder_dev_mode(&self) -> bool {
        self.enabled && self.modder.enabled
    }

    pub fn modder_repo(&self) -> Option<PathBuf> {
        self.modder_dev_mode()
            .then(|| self.modder.trimmed_repo_path())
            .flatten()
    }

    pub fn gluring_dev_mode(&self) -> bool {
        self.enabled && self.gluring.enabled
    }

    pub fn gluring_repo(&self) -> Option<PathBuf> {
        self.gluring_dev_mode()
            .then(|| self.gluring.trimmed_repo_path())
            .flatten()
    }
}

pub fn is_valid_plugin_repo(plugin: &str, path: &Path) -> bool {
    if !path.is_dir() || !path.join("package.json").is_file() {
        return false;
    }
    match plugin {
        "modPreview" => {
            let tauri_dir = path.join("src-tauri");
            tauri_dir.join("tauri.conf.json").is_file() || tauri_dir.join("Cargo.toml").is_file()
        }
        "modder" => {
            path.join("scripts").join("launch.cjs").is_file()
                || path.join("app").join("main.cjs").is_file()
        }
        "gluring" => {
            path.join("gluring.mjs").is_file()
                || path.join("src-tauri").join("tauri.conf.json").is_file()
        }
        _ => false,
    }
}

pub fn read_repo_package_version(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path.join("package.json")).ok()?;
    let json: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    json.get("version")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct AppConfig {
    pub game_directory: Option<String>,
    pub staging_directory: Option<String>,
    pub asset_library_directory: Option<String>,
    pub language: String,
    pub theme: String,
    pub sync_method: String,
    pub search_mods_recursively: bool,
    pub auto_sync_mods: bool,
    pub auto_sync_mods_delay: u64,
    pub check_for_app_updates: bool,
    pub auto_download_game_data: bool,
    pub auto_update_mod_preview: bool,
    pub auto_update_brown_dust_x: bool,
    pub auto_update_dating: bool,
    pub auto_update_skins: bool,
    pub auto_update_modder: bool,
    pub auto_update_gluring: bool,
    pub skip_update_version: Option<String>,
    pub is_first_launch: bool,
    pub debug_mode: DebugModeConfig,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct PartialAppConfig {
    pub game_directory: Option<String>,
    pub staging_directory: Option<String>,
    pub asset_library_directory: Option<String>,
    pub language: Option<String>,
    pub theme: Option<String>,
    pub sync_method: Option<String>,
    pub search_mods_recursively: Option<bool>,
    pub check_for_app_updates: Option<bool>,
    pub auto_download_game_data: Option<bool>,
    pub auto_update_mod_preview: Option<bool>,
    pub auto_update_brown_dust_x: Option<bool>,
    pub auto_update_dating: Option<bool>,
    pub auto_update_skins: Option<bool>,
    pub auto_update_modder: Option<bool>,
    pub auto_update_gluring: Option<bool>,
    pub skip_update_version: Option<String>,
    pub auto_sync_mods: Option<bool>,
    pub auto_sync_mods_delay: Option<u64>,
    pub is_first_launch: Option<bool>,
    pub debug_mode: Option<DebugModeConfig>,
}

impl AppConfig {
    fn asset_library_override(&self) -> Option<&Path> {
        self.asset_library_directory.as_deref()
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .map(Path::new)
    }

    pub fn asset_library_path(&self) -> PathBuf {
        self.asset_library_override()
            .map(Path::to_path_buf)
            .unwrap_or_else(get_default_asset_library_dir)
    }

    pub fn ensure_default_asset_library(&self) -> std::io::Result<()> {
        if self.asset_library_override().is_none() {
            std::fs::create_dir_all(get_default_asset_library_dir())?;
        }
        Ok(())
    }

    pub fn merge_from(&mut self, partial: PartialAppConfig) {
        if let Some(game_directory) = partial.game_directory {
            self.game_directory = Some(game_directory);
        }
        if let Some(staging_directory) = partial.staging_directory {
            self.staging_directory = Some(staging_directory);
        }
        if let Some(asset_library_directory) = partial.asset_library_directory {
            self.asset_library_directory = Some(asset_library_directory);
        }
        if let Some(language) = partial.language {
            self.language = language;
        }
        if let Some(theme) = partial.theme {
            self.theme = theme;
        }
        if let Some(sync_method) = partial.sync_method {
            self.sync_method = sync_method;
        }
        if let Some(search_mods_recursively) = partial.search_mods_recursively {
            self.search_mods_recursively = search_mods_recursively;
        }
        if let Some(check_for_app_updates) = partial.check_for_app_updates {
            self.check_for_app_updates = check_for_app_updates;
        }
        if let Some(auto_download_game_data) = partial.auto_download_game_data {
            self.auto_download_game_data = auto_download_game_data;
        }
        if let Some(auto_update_mod_preview) = partial.auto_update_mod_preview {
            self.auto_update_mod_preview = auto_update_mod_preview;
        }
        if let Some(value) = partial.auto_update_brown_dust_x {
            self.auto_update_brown_dust_x = value;
        }
        if let Some(value) = partial.auto_update_dating {
            self.auto_update_dating = value;
        }
        if let Some(value) = partial.auto_update_skins {
            self.auto_update_skins = value;
        }
        if let Some(value) = partial.auto_update_modder {
            self.auto_update_modder = value;
        }
        if let Some(value) = partial.auto_update_gluring {
            self.auto_update_gluring = value;
        }
        if let Some(skip_update_version) = partial.skip_update_version {
            self.skip_update_version = Some(skip_update_version);
        }
        if let Some(auto_sync_mods) = partial.auto_sync_mods {
            self.auto_sync_mods = auto_sync_mods;
        }
        if let Some(auto_sync_mods_delay) = partial.auto_sync_mods_delay {
            self.auto_sync_mods_delay = auto_sync_mods_delay;
        }
        if let Some(is_first_launch) = partial.is_first_launch {
            self.is_first_launch = is_first_launch;
        }
        if let Some(debug_mode) = partial.debug_mode {
            self.debug_mode = debug_mode;
        }
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            game_directory: None,
            staging_directory: None,
            asset_library_directory: None,
            language: "zh_CN".into(),
            theme: "dark".into(),
            sync_method: "copy".into(),
            search_mods_recursively: true,
            check_for_app_updates: true,
            auto_download_game_data: true,
            auto_update_mod_preview: true,
            auto_update_brown_dust_x: true,
            auto_update_dating: true,
            auto_update_skins: true,
            auto_update_modder: true,
            auto_update_gluring: true,
            skip_update_version: None,
            auto_sync_mods: true,
            auto_sync_mods_delay: 3000,
            is_first_launch: true,
            debug_mode: DebugModeConfig::default(),
        }
    }
}

impl Default for PartialAppConfig {
    fn default() -> Self {
        Self {
            game_directory: None,
            staging_directory: None,
            asset_library_directory: None,
            language: None,
            theme: None,
            sync_method: None,
            search_mods_recursively: None,
            check_for_app_updates: None,
            auto_download_game_data: None,
            auto_update_mod_preview: None,
            auto_update_brown_dust_x: None,
            auto_update_dating: None,
            auto_update_skins: None,
            auto_update_modder: None,
            auto_update_gluring: None,
            skip_update_version: None,
            auto_sync_mods: None,
            auto_sync_mods_delay: None,
            is_first_launch: None,
            debug_mode: None,
        }
    }
}

#[derive(Clone)]
pub struct BD2Config {
    path: PathBuf,
    config: AppConfig,
}

impl BD2Config {
    pub fn new() -> Self {
        Self { path: get_config_file_path(), config: AppConfig::default() }
    }

    // Keep the existing Tauri store envelope and unrelated fields. Only a missing
    // file is a fresh installation. Do not overwrite an unreadable config.
    fn document(&self) -> std::io::Result<serde_json::Map<String, serde_json::Value>> {
        match std::fs::read(&self.path) {
            Ok(bytes) => Ok(serde_json::from_slice(&bytes)?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(serde_json::Map::new()),
            Err(e) => Err(e),
        }
    }

    pub fn load_config(&mut self) -> std::io::Result<()> {
        self.config = self.document()?.remove("config")
            .map(serde_json::from_value).transpose()?.unwrap_or_default();
        Ok(())
    }

    pub fn get_config(&self) -> &AppConfig {
        &self.config
    }

    pub fn update_config(&mut self, patch: PartialAppConfig) -> std::io::Result<()> {
        let mut next = self.config.clone();
        next.merge_from(patch);
        let mut document = self.document()?;
        let mut fields = match document.remove("config") {
            Some(value) => {
                serde_json::from_value::<AppConfig>(value.clone())?;
                serde_json::from_value::<serde_json::Map<String, serde_json::Value>>(value)?
            }
            None => serde_json::Map::new(),
        };
        if let serde_json::Value::Object(known) = serde_json::to_value(&next)? {
            fields.extend(known);
        }
        document.insert("config".into(), serde_json::Value::Object(fields));
        crate::utils::files::write_json_atomic(&self.path, &document)?;
        self.config = next;
        Ok(())
    }
}

use std::ops::{Deref, DerefMut};

impl Deref for BD2Config {
    type Target = AppConfig;
    fn deref(&self) -> &Self::Target {
        &self.config
    }
}

impl DerefMut for BD2Config {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.config
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_round_trip_preserves_unrelated_values_and_rejects_invalid_store() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.json");
        std::fs::write(&path, br#"{"config":{"language":"en_US","future":5},"other":"keep"}"#).unwrap();
        let mut config = BD2Config { path: path.clone(), config: AppConfig::default() };
        config.load_config().unwrap();
        assert_eq!(config.language, "en_US");
        let change = || PartialAppConfig { language: Some("zh_CN".into()), ..Default::default() };
        config.update_config(change()).unwrap();
        let saved = config.document().unwrap();
        assert_eq!(saved["config"]["future"], 5);
        assert_eq!(saved["config"]["language"], "zh_CN");
        assert_eq!(saved["other"], "keep");
        std::fs::write(&path, b"{").unwrap();
        assert!(config.load_config().is_err());
        assert!(config.update_config(PartialAppConfig { language: Some("ja_JP".into()), ..Default::default() }).is_err());
        assert_eq!(config.language, "zh_CN");
        assert_eq!(std::fs::read(&path).unwrap(), b"{");
    }

    #[test]
    fn unset_asset_library_resolves_next_to_the_executable() {
        let exe = std::env::current_exe().unwrap();
        let expected = exe.parent().unwrap().join("asset");
        for json in ["{}", r#"{"assetLibraryDirectory":null}"#, r#"{"assetLibraryDirectory":" "}"#] {
            let settings: AppConfig = serde_json::from_str(json).unwrap();
            assert_eq!(settings.asset_library_path(), expected);
        }
        assert!(serde_json::to_value(AppConfig::default()).unwrap()["assetLibraryDirectory"].is_null());
    }

    #[test]
    fn a_saved_asset_library_path_takes_priority() {
        let selected = tempfile::tempdir().unwrap();
        let settings: AppConfig = serde_json::from_value(serde_json::json!({
            "assetLibraryDirectory": selected.path(),
        })).unwrap();
        assert_eq!(settings.asset_library_path(), selected.path());
    }

    #[test]
    fn debug_mode_defaults_disabled_and_validates_plugin_repos() {
        let mut settings: AppConfig = serde_json::from_str("{}").unwrap();
        assert!(!settings.debug_mode.enabled);
        assert!(settings.debug_mode.mod_preview_repo().is_none());
        assert!(settings.debug_mode.modder_repo().is_none());

        let preview_dir = tempfile::tempdir().unwrap();
        std::fs::write(preview_dir.path().join("package.json"), r#"{"version":"1.0.11"}"#).unwrap();
        std::fs::create_dir_all(preview_dir.path().join("src-tauri")).unwrap();
        std::fs::write(preview_dir.path().join("src-tauri").join("tauri.conf.json"), "{}").unwrap();
        assert!(is_valid_plugin_repo("modPreview", preview_dir.path()));
        assert!(!is_valid_plugin_repo("modder", preview_dir.path()));
        assert_eq!(read_repo_package_version(preview_dir.path()).as_deref(), Some("1.0.11"));

        let modder_dir = tempfile::tempdir().unwrap();
        std::fs::write(modder_dir.path().join("package.json"), r#"{"version":"1.2.5"}"#).unwrap();
        std::fs::create_dir_all(modder_dir.path().join("scripts")).unwrap();
        std::fs::write(modder_dir.path().join("scripts").join("launch.cjs"), "").unwrap();
        assert!(is_valid_plugin_repo("modder", modder_dir.path()));
        assert!(!is_valid_plugin_repo("modPreview", modder_dir.path()));
        assert_eq!(read_repo_package_version(modder_dir.path()).as_deref(), Some("1.2.5"));

        settings.merge_from(PartialAppConfig {
            debug_mode: Some(DebugModeConfig {
                enabled: true,
                mod_preview: PluginDevConfig {
                    enabled: true,
                    repo_path: Some(preview_dir.path().to_string_lossy().into_owned()),
                },
                modder: PluginDevConfig {
                    enabled: false,
                    repo_path: Some(modder_dir.path().to_string_lossy().into_owned()),
                },
                gluring: PluginDevConfig::default(),
            }),
            ..Default::default()
        });
        assert_eq!(settings.debug_mode.mod_preview_repo().as_deref(), Some(preview_dir.path()));
        assert!(settings.debug_mode.modder_repo().is_none());
    }
}
