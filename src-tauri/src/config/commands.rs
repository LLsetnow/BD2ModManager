use std::path::Path;

use crate::{AppState, config::{AppConfig, PartialAppConfig, is_valid_plugin_repo}};

#[tauri::command]
pub fn validate_plugin_repo_path(plugin: String, path: String) -> bool {
    let trimmed = path.trim();
    !trimmed.is_empty() && is_valid_plugin_repo(&plugin, Path::new(trimmed))
}

#[tauri::command]
pub fn get_settings(state: tauri::State<AppState>) -> AppConfig {
    let config = state.config.lock().unwrap();
    let mut settings = config.get_config().clone();
    settings.asset_library_directory = Some(settings.asset_library_path().to_string_lossy().into_owned());
    settings
}

#[tauri::command]
pub fn set_settings(app: tauri::AppHandle, state: tauri::State<AppState>, value: PartialAppConfig) -> Result<(), String> {
    if let Some(directory) = value.asset_library_directory.as_deref() {
        if directory.trim().is_empty() || !Path::new(directory).is_absolute() {
            return Err("请选择完整的本地素材库根目录".into());
        }
    }
    let update_asset_library_directory = value.asset_library_directory.is_some();
    // Match the installer's lock order when switching the active game.
    let _installation = value.game_directory.is_some()
        .then(crate::game::bundled_plugins::lock_installation)
        .transpose()?;
    let mut config = state.config.lock().map_err(|_| "Lock poisoned")?;
    config.update_config(value).map_err(|e| e.to_string())
        .map(|()| {
            let root = config.asset_library_path();
            drop(config);
            if update_asset_library_directory {
                if let Err(error) = crate::utils::path::share_asset_library_root(&root) {
                    log::warn!("Failed to share the asset library directory: {error}");
                }
                crate::ipc::publish_preview_mods(app);
            }
        })
}
