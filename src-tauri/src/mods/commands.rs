use std::{collections::HashMap, io::ErrorKind, path::PathBuf};

use crate::{
    errors::AppError, mods::{BD2Mod, delete::ModDeleteError, preview::{PreviewError, is_texture_mod, preview_image}, sync::{SyncMethod, SyncResult}, types::BD2ModError}, utils::path::{get_game_dir, get_staging_dir, mod_preview_launch_path},
};
use serde::Serialize;
use tauri::{AppHandle, ipc::Channel};

use crate::AppState;
use log::{error};

#[tauri::command]
pub async fn discover_mods(
    _app_handle: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<BD2Mod>, AppError> {
    let config = state.config.lock().unwrap().clone();
    let mod_manager = state.mod_manager.clone();

    let result = tauri::async_runtime::spawn_blocking(move || {
        let mut mod_manager = mod_manager.lock().unwrap();

        mod_manager.discover_mods(
            &get_staging_dir(&config),
            &get_game_dir(&config),
            config.search_mods_recursively,
        )
        .map_err(|error| {
            error!("Failed to discover staging mods: {}", error);
            AppError::Unknown(error.to_string())
        })
    })
    .await;

    result.map_err(|error| {
        error!("Discover mods task panicked: {:?}", error);
        AppError::Unknown(format!("{:?}", error))
    })?
}

#[tauri::command]
pub fn get_mods(state: tauri::State<AppState>) -> Vec<BD2Mod> {
    let mod_manager = state.mod_manager.lock().unwrap();
    mod_manager.get_mods()
}

#[tauri::command]
pub fn enable_mods(
    state: tauri::State<AppState>,
    mod_names: Vec<String>,
) -> Vec<BD2Mod> {
    // returns the updated mods
    let mut mod_manager = state.mod_manager.lock().unwrap();
    mod_manager.enable_mods(mod_names)
}

#[tauri::command]
pub fn disable_mods(
    state: tauri::State<AppState>,
    mod_names: Vec<String>,
) -> Vec<BD2Mod> {
    let mut mod_manager = state.mod_manager.lock().unwrap();
    mod_manager.disable_mods(mod_names)
}

fn launch_mod_preview(
    app_handle: &AppHandle,
    paths: &[PathBuf],
    show_sidebar: bool,
) -> Result<(), PreviewError> {
    use tauri::Manager;
    let debug = app_handle
        .try_state::<AppState>()
        .and_then(|state| state.config.lock().ok().map(|cfg| cfg.debug_mode.clone()));

    let mut command = if let Some(debug_cfg) = debug.as_ref().filter(|d| d.mod_preview_dev_mode()) {
        let repo = debug_cfg
            .mod_preview_repo()
            .filter(|repo| crate::config::is_valid_plugin_repo("modPreview", repo))
            .ok_or_else(|| PreviewError::PreviewFailed {
                reason: "BD2ModPreview developer mode is enabled, but the repository path is not configured or invalid.".into(),
            })?;
        let node_exe = crate::utils::dev_launch::find_node_executable();
        let node_dir = node_exe.as_deref().and_then(std::path::Path::parent);
        let tauri_js = repo
            .join("node_modules")
            .join("@tauri-apps")
            .join("cli")
            .join("tauri.js");
        let mut cmd = if tauri_js.is_file() {
            let mut c = std::process::Command::new(
                node_exe
                    .as_deref()
                    .unwrap_or_else(|| std::path::Path::new("node")),
            );
            c.arg(tauri_js).arg("dev");
            c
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
            let mut c = std::process::Command::new(npm_bin);
            c.args(["run", "tauri", "--", "dev"]);
            c
        };
        crate::utils::dev_launch::prepare_dev_command(&mut cmd, &repo, node_dir);
        if crate::utils::dev_launch::is_tauri_dev_server_running(&repo) {
            cmd.args(["-c", r#"{"build":{"beforeDevCommand":""}}"#]);
        }
        if show_sidebar || !paths.is_empty() {
            cmd.args(["--", "--"]);
            if show_sidebar {
                cmd.arg("--show-sidebar");
            }
            cmd.args(paths);
        }
        cmd
    } else {
        let mod_preview_exe = mod_preview_launch_path(app_handle)
            .ok_or(PreviewError::ModPreviewNotFound)?;
        let mut cmd = std::process::Command::new(mod_preview_exe);
        if show_sidebar {
            cmd.arg("--show-sidebar");
        }
        cmd.args(paths);
        cmd
    };

    if let Some(modder) = crate::updater::modder::path(app_handle) {
        if modder.is_file() {
            command.env("BD2_MODDER_EXE", modder);
        }
    }
    if let Some(modder_repo) = debug
        .as_ref()
        .and_then(|d| d.modder_repo())
        .filter(|repo| crate::config::is_valid_plugin_repo("modder", repo))
    {
        command.env("BD2_MODDER_DEV_DIR", modder_repo);
    }

    command
        .spawn()
        .map_err(|err| match err.kind() {
            ErrorKind::NotFound => PreviewError::ModPreviewNotFound,
            _ => PreviewError::PreviewFailed { reason: err.to_string() },
        })?;
    Ok(())
}

#[tauri::command]
pub fn open_official_resources(app_handle: AppHandle) -> Result<(), AppError> {
    Ok(launch_mod_preview(&app_handle, &[], true)?)
}

#[tauri::command]
pub async fn preview_mods(
    app_handle: AppHandle,
    state: tauri::State<'_, AppState>,
    mod_names: Vec<String>,
) -> Result<(), AppError> {
    let mod_manager_handle = state.mod_manager.clone();

    let result = tauri::async_runtime::spawn_blocking(move || -> Result<(), AppError> {
        let mod_manager = mod_manager_handle.lock().unwrap();
        let expanded_names = crate::mods::grouping::expand_mod_names_with_groups(&mod_manager.cached_mods, &mod_names);
        let mods = expanded_names.iter().map(|mod_name| {
            mod_manager.get_mod_by_name(mod_name).ok_or_else(|| PreviewError::ModNotFound {
                mod_name: mod_name.clone(),
            })
        }).collect::<Result<Vec<_>, _>>()?;
        drop(mod_manager);

        let mut paths = Vec::new();
        for _mod in &mods {
            // check if the mod has errors, like it is a zip file that is not extracted, or a folder that is missing required files, but for example it is only missing modfile there is no problem
            // BD2ModError
            if _mod.errors.iter().any(|e| {
                !matches!(
                    e,
                    BD2ModError::MissingModfile|BD2ModError::Unmanaged|BD2ModError::UnmanagedButInStaging
                )
            }) {
                return Err(PreviewError::ModHasErrors {
                    mod_name: _mod.name.clone(),
                })?;
            }

            let path_buf = PathBuf::from(&_mod.path);

            if !path_buf.exists() {
                return Err(PreviewError::ModNotFound {
                    mod_name: _mod.name.clone(),
                })?;
            }

            if mods.len() == 1 && is_texture_mod(&path_buf) {
                return Ok(preview_image(app_handle, &path_buf)?);
            }

            paths.push(path_buf);
        }

        if paths.is_empty() {
            return Ok(());
        }

        Ok(launch_mod_preview(&app_handle, &paths, false)?)
    })
    .await;

    result.map_err(|error| {
        error!("Preview mod task panicked: {:?}", error);
        AppError::Unknown(format!("{:?}", error))
    })?
}

#[tauri::command]
pub fn install_mod_from_zip(
    state: tauri::State<AppState>,
    path: String,
) -> Result<BD2Mod, AppError> {
    let config = state.config.lock().unwrap();
    let staging_dir = get_staging_dir(&config);
    let mut mod_manager = state.mod_manager.lock().unwrap();
    Ok(mod_manager.install_mod(PathBuf::from(path), &staging_dir)?)
}

#[tauri::command]
pub fn install_mod_from_folder(
    state: tauri::State<AppState>,
    path: String,
) -> Result<BD2Mod, AppError> {
    let config = state.config.lock().unwrap();
    let staging_dir = get_staging_dir(&config);
    let mut mod_manager = state.mod_manager.lock().unwrap();
    Ok(mod_manager.install_mod(PathBuf::from(path), &staging_dir)?)
}

// Sync and unsync uses global events
// sync-start
// sync-progress
// sync-end
#[tauri::command]
pub async fn sync_mods(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    remove_unmanaged_mods: Option<bool>
) -> Result<SyncResult, AppError> {
    let app_handle = app_handle.clone();
    let config_handle = state.config.clone();
    let mod_manager_handle = state.mod_manager.clone();

    let result = tauri::async_runtime::spawn_blocking(move || {
        let config = config_handle.lock().unwrap().clone();
        let mut mod_manager = mod_manager_handle.lock().unwrap();

        let sync_method = match config.sync_method.as_str() {
            "copy" => SyncMethod::Copy,
            // "hardlink" => SyncMethod::Hardlink,
            "symlink" => SyncMethod::Symlink,
            other => return Err(AppError::SyncMethodInvalid {
                method: other.to_string(),
            }),
        };

        let game_dir = match &config.game_directory {
            Some(dir) => dir.clone(),
            None => return Err(AppError::GameDirectoryNotSet),
        };

        mod_manager
            .sync_mods(&app_handle, &PathBuf::from(game_dir), &get_staging_dir(&config), sync_method, remove_unmanaged_mods.unwrap_or(false))
            .map_err(AppError::from)
    })
    .await;

    match result {
        Ok(r) => r,
        Err(e) => {
            error!("Sync task panicked: {:?}", e);
            Err(AppError::Unknown(format!("{:?}", e)))
        }
    }
}

#[tauri::command]
pub async fn unsync_mods(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    remove_unmanaged_mods: Option<bool>
) -> Result<SyncResult, AppError> {
    let app_handle_clone = app_handle.clone();
    let mod_manager_handle = state.mod_manager.clone();
    let config_handle = state.config.clone();

    let (game_dir, staging_dir) = {
        let config = config_handle.lock().unwrap();
        match &config.game_directory {
            Some(dir) => (dir.clone(), get_staging_dir(&config)),
            None => return Err(AppError::GameDirectoryNotSet),
        }
    };

    let result = tauri::async_runtime::spawn_blocking(move || {
        let mut mod_manager = mod_manager_handle.lock().unwrap();
        mod_manager
            .unsync_mods(&app_handle_clone, &PathBuf::from(game_dir), &staging_dir, remove_unmanaged_mods.unwrap_or(false))
            .map_err(AppError::from)
    })
    .await;

    match result {
        Ok(r) => r,
        Err(e) => {
            error!("Unsync task panicked: {:?}", e);
            Err(AppError::Unknown(format!("{:?}", e)))
        }
    }
}


#[tauri::command]
pub fn is_sync_needed(
    _app_handle: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<bool, AppError> {
    let config = state.config.lock().unwrap().clone();
    let mod_manager = state.mod_manager.lock().unwrap();
    let Some(game_dir) = config.game_directory.clone() else {
        return Ok(false);
    };
    let game_dir = PathBuf::from(game_dir);
    let staging_dir = get_staging_dir(&config);
    let sync_method = match config.sync_method.as_str() {
        "copy" => SyncMethod::Copy,
        "symlink" => SyncMethod::Symlink,
        other => return Err(AppError::SyncMethodInvalid {
            method: other.to_string(),
        }),
    };

    Ok(mod_manager.is_sync_needed(&game_dir, &staging_dir, sync_method))
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteModsProgress {
    pub current: usize,
    pub total: usize,
    pub mod_name: String,
}

#[derive(Serialize)]
pub struct DeleteModsResult {
    pub mods: Vec<BD2Mod>,
    pub deleted: Vec<String>,
    pub failed: HashMap<String, ModDeleteError>,
}

#[tauri::command]
pub async fn delete_mods(
    state: tauri::State<'_, AppState>,
    mod_names: Vec<String>,
    on_progress: Channel<DeleteModsProgress>
) -> Result<DeleteModsResult, AppError> {
    let mod_manager_handle = state.mod_manager.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let mut mod_manager = mod_manager_handle.lock().unwrap();

        let total = mod_names.len();
        let mut deleted = Vec::new();
        let mut failed = HashMap::new();

        for (index, mod_name) in mod_names.iter().enumerate() {
            let _ = on_progress.send(DeleteModsProgress {
                current: index + 1,
                total,
                mod_name: mod_name.clone(),
            });

            match mod_manager.delete_mod(mod_name.clone()) {
                Ok(()) => {
                    deleted.push(mod_name.clone());
                }
                Err(error) => {
                    failed.insert(mod_name.clone(), error);
                }
            }
        }

        let all_mods: Vec<BD2Mod> = mod_manager.get_mods();

        DeleteModsResult {
            mods: all_mods, deleted, failed
        }
    })
    .await;

    result.map_err(|e| {
        error!("Delete mods task panicked: {:?}", e);
        AppError::Unknown(format!("{:?}", e))
    })
}

#[tauri::command]
pub async fn rename_mod(
    state: tauri::State<'_, AppState>,
    mod_name: String,
    new_name: String,
) -> Result<BD2Mod, AppError> {
    // [TODO] improve renaming
    let mod_manager_handle = state.mod_manager.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let mut mod_manager = mod_manager_handle.lock().unwrap();
        mod_manager.rename_mod(mod_name, new_name)
    })
    .await;

    result
        .map_err(|e| {
            error!("Rename mod task panicked: {:?}", e);
            AppError::Unknown(format!("{:?}", e))
        })?
        .map_err(AppError::from)
}

#[tauri::command]
pub async fn migrate_mod_id(
    state: tauri::State<'_, AppState>,
    mod_name: String,
    target_id: String,
) -> Result<String, AppError> {
    let mod_manager_handle = state.mod_manager.clone();
    let result = tauri::async_runtime::spawn_blocking(move || -> Result<String, AppError> {
        let mod_manager = mod_manager_handle.lock().unwrap();
        let source_mod = mod_manager
            .get_mod_by_name(&mod_name)
            .ok_or_else(|| crate::mods::id_migration::ModIdMigrationError::ModNotFound {
                mod_name: mod_name.clone(),
            })?;

        let copied_path =
            crate::mods::id_migration::duplicate_mod_with_id(&source_mod, &target_id)?;
        Ok(copied_path.to_string_lossy().into_owned())
    })
    .await;

    result
        .map_err(|error| {
            error!("Migrate mod ID task panicked: {:?}", error);
            AppError::Unknown(format!("{:?}", error))
        })?
}







/// [INFO] Metadata commnds

#[tauri::command]
pub async fn set_mod_author(
    state: tauri::State<'_, AppState>,
    mod_names: Vec<String>,
    author: Option<String>,
) -> Result<Vec<BD2Mod>, AppError> {
    let mod_manager_handle = state.mod_manager.clone();

    let result = tauri::async_runtime::spawn_blocking(move || {
        let mut mod_manager = mod_manager_handle.lock().unwrap();
        mod_manager.set_mod_author(mod_names, author)
    })
    .await;

    result
        .map_err(|error| {
            error!("Set mod author task panicked: {:?}", error);
            AppError::Unknown(format!("{:?}", error))
        })?
        .map_err(AppError::Metadata)
}
