//! An instance and its profiles.

use std::fs;
use std::path::{Path, PathBuf};

use crate::config::{
    self, FORMAT_VERSION, INSTANCE_FILE, InstanceConfig, ModEntry, PROFILE_FILE, PluginEntry,
    ProfileConfig,
};
use crate::error::{Error, Result, io};
use crate::fsutil::{absolute, copy_dir, find_ignoring_case, subdirs, validate_name};

/// One isolated setup: the game's Data folder, a mods folder, an
/// Overwrite folder, profiles, saves and INIs, and how to launch it.
///
/// Layout of the instance folder:
///
/// ```text
/// instance.toml
/// mods/<mod>/...            (unless mods_dir points elsewhere)
/// overwrite/
/// profiles/<profile>/profile.toml
/// profiles/<profile>/saves/ (local saves)
/// profiles/<profile>/ini/   (local INIs)
/// saves/
/// ini/
/// ```
#[derive(Debug, Clone)]
pub struct Instance {
    dir: PathBuf,
    name: String,
    config: InstanceConfig,
}

impl Instance {
    /// Writes a new instance into the (new) folder `dir`.
    pub(crate) fn init(dir: &Path, game_data: PathBuf) -> Result<()> {
        let config = InstanceConfig::new(game_data);
        for sub in ["mods", "overwrite", "profiles", "saves", "ini"] {
            let p = dir.join(sub);
            fs::create_dir_all(&p).map_err(io(&p))?;
        }
        config::save(&dir.join(INSTANCE_FILE), &config)?;
        let profile = dir.join("profiles").join(&config.default_profile);
        config::save(&profile.join(PROFILE_FILE), &ProfileConfig::default())
    }

    /// Opens the instance in folder `dir` (made absolute, so the paths it
    /// hands out work from any current folder).
    pub fn open(dir: impl AsRef<Path>) -> Result<Self> {
        let dir = absolute(dir.as_ref());
        let config: InstanceConfig = config::load(&dir.join(INSTANCE_FILE))?;
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        Ok(Instance { dir, name, config })
    }

    /// The instance's name (its folder name).
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The instance folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Its settings.
    pub fn config(&self) -> &InstanceConfig {
        &self.config
    }

    /// Its settings, to change and [`save`](Self::save).
    pub fn config_mut(&mut self) -> &mut InstanceConfig {
        &mut self.config
    }

    /// Writes `instance.toml`.
    pub fn save(&mut self) -> Result<()> {
        self.config.format_version = FORMAT_VERSION;
        config::save(&self.dir.join(INSTANCE_FILE), &self.config)
    }

    fn under(&self, p: Option<&PathBuf>, default: &str) -> PathBuf {
        match p {
            Some(p) if p.is_absolute() => p.clone(),
            Some(p) => self.dir.join(p),
            None => self.dir.join(default),
        }
    }

    /// The game's Data folder.
    pub fn game_data(&self) -> &Path {
        &self.config.game_data
    }

    /// The mods folder: one subfolder per installed mod.
    pub fn mods_dir(&self) -> PathBuf {
        self.under(self.config.mods_dir.as_ref(), "mods")
    }

    /// The Overwrite folder, above every mod.
    pub fn overwrite_dir(&self) -> PathBuf {
        self.under(self.config.overwrite_dir.as_ref(), "overwrite")
    }

    /// Where the launcher keeps the logs of runs: `logs/` in the
    /// instance folder.
    pub fn logs_dir(&self) -> PathBuf {
        self.dir.join("logs")
    }

    fn profiles_dir(&self) -> PathBuf {
        self.dir.join("profiles")
    }

    /// Installed mods (subfolders of the mods folder), sorted by name.
    pub fn installed_mods(&self) -> Result<Vec<String>> {
        subdirs(&self.mods_dir())
    }

    /// Profile names, sorted.
    pub fn profiles(&self) -> Result<Vec<String>> {
        subdirs(&self.profiles_dir())
    }

    /// Opens profile `name`, or the default profile.
    pub fn profile(&self, name: Option<&str>) -> Result<Profile> {
        let name = name.unwrap_or(&self.config.default_profile);
        validate_name(name)?;
        let real = find_ignoring_case(&self.profiles_dir(), name)
            .ok_or_else(|| Error::NoProfile(name.to_owned()))?;
        Profile::open(self.profiles_dir().join(real))
    }

    /// Creates profile `name`, empty or as a copy of profile `from` (its
    /// settings, local saves and INIs).
    pub fn create_profile(&self, name: &str, from: Option<&str>) -> Result<Profile> {
        validate_name(name)?;
        if find_ignoring_case(&self.profiles_dir(), name).is_some() {
            return Err(Error::ProfileExists(name.to_owned()));
        }
        let dir = self.profiles_dir().join(name);
        match from {
            Some(from) => {
                let src = self.profile(Some(from))?;
                copy_dir(src.dir(), &dir)?;
            }
            None => config::save(&dir.join(PROFILE_FILE), &ProfileConfig::default())?,
        }
        Profile::open(dir)
    }

    /// Where the game keeps saves for `profile`: the profile's own
    /// `saves/` with local saves, else the instance's.
    pub fn saves_dir(&self, profile: &Profile) -> PathBuf {
        if profile.config.local_saves {
            profile.dir.join("saves")
        } else {
            self.dir.join("saves")
        }
    }

    /// Where the game reads INIs for `profile`: the profile's own `ini/`
    /// with local INIs, else the instance's.
    pub fn ini_dir(&self, profile: &Profile) -> PathBuf {
        if profile.config.local_inis {
            profile.dir.join("ini")
        } else {
            self.dir.join("ini")
        }
    }
}

/// A profile: which mods are enabled and in what priority, which plugins
/// load and in what order, and whether saves and INIs are its own.
#[derive(Debug, Clone)]
pub struct Profile {
    dir: PathBuf,
    name: String,
    config: ProfileConfig,
}

impl Profile {
    /// Opens the profile in folder `dir`.
    pub fn open(dir: impl AsRef<Path>) -> Result<Self> {
        let dir = dir.as_ref().to_path_buf();
        let config = config::load(&dir.join(PROFILE_FILE))?;
        let name = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        Ok(Profile { dir, name, config })
    }

    /// The profile's name (its folder name).
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The profile folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Its settings.
    pub fn config(&self) -> &ProfileConfig {
        &self.config
    }

    /// Its settings, to change and [`save`](Self::save).
    pub fn config_mut(&mut self) -> &mut ProfileConfig {
        &mut self.config
    }

    /// Writes `profile.toml`.
    pub fn save(&mut self) -> Result<()> {
        self.config.format_version = FORMAT_VERSION;
        config::save(&self.dir.join(PROFILE_FILE), &self.config)
    }

    /// The mod list (lowest priority first) after [`sync_mods`]
    /// with `installed`: what the profile means for these folders.
    ///
    /// [`sync_mods`]: Self::sync_mods
    pub fn mods(&self, installed: &[String]) -> Vec<ModEntry> {
        let mut p = self.clone();
        p.sync_mods(installed);
        p.config.mods
    }

    /// Makes the mod list match the installed folders: mods that are gone
    /// are dropped, new folders are added disabled at the top priority (in
    /// name order). Names match ignoring case; the folder's case is kept.
    pub fn sync_mods(&mut self, installed: &[String]) {
        let mods = &mut self.config.mods;
        let mut seen = Vec::new();
        mods.retain_mut(|m| {
            let Some(real) = installed.iter().find(|i| i.eq_ignore_ascii_case(&m.name)) else {
                return false;
            };
            if seen.iter().any(|s: &String| s.eq_ignore_ascii_case(real)) {
                return false;
            }
            seen.push(real.clone());
            m.name.clone_from(real);
            true
        });
        for i in installed {
            if !seen.iter().any(|s| s.eq_ignore_ascii_case(i)) {
                mods.push(ModEntry {
                    name: i.clone(),
                    enabled: false,
                });
            }
        }
    }

    fn mod_index(&self, name: &str) -> Result<usize> {
        self.config
            .mods
            .iter()
            .position(|m| m.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| Error::NoMod(name.to_owned()))
    }

    /// Enables or disables mod `name`.
    pub fn set_mod_enabled(&mut self, name: &str, enabled: bool) -> Result<()> {
        let i = self.mod_index(name)?;
        self.config.mods[i].enabled = enabled;
        Ok(())
    }

    /// Moves mod `name` to `priority` (0 is lowest; past the end is the
    /// top).
    pub fn move_mod(&mut self, name: &str, priority: usize) -> Result<()> {
        let i = self.mod_index(name)?;
        let m = self.config.mods.remove(i);
        let at = priority.min(self.config.mods.len());
        self.config.mods.insert(at, m);
        Ok(())
    }

    /// Adds mod `name` at the top priority, or updates its flag if listed.
    pub fn add_mod(&mut self, name: &str, enabled: bool) {
        match self.mod_index(name) {
            Ok(i) => self.config.mods[i].enabled = enabled,
            Err(_) => self.config.mods.push(ModEntry {
                name: name.to_owned(),
                enabled,
            }),
        }
    }

    fn plugin_index(&self, name: &str) -> Option<usize> {
        self.config
            .plugins
            .iter()
            .position(|p| p.name.eq_ignore_ascii_case(name))
    }

    /// Enables or disables plugin `name`, adding it at the end of the load
    /// order if it is not listed.
    pub fn set_plugin_enabled(&mut self, name: &str, enabled: bool) {
        match self.plugin_index(name) {
            Some(i) => self.config.plugins[i].enabled = enabled,
            None => self.config.plugins.push(PluginEntry {
                name: name.to_owned(),
                enabled,
            }),
        }
    }

    /// Moves plugin `name` just before plugin `before` in the profile's
    /// list, or to the end when `before` is `None` or not listed. A plugin
    /// the profile does not list yet is added, disabled. Dropping a plugin
    /// in a list view maps to this.
    pub fn place_plugin(&mut self, name: &str, before: Option<&str>) {
        if before.is_some_and(|b| b.eq_ignore_ascii_case(name)) {
            return;
        }
        let entry = match self.plugin_index(name) {
            Some(i) => self.config.plugins.remove(i),
            None => PluginEntry {
                name: name.to_owned(),
                enabled: false,
            },
        };
        let at = before
            .and_then(|b| self.plugin_index(b))
            .unwrap_or(self.config.plugins.len());
        self.config.plugins.insert(at, entry);
    }

    /// Moves plugin `name` to `position` in the profile's list (0 is
    /// first; past the end is last).
    pub fn move_plugin(&mut self, name: &str, position: usize) -> Result<()> {
        let i = self
            .plugin_index(name)
            .ok_or_else(|| Error::NoPlugin(name.to_owned()))?;
        let p = self.config.plugins.remove(i);
        let at = position.min(self.config.plugins.len());
        self.config.plugins.insert(at, p);
        Ok(())
    }
}
