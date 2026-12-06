use std::{collections::HashSet, fs, path::{Path, PathBuf}};
use crate::game::{game::{self, VersionResult}, installer::{self, is_bdx_archive, is_bepinex_archive, is_configmanager_archive}};
use winreg::{enums::HKEY_CURRENT_USER, RegKey};
use log::{info, warn};

use crate::AppState;
use super::bundled_plugins::{self, BundledPluginSync};
use super::plugin_releases::{self, Plugin};

fn get_game_path(state: &AppState) -> Option<PathBuf> {
    let config = state.config.lock().unwrap();
    config
        .game_directory
        .as_ref()
        .map(PathBuf::from)
}

#[tauri::command]
pub fn locate_game() -> Option<Vec<String>> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);

    let Ok(parent_key) = hkcu.open_subkey(r"Software\Neowiz\Browndust2Starter") else {
        warn!("Browndust2Starter registry key not found");
        return None;
    };

    let mut seen = HashSet::new();
    let path_founds: Vec<String> = parent_key
        .enum_keys()
        .flatten()
        .filter_map(|subkey_name| parent_key.open_subkey(subkey_name).ok())
        .filter_map(|key| key.get_value::<String, _>("path").ok())
        .filter(|path| {
            let path = Path::new(path);
            is_valid_game_path(path) && path.canonicalize().is_ok_and(|canonical| {
                seen.insert(canonical.to_string_lossy().to_lowercase())
            })
        })
        .collect();

    info!("found {} game path(s)", path_founds.len());

    if path_founds.is_empty() {
        info!("no game path(s) found");
        None
    } else {
        Some(path_founds)
    }
}

#[tauri::command]
pub fn validate_game_path(path: String) -> bool {
    is_valid_game_path(Path::new(&path))
}

fn is_valid_game_path(path: &Path) -> bool {
    path.is_absolute() && path.join("BrownDust II.exe").is_file() && path.join("BrownDust II_Data").is_dir()
}

#[tauri::command]
pub fn validate_staging_path(
    state: tauri::State<AppState>,
    path: PathBuf,
) -> bool {
    let Some(game_directory) = get_game_path(&state) else {
        return true;
    };

    let mut paths = [
        path,
        game_directory.join("BepInEx/plugins/BrownDustX/mods"),
    ];

    for path in &mut paths {
        // resolve the existing part of the path
        let Some(parent) = path.ancestors().find(|parent| parent.exists()) else {
            return false;
        };

        let Ok(resolved) = parent.canonicalize() else {
            return false;
        };

        let resolved = resolved.join(path.strip_prefix(parent).unwrap());
        *path = PathBuf::from(resolved.to_string_lossy().to_lowercase());
    }

    let staging = &paths[0];
    let game_mods = &paths[1];

    !staging.starts_with(game_mods) && !game_mods.starts_with(staging)
}

#[tauri::command]
pub fn get_game_version(state: tauri::State<AppState>) -> Option<String> {
    let game_path = get_game_path(&state)?;
    game::get_game_version(&game_path)
}

#[tauri::command]
pub fn get_characters(app_handle: tauri::AppHandle, state: tauri::State<AppState>) -> Result<serde_json::Value, String> {
    let asset_root = state.config.lock().map_err(|e| e.to_string())?.asset_library_path();
    crate::updater::game_data::load_characters(&app_handle, &asset_root).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn launch_game(
    app: tauri::AppHandle,
    state: tauri::State<AppState>,
    vanilla: bool,
) -> Result<(), String> {
    let _operation = bundled_plugins::lock_installation()?;
    let config = state.config.lock().map_err(|e| e.to_string())?.get_config().clone();
    let game_path = config
        .game_directory
        .as_deref()
        .map(PathBuf::from)
        .ok_or("Game path not set")?;

    let exe_path = game_path.join("BrownDust II.exe");

    if !exe_path.exists() {
        return Err("Game executable not found".to_string());
    }

    if !vanilla && is_valid_game_path(&game_path) {
        match bundled_plugins::synchronize(&app, &game_path, &config) {
            Ok(result) => {
                for error in result.errors {
                    warn!("Could not update a bundled plugin before launching the game: {error}");
                }
            }
            Err(error) => warn!("Could not check bundled plugins before launching the game: {error}"),
        }
    }

    if vanilla {
        std::process::Command::new(exe_path)
            .args(["--doorstop-enable", "false", "--doorstop-enabled", "false"])
            .spawn()
            .map_err(|e| e.to_string())?;
    } else {
        std::process::Command::new(exe_path)
            .spawn()
            .map_err(|e| e.to_string())?;
    }

    Ok(())
}

#[tauri::command]
pub fn get_bepinex_version(app_handle: tauri::AppHandle, state: tauri::State<AppState>) -> Option<VersionResult> {
    let game_path = get_game_path(&state)?;
    game::get_bepinex_version(&app_handle, &game_path)
}

#[tauri::command]
pub fn get_browndustx_version(app_handle: tauri::AppHandle, state: tauri::State<AppState>) -> Option<VersionResult> {
    let game_path = get_game_path(&state)?;
    game::get_browndustx_version(&app_handle, &game_path)
}

#[tauri::command]
pub fn get_configmanager_version(app_handle: tauri::AppHandle, state: tauri::State<AppState>) -> Option<VersionResult> {
    let game_path = get_game_path(&state)?;
    game::get_configmanager_version(&app_handle, &game_path)
}

#[derive(serde::Serialize)]
pub struct BundledGamePlugins {
    dating: game::BundledPluginStatus,
    skins: game::BundledPluginStatus,
}

#[tauri::command]
pub fn get_bundled_game_plugins(app: tauri::AppHandle, state: tauri::State<AppState>) -> BundledGamePlugins {
    BundledGamePlugins {
        dating: crate::interactions::bundled_plugin_status(&app, &state),
        skins: crate::skins::bundled_plugin_status(&app, &state),
    }
}

#[tauri::command]
pub(crate) async fn check_bundled_plugin_update(
    app: tauri::AppHandle, state: tauri::State<'_, AppState>, plugin: Plugin,
) -> Result<(), String> {
    if get_game_path(&state).is_some_and(|game| plugin.installed(&game)) {
        plugin_releases::download_selected(&app, plugin, None).await?;
    }
    Ok(())
}

#[tauri::command]
pub(crate) fn update_bundled_plugin(
    app: tauri::AppHandle, state: tauri::State<'_, AppState>, plugin: Plugin, game_directory: PathBuf,
) -> Result<(), String> {
    let _operation = bundled_plugins::lock_installation()?;
    let config = state.config.lock().map_err(|error| error.to_string())?;
    if config.game_directory.as_deref().map(Path::new) != Some(game_directory.as_path())
        || !is_valid_game_path(&game_directory) || !bundled_plugins::has_bepinex(&game_directory)
        || !plugin.installed(&game_directory)
    {
        return Ok(());
    }
    bundled_plugins::require_game_closed()?;
    let Some(package) = plugin_releases::available(&app, plugin) else { return Ok(()); };
    let status = match plugin {
        Plugin::Dating => crate::interactions::plugin_status_for_game(&game_directory, Some(&package)),
        Plugin::Skins => crate::skins::plugin_status_for_game(&game_directory, Some(&package)),
    };
    if status.plugin_current { return Ok(()); }
    let assets = config.asset_library_path();
    match plugin {
        Plugin::Dating => crate::interactions::deploy_bundled_plugin(&app, &game_directory, &assets, &package, false),
        Plugin::Skins => crate::skins::deploy_bundled_plugin(&app, &game_directory, &assets, &package, false),
    }.map(|_| ())
}

#[tauri::command]
pub async fn check_browndustx_update(state: tauri::State<'_, AppState>) -> Result<Option<String>, String> {
    let Some(game) = get_game_path(&state) else { return Ok(None); };
    installer::check_browndustx_update(&game).await.map(|release| release.map(|release| release.version))
}

#[tauri::command]
pub async fn update_browndustx(
    app: tauri::AppHandle, state: tauri::State<'_, AppState>, game_directory: PathBuf,
) -> Result<bool, String> {
    if get_game_path(&state).as_ref() != Some(&game_directory) || !is_valid_game_path(&game_directory) {
        return Ok(false);
    }
    installer::update_browndustx(&app, &state, &game_directory, false).await
}

#[tauri::command]
pub async fn sync_bundled_game_plugins(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    game_directory: PathBuf,
) -> Result<BundledPluginSync, String> {
    if get_game_path(&state).as_ref() != Some(&game_directory) || !is_valid_game_path(&game_directory)
        || !bundled_plugins::has_bepinex(&game_directory)
    {
        return Ok(BundledPluginSync::default());
    }
    let preferences = state.config.lock().map_err(|error| error.to_string())?.get_config().clone();
    let (bdx, ()) = tokio::join!(
        async {
            if preferences.auto_update_brown_dust_x && bundled_plugins::require_game_closed().is_ok() {
                match installer::update_browndustx(&app, &state, &game_directory, true).await {
                    Ok(changed) => return changed,
                    Err(error) => warn!("Could not automatically update BrownDustX: {error}"),
                }
            }
            false
        },
        plugin_releases::refresh_installed(&app, &game_directory, &preferences)
    );
    let config = state.config.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _operation = bundled_plugins::lock_installation()?;
        let config = config.lock().map_err(|e| e.to_string())?.get_config().clone();
        if config.game_directory.as_deref().map(Path::new) != Some(game_directory.as_path())
            || !is_valid_game_path(&game_directory)
        {
            return Ok(BundledPluginSync::default());
        }
        let mut result = bundled_plugins::synchronize(&app, &game_directory, &config)?;
        result.changed |= bdx;
        Ok(result)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn install_bepinex(
    state: tauri::State<'_, AppState>, 
    app_handle: tauri::AppHandle,
    path: Option<PathBuf>,
    url: Option<String>
) -> Result<(), installer::InstallBepInExError> {
    let game_path = {
        let config = state.config.lock().map_err(|_| installer::InstallBepInExError::Unknown("Failed to lock config".into()))?;
        config
            .game_directory
            .as_ref()
            .map(PathBuf::from)
            .ok_or_else(|| installer::InstallBepInExError::GamePathNotSet)?
    };

    
    match (path, url) {
        (Some(path), None) => installer::install_bepinex_from_archive(&app_handle, game_path.clone(), path).await,
        (None, Some(url)) => installer::install_bepinex_from_url(&app_handle, game_path.clone(), url).await,
        _ => Err(installer::InstallBepInExError::Unknown("Either path or url must be provided".to_string())),
    }
}

#[tauri::command]
pub async fn uninstall_bepinex(state: tauri::State<'_, AppState>, app_handle: tauri::AppHandle) -> Result<(), installer::UninstallBepInExError> {
    let game_path = {
        let config = state.config.lock().map_err(|_| installer::UninstallBepInExError::Unknown("Failed to lock config".into()))?;
        config
            .game_directory
            .as_ref()
            .map(PathBuf::from)
            .ok_or_else(|| installer::UninstallBepInExError::GamePathNotSet)?
    };

    installer::uninstall_bepinex(&app_handle, &game_path).await
}

#[tauri::command]
pub async fn install_browndustx(
    state: tauri::State<'_, AppState>, 
    app_handle: tauri::AppHandle,
    path: Option<PathBuf>,
    url: Option<String>
) -> Result<(), installer::InstallPluginError> {
    let game_path = {
        let config = state.config.lock().map_err(|_| installer::InstallPluginError::Unknown("Failed to lock config".into()))?;
        config
            .game_directory
            .as_ref()
            .map(PathBuf::from)
            .ok_or_else(|| installer::InstallPluginError::GamePathNotSet)?
    };

    match (path, url) {
        (Some(path), None) => installer::install_browndustx_plugin_from_archive(&app_handle, &game_path, path).await,
        (None, Some(url)) => installer::install_browndustx_plugin_from_url(&app_handle, &game_path, url).await,
        _ => Err(installer::InstallPluginError::Unknown("Either path or url must be provided".to_string())),
    }
}

#[tauri::command]
pub async fn uninstall_browndustx(
    state: tauri::State<'_, AppState>, 
    app_handle: tauri::AppHandle,
) -> Result<(), installer::UninstallPluginError> {
    let game_path = {
        let config = state.config.lock().map_err(|_| installer::UninstallPluginError::Unknown("Failed to lock config".into()))?;
        config
            .game_directory
            .as_ref()
            .map(PathBuf::from)
            .ok_or_else(|| installer::UninstallPluginError::GamePathNotSet)?
    };

    installer::uninstall_browndustx_plugin(&app_handle, &game_path).await
}

#[tauri::command]
pub async fn install_configmanager(
    state: tauri::State<'_, AppState>, 
    app_handle: tauri::AppHandle,
    path: Option<PathBuf>,
    url: Option<String>
) -> Result<(), installer::InstallPluginError> {
    let game_path = {
        let config = state.config.lock().map_err(|_| installer::InstallPluginError::Unknown("Failed to lock config".into()))?;
        config
            .game_directory
            .as_ref()
            .map(PathBuf::from)
            .ok_or_else(|| installer::InstallPluginError::GamePathNotSet)?
    };

    match (path, url) {
        (Some(path), None) => installer::install_configmanager_plugin_from_archive(&app_handle, &game_path, path).await,
        (None, Some(url)) => installer::install_configmanager_plugin_from_url(&app_handle, &game_path, url).await,
        _ => Err(installer::InstallPluginError::Unknown("Either path or url must be provided".to_string())),
    }
}

#[tauri::command]
pub async fn uninstall_configmanager(
    state: tauri::State<'_, AppState>, 
    app_handle: tauri::AppHandle,
) -> Result<(), installer::UninstallPluginError> {
    let game_path = {
        let config = state.config.lock().map_err(|_| installer::UninstallPluginError::Unknown("Failed to lock config".into()))?;
        config
            .game_directory
            .as_ref()
            .map(PathBuf::from)
            .ok_or_else(|| installer::UninstallPluginError::GamePathNotSet)?
    };

    installer::uninstall_configmanager_plugin(&app_handle, &game_path).await
}

#[tauri::command]
pub fn determine_archive_type(path: String) -> Result<Option<String>, String> {
    let archive_path = PathBuf::from(path);
    if !archive_path.exists() {
        return Ok(None);
    }

    let file = fs::File::open(&archive_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;

    if is_bepinex_archive(&mut archive) {
        return Ok(Some("BEPINEX".to_string()));
    }

    if is_bdx_archive(&mut archive) {
        return Ok(Some("BROWNDUSTX".to_string()));
    }

    if is_configmanager_archive(&mut archive) {
        return Ok(Some("CONFIGMANAGER".to_string()));
    }

    Ok(None)
}
