use crate::utils::archive::check_destination;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
use tauri::Manager;

use crate::errors::AppError;

#[derive(thiserror::Error, Debug)]
pub enum ThemesError {
    #[error("Theme with name '{0}' already exists.'")]
    AlreadyExists(String),
    #[error("Theme with name '{0}' not found.'")]
    NotFound(String),
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("Invalid theme JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("'{theme_name}' is not a valid theme name ({reason})")]
    InvalidName { theme_name: String, reason: String },
}

const INVALID_NAME_CHARS: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
const MAX_NAME_LENGTH: usize = 200;

const BUILT_IN_THEMES: &[&str] = &["dark-1", "dark-2", "dark-3", "dark-4", "light-1", "light-2"];

pub(crate) fn validate_theme_name(name: &str) -> Result<(), ThemesError> {
    let reason = if name.trim().is_empty() {
        Some("EMPTY_NAME".to_string())
    } else if let Some(bad_char) = name
        .chars()
        .find(|c| INVALID_NAME_CHARS.contains(c) || c.is_control())
    {
        Some(format!("INVALID_CHAR_{}", bad_char.escape_default()))
    } else if BUILT_IN_THEMES.contains(&name.to_lowercase().as_str()) {
        Some("BUILT_IN_NAME".to_string())
    } else if name.ends_with('.') || name.ends_with(' ') {
        Some("TRAILING_DOT_OR_SPACE".to_string())
    } else if name.chars().count() > MAX_NAME_LENGTH {
        Some("TOO_LONG".to_string())
    } else {
        None
    };

    match reason {
        Some(reason) => Err(ThemesError::InvalidName {
            theme_name: name.to_string(),
            reason,
        }),
        None => Ok(()),
    }
}

impl serde::Serialize for ThemesError {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        use serde_json::json;

        let (type_, details): (&str, Option<serde_json::Value>) = match self {
            ThemesError::AlreadyExists(theme_name) => {
                ("AlreadyExists", Some(json!({ "theme_name": theme_name })))
            }
            ThemesError::NotFound(theme_name) => ("NotFound", Some(json!({ "theme_name": theme_name }))),
            ThemesError::Io(error) => ("Io", Some(json!({ "kind": format!("{:?}", error.kind()) }))),
            ThemesError::Json(error) => (
                "Json",
                Some(json!({ "line": error.line(), "column": error.column() })),
            ),
            ThemesError::InvalidName { theme_name, reason } => (
                "InvalidName",
                Some(json!({ "theme_name": theme_name, "reason": reason })),
            ),
        };

        let mut s = serializer.serialize_struct("ThemesError", 3)?;
        s.serialize_field("type", type_)?;
        s.serialize_field("details", &details)?;
        s.serialize_field("message", &self.to_string())?;
        s.end()
    }
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Theme {
    pub name: String,
    pub author: Option<String>,
    pub colors: HashMap<String, String>,
}

fn get_themes_directory(app_handle: &tauri::AppHandle) -> Result<PathBuf, ThemesError> {
    let app_dir = app_handle.path().app_data_dir().map_err(std::io::Error::other)?;
    check_destination(&app_dir, "themes")?;
    let themes_dir = app_dir.join("themes");
    std::fs::create_dir_all(&themes_dir)?;
    Ok(themes_dir)
}

fn theme_path(directory: &Path, name: &str) -> Result<PathBuf, ThemesError> {
    validate_theme_name(name)?;
    let file = format!("{name}.json");
    check_destination(directory, &file)?;
    Ok(directory.join(file))
}

fn save_theme(directory: &Path, old_name: Option<&str>, theme: &Theme) -> Result<(), ThemesError> {
    let path = theme_path(directory, &theme.name)?;
    let mut old_path = None;
    if let Some(old) = old_name {
        let previous = theme_path(directory, old)?;
        if !previous.is_file() {
            return Err(ThemesError::NotFound(old.into()));
        }
        if old == theme.name || (path.is_file() && previous.canonicalize()? == path.canonicalize()?) {
            return crate::utils::files::write_json_atomic(&path, theme).map_err(Into::into);
        }
        old_path = Some(previous);
    }

    let mut tmp = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer_pretty(&mut tmp, theme)?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(&path).map_err(|e| {
        if e.error.kind() == std::io::ErrorKind::AlreadyExists {
            ThemesError::AlreadyExists(theme.name.clone())
        } else {
            ThemesError::Io(e.error)
        }
    })?;
    // Keep the previous theme until the new file is durable and visible.
    if let Some(previous) = old_path {
        std::fs::remove_file(previous)?;
    }
    Ok(())
}

#[tauri::command]
pub fn get_user_themes(app_handle: tauri::AppHandle) -> Result<Vec<Theme>, AppError> {
    let themes_dir = get_themes_directory(&app_handle)?;

    let mut themes = Vec::new();
    for entry in std::fs::read_dir(&themes_dir).map_err(ThemesError::Io)? {
        let path = entry.map_err(ThemesError::Io)?.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }

        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if theme_path(&themes_dir, stem).is_err() || !path.is_file() {
            continue;
        }
        let theme = std::fs::read_to_string(&path)
            .map_err(ThemesError::from)
            .and_then(|content| serde_json::from_str::<Theme>(&content).map_err(ThemesError::from));

        match theme {
            Ok(mut theme) => {
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    theme.name = stem.to_string();
                }
                themes.push(theme);
            }
            Err(error) => log::warn!("Skipping theme file {:?}: {}", path, error),
        }
    }

    Ok(themes)
}

#[tauri::command]
pub fn create_user_theme(app_handle: tauri::AppHandle, theme: Theme) -> Result<(), AppError> {
    save_theme(&get_themes_directory(&app_handle)?, None, &theme)?;
    Ok(())
}

#[tauri::command]
pub fn delete_user_theme(app_handle: tauri::AppHandle, theme_name: String) -> Result<(), AppError> {
    let theme_file_path = theme_path(&get_themes_directory(&app_handle)?, &theme_name)?;
    if !theme_file_path.exists() {
        return Err(ThemesError::NotFound(theme_name).into());
    }

    std::fs::remove_file(&theme_file_path).map_err(ThemesError::Io)?;

    Ok(())
}

#[tauri::command]
pub fn update_user_theme(
    app_handle: tauri::AppHandle,
    old_name: String,
    theme: Theme,
) -> Result<(), AppError> {
    save_theme(&get_themes_directory(&app_handle)?, Some(&old_name), &theme)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rename_collisions_preserve_both_themes_and_unrelated_tmp_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let mut theme = Theme {
            name: "A".into(),
            author: None,
            colors: HashMap::new(),
        };
        std::fs::write(root.join("A.json.tmp"), "keep").unwrap();
        save_theme(root, None, &theme).unwrap();
        theme.name = "B".into();
        save_theme(root, None, &theme).unwrap();
        assert!(matches!(
            save_theme(root, Some("A"), &theme),
            Err(ThemesError::AlreadyExists(_))
        ));
        assert!(root.join("A.json").is_file() && root.join("B.json").is_file());
        assert_eq!(std::fs::read(root.join("A.json.tmp")).unwrap(), b"keep");
        theme.name = "C".into();
        save_theme(root, Some("A"), &theme).unwrap();
        assert!(!root.join("A.json").exists() && root.join("C.json").is_file());
    }
}
