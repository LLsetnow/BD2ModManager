use std::{collections::{BTreeMap, HashSet}, fs, path::{Path, PathBuf}};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::Manager;
use crate::{AppState, game::{bundled_plugins, game::BundledPluginStatus, plugin_releases::{self, Package, Plugin}}, utils::path::get_game_dir};

const PLUGIN_DLL: &str = "BD2CostumeSkins.dll";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinMapping {
    source_id: String,
    target_id: String,
    label: String,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
    enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinSettings {
    schema_version: u32,
    #[serde(default = "default_enabled")]
    enabled: bool,
    #[serde(default)]
    mappings: Vec<SkinMapping>,
    #[serde(default)]
    selected_skins: BTreeMap<String, String>,
}

fn default_enabled() -> bool { true }

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum SkinChange {
    SetEnabled { enabled: bool },
    SetAllMappings { enabled: bool },
    UpdateMapping { source_id: String, target_id: String, enabled: bool },
    SelectSkin { source_id: String, target_id: String },
}

fn reconcile_with_fixed(existing: &SkinSettings, fixed: &SkinSettings) -> SkinSettings {
    let mappings: Vec<SkinMapping> = fixed.mappings.iter().map(|entry| {
        let previous = existing.mappings.iter()
            .find(|m| m.source_id == entry.source_id && m.target_id == entry.target_id);
        SkinMapping {
            source_id: entry.source_id.clone(),
            target_id: entry.target_id.clone(),
            label: entry.label.clone(),
            enabled: previous.map_or(entry.enabled, |m| m.enabled),
            extra: previous.unwrap_or(entry).extra.clone(),
        }
    }).collect();

    let mut selected_skins = BTreeMap::new();
    for mapping in &mappings {
        if selected_skins.contains_key(&mapping.source_id) {
            continue;
        }
        let source = &mapping.source_id;
        let chosen = match existing.selected_skins.get(source) {
            Some(target) if target == source
                || mappings.iter().any(|m| &m.source_id == source && &m.target_id == target) =>
            {
                target.clone()
            }
            Some(_) => source.clone(),
            None => fixed.selected_skins.get(source).cloned().unwrap_or_else(|| source.clone()),
        };
        selected_skins.insert(source.clone(), chosen);
    }

    SkinSettings {
        schema_version: fixed.schema_version,
        enabled: existing.enabled,
        mappings,
        selected_skins,
    }
}

fn apply_change(current: &SkinSettings, change: SkinChange) -> Result<SkinSettings, String> {
    let mut next = current.clone();
    match change {
        SkinChange::SetEnabled { enabled } => next.enabled = enabled,
        SkinChange::SetAllMappings { enabled } => {
            for row in &mut next.mappings {
                row.enabled = enabled;
            }
        },
        SkinChange::UpdateMapping { source_id, target_id, enabled } => {
            let row = next.mappings.iter_mut().find(|m| m.source_id == source_id && m.target_id == target_id).ok_or("该映射已不存在，请刷新页面")?;
            row.enabled = enabled;
        },
        SkinChange::SelectSkin { source_id, target_id } => {
            if source_id != target_id && !next.mappings.iter().any(|m| m.enabled && m.source_id == source_id && m.target_id == target_id) {
                return Err("目标皮肤尚未启用".into());
            }
            next.selected_skins.insert(source_id, target_id);
        },
    }
    validate_layout(&next)?;
    Ok(next)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Costume {
    id: String,
    character_id: u64,
    name: String,
    costume: String,
    skin_type: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SkinStatus {
    settings: SkinSettings,
    costumes: Vec<Costume>,
    #[serde(flatten)]
    plugin: BundledPluginStatus,
    settings_path: String,
}

fn defaults() -> SkinSettings {
    serde_json::from_str(include_str!(env!("SKIN_DEFAULTS")))
        .expect("bundled costume skin settings")
}

fn catalog(data: &Value) -> Vec<Costume> {
    data["characters"].as_array().into_iter().flatten().filter_map(|row| Some(Costume {
        id: row["costume_id"].as_str()?.into(), character_id: row["character_id"].as_u64()?,
        name: row.pointer("/character_name/cn")?.as_str()?.into(),
        costume: row.pointer("/costume_name/cn")?.as_str()?.into(),
        skin_type: row["skin_type"].as_str().unwrap_or("normal").into(),
    })).collect()
}

fn valid_id(id: &str) -> bool { id.len() == 6 && id != "000000" && id.bytes().all(|b| b.is_ascii_digit()) }

fn validate_layout(settings: &SkinSettings) -> Result<(), String> {
    if settings.schema_version != 1 { return Err("不支持的皮肤配置版本".into()); }
    let mut pairs = HashSet::new();
    let sources: HashSet<_> = settings.mappings.iter().map(|m| &m.source_id).collect();
    for mapping in &settings.mappings {
        if !valid_id(&mapping.source_id) || !valid_id(&mapping.target_id) || mapping.source_id == mapping.target_id
            || mapping.label.chars().count() > 100 || !pairs.insert((&mapping.source_id, &mapping.target_id)) {
            return Err("皮肤映射编号或名称无效，或映射重复".into());
        }
        if sources.contains(&mapping.target_id) { return Err("皮肤目标不能同时作为映射来源".into()); }
    }
    for (source, target) in &settings.selected_skins {
        if !sources.contains(source) || !valid_id(target) || (source != target
            && !settings.mappings.iter().any(|m| &m.source_id == source && &m.target_id == target)) {
            return Err("当前皮肤不属于该服装的映射".into());
        }
    }
    Ok(())
}

fn validate_against_catalog(settings: &SkinSettings, costumes: &[Costume]) -> Result<(), String> {
    validate_layout(settings)?;
    for mapping in &settings.mappings {
        let source = costumes.iter().find(|entry| entry.id == mapping.source_id).ok_or("找不到来源服装")?;
        let target = costumes.iter().find(|entry| entry.id == mapping.target_id).ok_or("找不到目标服装")?;
        if source.character_id != target.character_id { return Err("请选择同一角色的皮肤".into()); }
    }
    Ok(())
}

fn game_catalog(app: &tauri::AppHandle, assets: &Path) -> Result<Vec<Costume>, String> {
    let characters = crate::updater::game_data::load_characters(app, assets)
        .map_err(|error| error.to_string())?;
    Ok(catalog(&characters))
}

fn asset_root(state: &AppState) -> Result<PathBuf, String> {
    Ok(state.config.lock().map_err(|error| error.to_string())?.asset_library_path())
}

fn plugin_dir(state: &AppState) -> Result<PathBuf, String> {
    let config = state.config.lock().map_err(|e| e.to_string())?;
    let game = get_game_dir(&config).ok_or("请先在设置中选择游戏目录")?;
    if !game.join("BrownDust II.exe").exists() { return Err("游戏目录无效".into()); }
    checked_plugin_dir(&game)
}

fn checked_plugin_dir(game: &Path) -> Result<PathBuf, String> {
    let dir = plugin_dir_for_game(game);
    for name in [PLUGIN_DLL, "settings.json"] {
        crate::utils::archive::check_destination(game, &format!("BepInEx/plugins/BD2CostumeSkins/{name}"))
            .map_err(|e| e.to_string())?;
    }
    Ok(dir)
}

fn plugin_dir_for_game(game: &Path) -> PathBuf {
    game.join("BepInEx/plugins/BD2CostumeSkins")
}

pub(crate) fn bundled_plugin_status(app: &tauri::AppHandle, state: &AppState) -> BundledPluginStatus {
    let dll = plugin_dir(state).ok().map(|dir| dir.join(PLUGIN_DLL));
    let package = plugin_releases::available(app, Plugin::Skins);
    BundledPluginStatus::from_release(dll, Plugin::Skins, package.as_ref())
}

pub(crate) fn plugin_status_for_game(game: &Path, package: Option<&Package>) -> BundledPluginStatus {
    BundledPluginStatus::from_release(Some(plugin_dir_for_game(game).join(PLUGIN_DLL)), Plugin::Skins, package)
}

pub(crate) fn parse_plugin_mappings(bytes: &[u8]) -> Result<SkinSettings, String> {
    let settings = serde_json::from_slice(bytes).map_err(|error| error.to_string())?;
    validate_layout(&settings)?;
    Ok(settings)
}

fn merge_missing_defaults(mut base: SkinSettings, bundled: &SkinSettings) -> SkinSettings {
    for entry in &bundled.mappings {
        if !base.mappings.iter().any(|m| m.source_id == entry.source_id && m.target_id == entry.target_id) {
            base.mappings.push(entry.clone());
        }
    }
    for (source, target) in &bundled.selected_skins {
        base.selected_skins.entry(source.clone()).or_insert_with(|| target.clone());
    }
    base
}

pub(crate) fn validate_download(app: &tauri::AppHandle, settings: &SkinSettings) -> Result<(), String> {
    let assets = asset_root(&app.state::<AppState>())?;
    let catalog = game_catalog(app, &assets)?;
    let merged = append_mappings(defaults(), settings);
    validate_against_catalog(&merged, &catalog)
}

fn append_mappings(mut fixed: SkinSettings, download: &SkinSettings) -> SkinSettings {
    for row in &download.mappings {
        if fixed.mappings.iter().any(|m| m.source_id == row.source_id && m.target_id == row.target_id) {
            continue;
        }
        fixed.mappings.push(row.clone());
        fixed.selected_skins.entry(row.source_id.clone()).or_insert_with(|| row.source_id.clone());
    }
    fixed
}

fn with_download(app: &tauri::AppHandle, fixed: SkinSettings) -> SkinSettings {
    match crate::plugin_pages::mappings(app) {
        Some(data) => append_mappings(fixed, &data),
        None => fixed,
    }
}

fn package_defaults(package: &Package) -> Result<SkinSettings, String> {
    let bundled = defaults();
    match package.mappings.as_deref() {
        Some(bytes) => Ok(merge_missing_defaults(parse_plugin_mappings(bytes)?, &bundled)),
        None => Ok(bundled),
    }
}

fn fixed_for_installed_plugin(app: &tauri::AppHandle, dir: Option<&Path>) -> Result<SkinSettings, String> {
    Ok(with_download(app, installed_defaults(app, dir)?))
}

fn installed_defaults(app: &tauri::AppHandle, dir: Option<&Path>) -> Result<SkinSettings, String> {
    let package = plugin_releases::available(app, Plugin::Skins);
    if let Some(dir) = dir {
        match fs::read(dir.join(PLUGIN_DLL)) {
            Ok(dll) if package.as_ref().is_none_or(|candidate| candidate.dll != dll) => {
                // Keep the current mappings while the new DLL is waiting to be installed,
                // while still backfilling newly bundled default mappings.
                let path = dir.join("settings.json");
                if path.is_file() {
                    return Ok(merge_missing_defaults(read_json_file(&path)?, &defaults()));
                }
                return Ok(defaults());
            }
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.to_string()),
            _ => {}
        }
    }
    package.as_ref().map(package_defaults).unwrap_or_else(|| Ok(defaults()))
}

fn manager_path(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_data_dir().map_err(|e| e.to_string())?.join("costume-skins.json"))
}

fn read_json_file(path: &Path) -> Result<SkinSettings, String> {
    let settings: SkinSettings = serde_json::from_slice(&fs::read(path).map_err(|e| e.to_string())?)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if settings.schema_version != 1 {
        return Err("不支持的皮肤配置版本".into());
    }
    Ok(settings)
}

fn read_reconciled_settings(
    game_settings: Option<&Path>,
    manager_settings: Option<&Path>,
    fixed: &SkinSettings,
) -> Result<(SkinSettings, bool), String> {
    if let Some(path) = game_settings {
        if path.exists() {
            let existing = read_json_file(path)?;
            let reconciled = reconcile_with_fixed(&existing, fixed);
            validate_layout(&reconciled)?;
            let changed = reconciled != existing;
            return Ok((reconciled, changed));
        }
    }
    if let Some(path) = manager_settings {
        if path.exists() {
            let existing = read_json_file(path)?;
            let reconciled = reconcile_with_fixed(&existing, fixed);
            validate_layout(&reconciled)?;
            return Ok((reconciled, true));
        }
    }
    validate_layout(fixed)?;
    Ok((fixed.clone(), true))
}

fn read_settings(app: &tauri::AppHandle, state: &AppState) -> Result<SkinSettings, String> {
    let dir = plugin_dir(state).ok();
    let fixed = fixed_for_installed_plugin(app, dir.as_deref())?;
    read_settings_for_dir(app, dir.as_deref(), &fixed)
}

fn read_settings_for_dir(app: &tauri::AppHandle, dir: Option<&Path>, fixed: &SkinSettings) -> Result<SkinSettings, String> {
    let game = dir.map(|dir| dir.join("settings.json"));
    let manager = manager_path(app)?;
    let (settings, _) = read_reconciled_settings(game.as_deref(), Some(&manager), fixed)?;
    Ok(settings)
}

fn sync_settings_in_dir(
    dir: &Path,
    manager_settings: Option<&Path>,
    fixed: &SkinSettings,
) -> Result<bool, String> {
    let game_settings = dir.join("settings.json");
    let (reconciled, needs_write) = read_reconciled_settings(Some(&game_settings), manager_settings, fixed)?;
    if !needs_write {
        return Ok(false);
    }
    write_json(&game_settings, &reconciled)?;
    if let Some(manager_path) = manager_settings {
        write_json(manager_path, &reconciled)?;
    }
    Ok(true)
}

pub(crate) fn sync_settings_for_game(app: &tauri::AppHandle, game: &Path, assets: &Path, package: &Package) -> Result<bool, String> {
    let dir = checked_plugin_dir(game)?;
    let manager = manager_path(app)?;
    let fixed = with_download(app, package_defaults(package)?);
    validate_against_catalog(&fixed, &game_catalog(app, assets)?)?;
    sync_settings_in_dir(&dir, Some(&manager), &fixed)
}

fn write_json(path: &Path, settings: &SkinSettings) -> Result<(), String> {
    crate::utils::files::write_json_atomic(path, settings).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn get_costume_skins(app: tauri::AppHandle, state: tauri::State<AppState>) -> Result<SkinStatus, String> {
    let _operation = bundled_plugins::lock_installation()?;
    let dir = plugin_dir(&state).ok();
    let manager = manager_path(&app)?;
    let fixed = fixed_for_installed_plugin(&app, dir.as_deref())?;
    let game_settings = dir.as_ref().map(|p| p.join("settings.json"));
    let (settings, needs_write) = read_reconciled_settings(game_settings.as_deref(), Some(&manager), &fixed)?;
    let costumes = game_catalog(&app, &asset_root(&state)?)?;
    validate_against_catalog(&settings, &costumes)?;
    if needs_write {
        if let Some(dir) = &dir {
            let path = dir.join("settings.json");
            if path.exists() || dir.join(PLUGIN_DLL).is_file() {
                write_json(&path, &settings)?;
            }
        }
        if manager.exists() {
            write_json(&manager, &settings)?;
        }
    }
    Ok(SkinStatus {
        settings, costumes, plugin: bundled_plugin_status(&app, &state),
        settings_path: dir.map(|p| p.join("settings.json").to_string_lossy().into_owned()).unwrap_or_default(),
    })
}

#[tauri::command]
pub fn update_costume_skins(app: tauri::AppHandle, state: tauri::State<AppState>, change: SkinChange) -> Result<SkinSettings, String> {
    let _operation = bundled_plugins::lock_installation()?;
    // Apply only this edit to the latest reconciled file, preserving Skin selections made in the game.
    let settings = apply_change(&read_settings(&app, &state)?, change)?;
    validate_against_catalog(&settings, &game_catalog(&app, &asset_root(&state)?)?)?;
    write_json(&plugin_dir(&state)?.join("settings.json"), &settings)?;
    write_json(&manager_path(&app)?, &settings)?;
    Ok(settings)
}

#[tauri::command]
pub async fn install_costume_skins(app: tauri::AppHandle, state: tauri::State<'_, AppState>, tag: Option<String>) -> Result<(), String> {
    let dir = plugin_dir(&state)?;
    let game = dir.ancestors().nth(3).ok_or("无效游戏路径")?;
    if !bundled_plugins::has_bepinex(game) {
        return Err("请先安装 BepInEx 模组加载器".into());
    }
    bundled_plugins::require_game_closed()?;
    let download = plugin_releases::download_selected(&app, Plugin::Skins, tag.as_deref()).await;
    if tag.is_some() { download.as_ref().map_err(Clone::clone)?; }
    let _operation = bundled_plugins::lock_installation()?;
    if plugin_dir(&state)? != dir || !bundled_plugins::has_bepinex(game) {
        return Err("游戏目录或模组框架已改变，请重新安装".into());
    }
    bundled_plugins::require_game_closed()?;
    let package = plugin_releases::available(&app, Plugin::Skins)
        .ok_or_else(|| download.err().unwrap_or_else(|| "没有可用的插件下载包".into()))?;
    if tag.is_some_and(|tag| tag != format!("skins-v{}", package.version)) {
        return Err("PluginReleaseChanged".into());
    }
    deploy_bundled_plugin(&app, game, &asset_root(&state)?, &package, true).map(|_| ())
}

#[tauri::command]
pub async fn uninstall_costume_skins(state: tauri::State<'_, AppState>) -> Result<(), String> {
    let _operation = bundled_plugins::lock_installation()?;
    bundled_plugins::require_game_closed()?;
    let dir = plugin_dir(&state)?;
    match fs::remove_file(dir.join(PLUGIN_DLL)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err("PluginRemovalFailed".into()),
    }
}

pub(crate) fn deploy_bundled_plugin(app: &tauri::AppHandle, game: &Path, assets: &Path, package: &Package, force: bool) -> Result<bool, String> {
    let dir = checked_plugin_dir(game)?;
    let fixed = with_download(app, package_defaults(package)?);
    let settings = read_settings_for_dir(app, Some(&dir), &fixed)?;
    validate_against_catalog(&settings, &game_catalog(app, assets)?)?;
    let dll_changed = bundled_plugins::deploy_dll(&dir.join(PLUGIN_DLL), &package.dll, force, |path| {
        bundled_plugins::write_initial_settings(path, &settings)
    })?;
    let settings_changed = sync_settings_in_dir(&dir, Some(&manager_path(app)?), &fixed)?;
    Ok(dll_changed || settings_changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn validate(settings: &SkinSettings) -> Result<(), String> {
        let data = serde_json::from_str(include_str!("../data/characters.json")).unwrap();
        validate_against_catalog(settings, &catalog(&data))
    }

    fn sample_settings() -> SkinSettings {
        SkinSettings {
            schema_version: 1,
            enabled: true,
            mappings: vec![SkinMapping {
                extra: BTreeMap::new(),
                source_id: "001207".into(),
                target_id: "001297".into(),
                label: "甜蜜的诱惑".into(),
                enabled: true,
            }],
            selected_skins: BTreeMap::from([("001207".into(), "001207".into())]),
        }
    }
    #[test] fn edits_preserve_current_game_selection_and_unrelated_settings() {
        let mut current = sample_settings();
        current.selected_skins.insert("001207".into(), "001297".into());
        let disabled = apply_change(&current, SkinChange::SetEnabled { enabled: false }).unwrap();
        assert_eq!(disabled.selected_skins, current.selected_skins);
        assert!(!disabled.enabled);
        let toggled = apply_change(&disabled, SkinChange::UpdateMapping { source_id: "001207".into(), target_id: "001297".into(), enabled: true }).unwrap();
        assert_eq!(toggled.selected_skins, current.selected_skins);
        assert_eq!(toggled.mappings[0].label, "甜蜜的诱惑");
    }
    #[test] fn disabling_mapping_preserves_selected_skin() {
        let mut current = sample_settings();
        current.selected_skins.insert("001207".into(), "001297".into());
        let disabled = apply_change(&current, SkinChange::UpdateMapping { source_id: "001207".into(), target_id: "001297".into(), enabled: false }).unwrap();
        assert!(!disabled.mappings[0].enabled);
        assert_eq!(disabled.selected_skins["001207"], "001297");
        assert!(apply_change(&disabled, SkinChange::SelectSkin { source_id: "001207".into(), target_id: "001297".into() }).is_err());

        let synced = reconcile_with_fixed(&disabled, &defaults());
        let row = synced.mappings.iter().find(|m| m.source_id == "001207" && m.target_id == "001297").unwrap();
        assert!(!row.enabled);
        assert_eq!(synced.selected_skins["001207"], "001297");

        let re_enabled = apply_change(&disabled, SkinChange::UpdateMapping { source_id: "001207".into(), target_id: "001297".into(), enabled: true }).unwrap();
        assert!(re_enabled.mappings[0].enabled);
        assert_eq!(re_enabled.selected_skins["001207"], "001297");
    }
    #[test] fn camel_case_actions_deserialize_and_reject_removed_actions() {
        let current = sample_settings();
        let change = serde_json::from_value(serde_json::json!({"type":"selectSkin","sourceId":"001207","targetId":"001297"})).unwrap();
        assert_eq!(apply_change(&current, change).unwrap().selected_skins["001207"], "001297");
        assert!(serde_json::from_value::<SkinChange>(serde_json::json!({"type":"addMapping","mapping":{"sourceId":"001207","targetId":"001297","label":"x","enabled":true}})).is_err());
        assert!(serde_json::from_value::<SkinChange>(serde_json::json!({"type":"removeMapping","sourceId":"001207","targetId":"001297"})).is_err());
    }
    #[test] fn reconcile_syncs_fixed_mappings_while_preserving_user_choices() {
        let fixed = defaults();
        let existing = SkinSettings {
            schema_version: 1,
            enabled: false,
            mappings: vec![
                SkinMapping {
                    extra: BTreeMap::new(),
                    source_id: "001207".into(),
                    target_id: "001297".into(),
                    label: "用户改过名".into(),
                    enabled: false,
                },
                SkinMapping {
                    extra: BTreeMap::new(),
                    source_id: "000206".into(),
                    target_id: "000201".into(),
                    label: "自定义映射".into(),
                    enabled: true,
                },
            ],
            selected_skins: BTreeMap::from([
                ("001207".into(), "001297".into()),
                ("000206".into(), "000201".into()),
                ("000306".into(), "000306".into()),
            ]),
        };

        let reconciled = reconcile_with_fixed(&existing, &fixed);
        validate(&reconciled).unwrap();
        // Master switch preserved.
        assert!(!reconciled.enabled);
        // Exact fixed mappings list (length, order, fixed labels).
        assert_eq!(reconciled.mappings.len(), fixed.mappings.len());
        let liatris = reconciled.mappings.iter().find(|m| m.source_id == "001207").unwrap();
        assert_eq!(liatris.label, "甜蜜的诱惑");
        assert!(!liatris.enabled);
        // Custom mapping removed.
        assert!(!reconciled.mappings.iter().any(|m| m.target_id == "000201"));
        // Existing valid selections preserved (including disabled target and original choice).
        assert_eq!(reconciled.selected_skins["001207"], "001297");
        assert_eq!(reconciled.selected_skins["000306"], "000306");
        // Selection pointing to removed custom target falls back to original costume.
        assert_eq!(reconciled.selected_skins["000206"], "000206");
        // Newly added fixed mappings get their default enabled state and selection.
        assert!(reconciled.mappings.iter().any(|m| m.source_id == "003604" && m.target_id == "003694" && m.enabled));
        assert_eq!(reconciled.selected_skins["003604"], "003604");
        assert_eq!(reconciled.selected_skins["067502"], "067502");
        assert_eq!(reconciled.selected_skins["021301"], "021391");
    }
    #[test] fn sync_settings_in_dir_updates_outdated_file_and_skips_when_current() {
        let dir = tempfile::tempdir().unwrap();
        let plugin_dir = dir.path().join("BD2CostumeSkins");
        let manager_file = dir.path().join("costume-skins.json");
        let fixed = defaults();

        let outdated = SkinSettings {
            schema_version: 1,
            enabled: true,
            mappings: vec![SkinMapping {
                extra: BTreeMap::new(),
                source_id: "001207".into(),
                target_id: "001297".into(),
                label: "旧名称".into(),
                enabled: false,
            }],
            selected_skins: BTreeMap::from([("001207".into(), "001207".into())]),
        };
        write_json(&plugin_dir.join("settings.json"), &outdated).unwrap();

        assert!(sync_settings_in_dir(&plugin_dir, Some(&manager_file), &fixed).unwrap());
        let updated = read_json_file(&plugin_dir.join("settings.json")).unwrap();
        assert_eq!(updated.mappings.len(), fixed.mappings.len());
        assert_eq!(updated.mappings.iter().find(|m| m.source_id == "001207").unwrap().label, "甜蜜的诱惑");
        assert!(!updated.mappings.iter().find(|m| m.source_id == "001207").unwrap().enabled);
        assert_eq!(updated.selected_skins["001207"], "001207");
        assert!(manager_file.exists());

        // Second sync is a no-op when already reconciled.
        assert!(!sync_settings_in_dir(&plugin_dir, Some(&manager_file), &fixed).unwrap());
    }
    #[test] fn master_switch_preserves_choices_and_supports_legacy_settings() {
        let mut json = serde_json::to_value(sample_settings()).unwrap();
        json.as_object_mut().unwrap().remove("enabled");
        let mut settings: SkinSettings = serde_json::from_value(json).unwrap();
        assert!(settings.enabled);
        settings.selected_skins.insert("001207".into(), "001297".into());
        let mappings = serde_json::to_value(&settings.mappings).unwrap();
        settings.enabled = false;
        validate(&settings).unwrap();
        let saved = serde_json::to_value(&settings).unwrap();
        assert_eq!(saved["mappings"], mappings);
        let loaded: SkinSettings = serde_json::from_value(saved).unwrap();
        assert!(!loaded.enabled);
        assert_eq!(loaded.selected_skins["001207"], "001297");
    }
    #[test]
    fn additions_keep_user_selection_and_default_to_base() {
        let mut fixed = defaults();
        let last = fixed.mappings.pop().unwrap();
        fixed.selected_skins.remove(&last.source_id);
        fixed.mappings[0].enabled = false;
        let updated = append_mappings(fixed, &defaults());
        assert_eq!(updated.mappings.len(), defaults().mappings.len());
        assert!(!updated.mappings[0].enabled);
        assert_eq!(updated.selected_skins[&last.source_id], last.source_id);
        assert_eq!(append_mappings(updated.clone(), &defaults()), updated);
    }

    #[test]
    fn preserve_plugin_fields() {
        let mut existing = defaults();
        existing.mappings[0].extra.insert("animationEnabled".into(), Value::Bool(false));
        let updated = reconcile_with_fixed(&existing, &defaults());
        let data = serde_json::to_value(updated).unwrap();
        assert_eq!(data["mappings"][0]["animationEnabled"], false);
    }

    #[test]
    fn bundled_skin_settings_are_valid() {
        let settings = defaults();
        validate(&settings).unwrap();
        assert!(settings.enabled);
        assert_eq!(settings.mappings.len(), 22);
        assert!(settings.mappings.iter().any(|m| m.source_id == "003303" && m.target_id == "003393" && m.enabled));
        assert!(settings.selected_skins.get("003303").is_none_or(|id| id == "003303"));
        assert_eq!(settings.selected_skins["001002"], "001002");
        assert!(settings.mappings.iter().any(|m| m.source_id == "001002" && m.target_id == "001092" && m.label == "红莲" && m.enabled));
        assert_eq!(settings.selected_skins["000306"], "000396");
        assert_eq!(settings.selected_skins["001107"], "001107");
        assert_eq!(settings.selected_skins["003604"], "003604");
        assert_eq!(settings.selected_skins["067502"], "067502");
        assert_eq!(settings.selected_skins["003802"], "003802");
        assert_eq!(settings.selected_skins["004202"], "004202");
        assert_eq!(settings.selected_skins["068002"], "068002");
        assert!(settings.mappings.iter().any(|m| m.source_id == "003604" && m.target_id == "003694" && m.enabled));
        assert!(settings.mappings.iter().any(|m| m.source_id == "067502" && m.target_id == "067592" && m.enabled));
        assert!(settings.mappings.iter().any(|m| m.source_id == "003802" && m.target_id == "003892" && m.label == "享乐主义者" && m.enabled));
        assert!(settings.mappings.iter().any(|m| m.source_id == "004202" && m.target_id == "004292" && m.label == "奇迹馈赠" && m.enabled));
        assert!(settings.mappings.iter().any(|m| m.source_id == "068002" && m.target_id == "068092" && m.label == "王牌猎人" && m.enabled));
        assert_eq!(
            settings.selected_skins.iter().filter(|(source, target)| source != target).count(),
            12
        );
    }
    #[test]
    fn set_all_mappings_toggles_all_entries_while_preserving_selections() {
        let mut current = defaults();
        current.mappings[0].enabled = false;
        current.mappings[1].enabled = false;
        let enabled = apply_change(&current, SkinChange::SetAllMappings { enabled: true }).unwrap();
        assert!(enabled.mappings.iter().all(|m| m.enabled));
        assert_eq!(enabled.selected_skins, current.selected_skins);

        let disabled = apply_change(&enabled, SkinChange::SetAllMappings { enabled: false }).unwrap();
        assert!(disabled.mappings.iter().all(|m| !m.enabled));
        assert_eq!(disabled.selected_skins, current.selected_skins);

        let re_enabled = apply_change(&disabled, SkinChange::SetAllMappings { enabled: true }).unwrap();
        assert!(re_enabled.mappings.iter().all(|m| m.enabled));
        assert_eq!(re_enabled.selected_skins, current.selected_skins);
    }
    #[test]
    fn merge_missing_defaults_backfills_new_mappings_without_overwriting_existing() {
        let mut outdated = defaults();
        outdated.mappings.retain(|m| m.source_id != "003802");
        outdated.selected_skins.remove("003802");
        outdated.mappings.retain(|m| m.source_id != "001002");
        outdated.selected_skins.remove("001002");
        outdated.mappings[0].enabled = false;

        let merged = merge_missing_defaults(outdated, &defaults());
        validate(&merged).unwrap();
        assert_eq!(merged.mappings.len(), defaults().mappings.len());
        assert_eq!(merged.selected_skins["001002"], "001002");
        assert!(!merged.mappings[0].enabled);
        assert!(merged.mappings.iter().any(|m| m.source_id == "003802" && m.target_id == "003892" && m.enabled));
        assert_eq!(merged.selected_skins["003802"], "003802");
    }
    #[test] fn rejects_cross_character_and_unknown_ids() {
        let mut settings = sample_settings(); settings.mappings[0].target_id = "000202".into();
        assert!(validate(&settings).is_err());
        settings.mappings[0].target_id = "999999".into(); assert!(validate(&settings).is_err());
    }
    #[test] fn rejects_cycles_duplicates_and_unrelated_selection() {
        let mut settings = sample_settings(); settings.mappings.push(settings.mappings[0].clone());
        assert!(validate(&settings).is_err());
        settings.mappings[1].source_id = "001297".into(); settings.mappings[1].target_id = "001207".into();
        assert!(validate(&settings).is_err());
        settings.mappings.pop(); settings.selected_skins.insert("001207".into(), "001201".into());
        assert!(validate(&settings).is_err());
    }
    #[test] fn disabled_selection_can_be_preserved_and_ids_keep_leading_zeroes() {
        let mut settings = sample_settings(); settings.mappings[0].enabled = false;
        settings.selected_skins.insert("001207".into(), "001297".into()); validate(&settings).unwrap();
        let bytes = serde_json::to_vec(&settings).unwrap();
        let restored: SkinSettings = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(restored.mappings[0].source_id, "001207");
    }
}
