use std::{
    collections::HashMap,
    fs::{create_dir, read_to_string},
    io::Write,
    path::PathBuf,
};

use chrono::Utc;
use log::{debug, error, info, warn};
use tempfile::NamedTempFile;

use crate::profiles::types::{Profile, ProfileError};
use crate::utils::archive::check_destination;

use std::fs::read_dir;

pub struct ProfileManager {
    directory: PathBuf,
    profiles: HashMap<String, Profile>,
    active_profile_id: Option<String>,
}

impl ProfileManager {
    const DEFAULT_PROFILE_ID: &'static str = "default";
    const DEFAULT_PROFILE_NAME: &'static str = "Default";
    const DEFAULT_PROFILE_DESC: &'static str = "d3f4ult";

    pub fn new(directory: PathBuf) -> ProfileManager {
        Self {
            directory,
            profiles: HashMap::new(),
            active_profile_id: None,
        }
    }

    fn _create_default_profile(&mut self) -> Result<(), ProfileError> {
        let default_profile = Profile {
            id: String::from(Self::DEFAULT_PROFILE_ID),
            name: String::from(Self::DEFAULT_PROFILE_NAME),
            description: String::from(Self::DEFAULT_PROFILE_DESC),
            created_at: Utc::now().to_rfc3339(),
            active: false,
            enabled_mods: Vec::new(),
        };

        self._create_profile_json(&default_profile)?;
        self.profiles.insert(default_profile.id.clone(), default_profile);
        Ok(())
    }

    fn profile_path(&self, id: &str) -> Result<PathBuf, ProfileError> {
        if id.is_empty() || id.contains(['/', '\\']) {
            return Err(ProfileError::ProfileNotFound {
                profile_id: id.into(),
            });
        }
        let name = format!("{id}.json");
        check_destination(&self.directory, &name)?;
        Ok(self.directory.join(name))
    }

    fn _create_profile_json(&self, profile: &Profile) -> Result<(), ProfileError> {
        self.write_profile(profile, true)
    }

    pub fn save_profile(&self, profile: &Profile) -> Result<(), ProfileError> {
        self.write_profile(profile, false)
    }

    fn write_profile(&self, profile: &Profile, create: bool) -> Result<(), ProfileError> {
        let path = self.profile_path(&profile.id)?;
        let mut tmp = NamedTempFile::new_in(&self.directory)?;
        serde_json::to_writer_pretty(&mut tmp, profile).map_err(|source| ProfileError::SerializeFailed {
            profile_name: profile.name.clone(),
            source,
        })?;
        tmp.flush()?;
        tmp.as_file().sync_all()?;
        let saved = if create {
            tmp.persist_noclobber(path)
        } else {
            tmp.persist(path)
        };
        saved.map_err(|e| {
            if create && e.error.kind() == std::io::ErrorKind::AlreadyExists {
                ProfileError::ProfileAlreadyExists {
                    profile_name: profile.name.clone(),
                }
            } else {
                ProfileError::SaveFailed {
                    profile_name: profile.name.clone(),
                    source: e.error,
                }
            }
        })?;
        Ok(())
    }

    pub fn load_profiles(&mut self) -> Result<(), ProfileError> {
        if !self.directory.exists() {
            if let Err(source) = create_dir(&self.directory) {
                error!(
                    "Failed to create profiles directory {:?}: {}",
                    self.directory, source
                );
                return Err(ProfileError::ProfilesDirectoryNotFound {
                    path: self.directory.to_string_lossy().into_owned(),
                });
            };
        }

        if let Ok(entries) = read_dir(&self.directory) {
            entries
                .filter_map(Result::ok)
                .filter(|entry| {
                    if let Some(ext) = entry.path().extension() {
                        ext == "json"
                    } else {
                        false
                    }
                })
                .for_each(|profile_path| {
                    let path = profile_path.path();

                    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                        return;
                    };
                    if self.profile_path(stem).is_err() || !path.is_file() {
                        return;
                    }
                    debug!("Profile found {:?}", path);

                    if let Ok(data) = read_to_string(&path) {
                        match serde_json::from_str::<Profile>(&data) {
                            Ok(mut profile) => {
                                if profile.id != stem {
                                    warn!("Skipping profile with mismatched file name: {:?}", path);
                                    return;
                                }
                                info!("Loaded profile {}", profile.id);

                                profile.enabled_mods = profile
                                    .enabled_mods
                                    .into_iter()
                                    .map(|m| m.replace("\\", "/"))
                                    .collect();

                                if profile.active {
                                    self.active_profile_id = Some(profile.id.clone());
                                }

                                self.profiles.insert(profile.id.clone(), profile);
                            }
                            Err(error) => warn!("Failed to parse profile {:?}: {}", path, error),
                        }
                    }
                });
        }

        if self.profiles.get(Self::DEFAULT_PROFILE_ID).is_none() {
            warn!("Default profile not found. Creating a new.");
            if let Err(error) = self._create_default_profile() {
                error!("Failed to create default profile: {}", error);
            }
        }

        if self.active_profile_id.is_none() {
            if let Some(default_profile) = self.profiles.get_mut(Self::DEFAULT_PROFILE_ID) {
                warn!("No active profile found. Setting 'Default' as active.");

                self.active_profile_id = Some(default_profile.id.clone());
                default_profile.active = true;
            } else {
                error!("Default profile not found, cannot set it as active.");
            }
        }

        Ok(())
    }

    pub fn create_profile(
        &mut self,
        name: String,
        description: Option<String>,
        enabled_mods: Option<Vec<String>>,
        created_at: Option<String>,
        template_id: Option<String>,
    ) -> Result<(), ProfileError> {
        let desc = description.unwrap_or_default();
        let created = Some(created_at.unwrap_or_else(|| chrono::Utc::now().to_rfc3339()));
        let enabled_mods = enabled_mods.unwrap_or_default();

        let profile: Profile;

        if let Some(template_id) = template_id {
            if let Some(template_profile) = self.profiles.get(&template_id) {
                profile = Profile::new(name, desc, template_profile.enabled_mods.clone(), created);
            } else {
                warn!(
                    "Template profile with id '{}' not found. Creating profile without template.",
                    template_id
                );
                profile = Profile::new(name, desc, enabled_mods, created);
            }
        } else {
            profile = Profile::new(name, desc, enabled_mods, created);
        }

        self._create_profile_json(&profile)?;
        self.profiles.insert(profile.id.clone(), profile);
        Ok(())
    }

    pub fn delete_profile(&mut self, profile_id: String) -> Result<(), ProfileError> {
        if profile_id == Self::DEFAULT_PROFILE_ID {
            return Err(ProfileError::CannotDeleteDefault);
        }

        if (profile_id == self.active_profile_id.clone().unwrap_or_default()) && (self.profiles.len() > 1) {
            self.set_active_profile(Self::DEFAULT_PROFILE_ID.to_string())?;
        }

        let profile = self
            .profiles
            .get(&profile_id)
            .ok_or_else(|| ProfileError::ProfileNotFound {
                profile_id: profile_id.clone(),
            })?;

        let path = self.profile_path(&profile.id)?;

        if !path.exists() {
            error!(
                "Profile JSON file not found for profile '{}': {:?}",
                profile.name, path
            );
            return Err(ProfileError::ProfileNotFound { profile_id });
        }

        std::fs::remove_file(&path).map_err(|source| {
            error!("Failed to delete profile JSON '{}': {:?}", profile.name, source);
            ProfileError::DeleteFailed {
                profile_name: profile.name.clone(),
                source,
            }
        })?;

        self.profiles.remove(&profile_id);
        Ok(())
    }

    pub fn edit_profile(
        &mut self,
        profile_id: String,
        name: String,
        description: Option<String>,
    ) -> Result<(), ProfileError> {
        let mut profile =
            self.profiles
                .get(&profile_id)
                .cloned()
                .ok_or_else(|| ProfileError::ProfileNotFound {
                    profile_id: profile_id.clone(),
                })?;
        profile.name = name;
        profile.description = description.unwrap_or_default();
        self.save_profile(&profile)?;
        self.profiles.insert(profile_id, profile);
        Ok(())
    }

    pub fn get_profiles(&self) -> Vec<Profile> {
        self.profiles.values().cloned().collect()
    }

    pub fn get_active_profile(&mut self) -> Option<&mut Profile> {
        self.active_profile_id
            .as_ref()
            .and_then(|id| self.profiles.get_mut(id))
    }

    pub fn set_active_profile(&mut self, profile_id: String) -> Result<(), ProfileError> {
        if !self.profiles.contains_key(&profile_id) {
            return Err(ProfileError::ProfileNotFound { profile_id });
        }

        // Publish the selection only after every changed file has been saved.
        let mut saved = Vec::new();
        for original in self.profiles.values() {
            let active = original.id == profile_id;
            if original.active == active {
                continue;
            }
            let mut changed = original.clone();
            changed.active = active;
            if let Err(error) = self.save_profile(&changed) {
                for previous in saved {
                    if let Err(rollback) = self.save_profile(previous) {
                        error!("Failed to restore profile state: {rollback}");
                    }
                }
                return Err(error);
            }
            saved.push(original);
        }
        for profile in self.profiles.values_mut() {
            profile.active = profile.id == profile_id;
        }
        self.active_profile_id = Some(profile_id);
        Ok(())
    }

    pub fn save_active_profile(&mut self) -> Result<(), ProfileError> {
        if let Some(active_profile) = self.get_active_profile() {
            let profile_to_save = active_profile.clone();
            self.save_profile(&profile_to_save)?;
            Ok(())
        } else {
            error!("No active profile to save.");
            Err(ProfileError::NoActiveProfile)
        }
    }

    pub fn rename_mod_in_profiles(&mut self, mod_name: &str, new_name: &str) {
        let mut changed_profiles = Vec::new();
        for profile in self.profiles.values_mut() {
            if profile.enabled_mods.iter().any(|m| m == mod_name) {
                for name in profile.enabled_mods.iter_mut() {
                    if name == mod_name {
                        *name = new_name.to_string();
                    }
                }
                changed_profiles.push(profile.clone());
            }
        }
        for profile in changed_profiles {
            if let Err(e) = self.save_profile(&profile) {
                error!(
                    "Failed to save profile '{}' after renaming mod '{}': {}",
                    profile.name, mod_name, e
                );
            }
        }
    }

    pub fn clean_missing_mods(
        &mut self,
        profile_id: String,
        staging_dir: &PathBuf,
    ) -> Result<usize, ProfileError> {
        let mut profile =
            self.profiles
                .get(&profile_id)
                .cloned()
                .ok_or_else(|| ProfileError::ProfileNotFound {
                    profile_id: profile_id.clone(),
                })?;

        read_dir(staging_dir)?;

        let mut enabled_mods = Vec::new();
        for mod_name in &profile.enabled_mods {
            if staging_dir.join(mod_name).try_exists()? {
                enabled_mods.push(mod_name.clone());
            }
        }

        let removed = profile.enabled_mods.len() - enabled_mods.len();
        if removed > 0 {
            profile.enabled_mods = enabled_mods;
            self.save_profile(&profile)?;
            self.profiles.insert(profile_id, profile);
        }

        Ok(removed)
    }

    pub fn remove_mod_from_profiles(&mut self, mod_name: &str) {
        let mut changed_profiles = Vec::new();
        for profile in self.profiles.values_mut() {
            if profile.enabled_mods.iter().any(|m| m == mod_name) {
                profile.enabled_mods.retain(|m| m != mod_name);
                changed_profiles.push(profile.clone());
            }
        }
        for profile in changed_profiles {
            if let Err(e) = self.save_profile(&profile) {
                error!(
                    "Failed to save profile '{}' after removing mod '{}': {}",
                    profile.name, mod_name, e
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mismatched_profile_is_ignored_and_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let mut manager = ProfileManager::new(dir.path().into());
        let mut fixture = Profile::new("Copy".into(), String::new(), vec![], None);
        fixture.active = true;
        let original = serde_json::to_vec(&fixture).unwrap();
        let path = dir.path().join("backup.json");
        std::fs::write(&path, &original).unwrap();
        manager.load_profiles().unwrap();
        assert_eq!(manager.get_profiles().len(), 1);
        assert_eq!(manager.active_profile_id.as_deref(), Some("default"));
        assert_eq!(std::fs::read(path).unwrap(), original);
    }

    #[test]
    fn failed_profile_edit_and_switch_leave_memory_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let mut manager = ProfileManager::new(dir.path().into());
        manager.load_profiles().unwrap();
        manager
            .create_profile("New".into(), None, None, None, None)
            .unwrap();
        let id = manager
            .profiles
            .keys()
            .find(|id| *id != "default")
            .unwrap()
            .clone();
        let path = manager.profile_path(&id).unwrap();
        std::fs::remove_file(&path).unwrap();
        std::fs::create_dir(path).unwrap();
        assert!(manager.edit_profile(id.clone(), "Changed".into(), None).is_err());
        assert!(manager.set_active_profile(id.clone()).is_err());
        assert_eq!(manager.profiles[&id].name, "New");
        assert_eq!(manager.active_profile_id.as_deref(), Some("default"));
        assert!(manager.profiles["default"].active);
    }
}
