//! The GUI's state logic, kept apart from drawing so it can be tested:
//! where a dragged row lands, filters, and the dialogs' drafts and their
//! checks. Everything that changes instances goes through the library.

use std::path::{Path, PathBuf};

use crate::config::InstanceConfig;
use crate::fsutil::{absolute, validate_name};

/// The index a row moved from `from` ends at when dropped in `slot`, the
/// gap before row `slot` (`slot == len` is after the last row).
pub fn moved_index(from: usize, slot: usize) -> usize {
    if slot > from { slot - 1 } else { slot }
}

/// The gap a drop over row `row` means: before it when the pointer is in
/// its upper half, after it otherwise.
pub fn drop_slot(row: usize, lower_half: bool) -> usize {
    row + usize::from(lower_half)
}

/// Whether a drop in `slot` moves the row at `from` at all.
pub fn drop_moves(from: usize, slot: usize) -> bool {
    slot != from && slot != from + 1
}

/// Where a plugin row dragged from `from` and dropped in `slot` goes in
/// the profile's list: before the first row at or after the gap that the
/// profile lists (`listed`), or at the end (`None`). `rows` are the plugin
/// view's rows in order.
pub fn plugin_anchor(
    rows: &[String],
    listed: impl Fn(&str) -> bool,
    from: usize,
    slot: usize,
) -> Option<&str> {
    rows.iter()
        .enumerate()
        .skip(slot)
        .filter(|(i, _)| *i != from)
        .map(|(_, n)| n.as_str())
        .find(|n| listed(n))
}

/// Whether `name` matches a filter: every word of `filter` appears in it,
/// ignoring case. An empty filter matches everything.
pub fn matches_filter(name: &str, filter: &str) -> bool {
    if filter.trim().is_empty() {
        return true;
    }
    let name = name.to_lowercase();
    filter
        .split_whitespace()
        .all(|w| name.contains(&w.to_lowercase()))
}

/// Checks a new instance, profile or mod name: valid on every platform,
/// and not `taken` (ignoring case), unless it is `current` (renaming to a
/// different case of the same name).
pub fn check_new_name(name: &str, taken: &[String], current: Option<&str>) -> Result<(), String> {
    validate_name(name).map_err(|e| e.to_string())?;
    let same = current.is_some_and(|c| c.eq_ignore_ascii_case(name));
    if !same && taken.iter().any(|t| t.eq_ignore_ascii_case(name)) {
        return Err(format!("{name:?} already exists"));
    }
    Ok(())
}

/// A typed folder or file path, trimmed and made absolute; `None` when
/// empty.
pub fn typed_path(text: &str) -> Option<PathBuf> {
    let t = text.trim();
    (!t.is_empty()).then(|| absolute(Path::new(t)))
}

/// The instance settings dialog's fields, as text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SettingsDraft {
    /// The game's Data folder.
    pub game_data: String,
    /// The profile used when none is named.
    pub default_profile: String,
    /// The program to launch; empty for the default.
    pub executable: String,
    /// Launch arguments, one per line.
    pub args: String,
    /// Environment variables, `KEY=VALUE` per line.
    pub env: String,
}

impl SettingsDraft {
    /// The draft for an instance's current settings.
    pub fn of(config: &InstanceConfig) -> Self {
        SettingsDraft {
            game_data: config.game_data.display().to_string(),
            default_profile: config.default_profile.clone(),
            executable: config
                .launch
                .executable
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            args: config.launch.args.join("\n"),
            env: config
                .launch
                .env
                .iter()
                .map(|(k, v)| format!("{k}={v}"))
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }

    /// Writes the draft into `config`, after checking it all: the Data
    /// folder is required, the default profile must be one of
    /// `profiles`, and every environment line must be `KEY=VALUE` (blank
    /// lines and `#` comments are skipped). Nothing is changed on error.
    /// Returns warnings that do not stop the save (a Data folder that is
    /// not there).
    pub fn apply(
        &self,
        config: &mut InstanceConfig,
        profiles: &[String],
    ) -> Result<Vec<String>, String> {
        let game_data = typed_path(&self.game_data).ok_or("the game's Data folder is required")?;
        let profile = self.default_profile.trim();
        let profile = profiles
            .iter()
            .find(|p| p.eq_ignore_ascii_case(profile))
            .ok_or_else(|| format!("no profile {profile:?}"))?;
        let mut env = std::collections::BTreeMap::new();
        for (n, line) in self.env.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            match crate::config::parse_env(line) {
                Some((k, v)) => {
                    env.insert(k, v);
                }
                None => {
                    return Err(format!(
                        "environment line {}: {line:?} is not KEY=VALUE",
                        n + 1
                    ));
                }
            }
        }
        let executable = {
            let t = self.executable.trim();
            // A bare program name is left to the PATH search.
            (!t.is_empty()).then(|| {
                let p = PathBuf::from(t);
                if p.components().count() == 1 {
                    p
                } else {
                    absolute(&p)
                }
            })
        };
        let mut warnings = Vec::new();
        if !game_data.is_dir() {
            warnings.push(format!("{} is not a folder", game_data.display()));
        }
        config.game_data = game_data;
        config.default_profile.clone_from(profile);
        config.launch.executable = executable;
        config.launch.args = self
            .args
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect();
        config.launch.env = env;
        Ok(warnings)
    }
}

/// What the instance list's dialog is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstanceDialog {
    /// A new instance: its name and the game's Data folder.
    Create { name: String, data: String },
    /// A copy of instance `from`.
    Clone { from: String, name: String },
    /// A new name for instance `from`.
    Rename { from: String, name: String },
    /// Confirms deleting instance `name`.
    Delete { name: String },
    /// The settings of instance `name`.
    Settings {
        name: String,
        draft: SettingsDraft,
        profiles: Vec<String>,
    },
}

impl InstanceDialog {
    /// Why the dialog cannot be confirmed yet, given the instances that
    /// exist; `None` when it can.
    pub fn problem(&self, instances: &[String]) -> Option<String> {
        match self {
            InstanceDialog::Create { name, data } => {
                check_new_name(name, instances, None).err().or_else(|| {
                    data.trim()
                        .is_empty()
                        .then(|| "choose the game's Data folder".to_owned())
                })
            }
            InstanceDialog::Clone { name, .. } => check_new_name(name, instances, None).err(),
            InstanceDialog::Rename { from, name } => {
                check_new_name(name, instances, Some(from)).err()
            }
            InstanceDialog::Delete { .. } => None,
            InstanceDialog::Settings {
                draft, profiles, ..
            } => {
                let mut scratch = InstanceConfig::new(PathBuf::new());
                draft.apply(&mut scratch, profiles).err()
            }
        }
    }
}

/// The install dialog's fields.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct InstallDraft {
    /// The folder or `.zip` to install.
    pub source: String,
    /// The mod's name; empty for the default (the folder or archive name).
    pub name: String,
    /// Replace an installed mod of the same name.
    pub replace: bool,
    /// Install a mod with a FOMOD installer as it is.
    pub ignore_fomod: bool,
    /// Enable it (and its plugins) in the current profile.
    pub enable: bool,
}

impl InstallDraft {
    /// A new draft: enabled in the current profile, as the CLI does.
    pub fn new() -> Self {
        InstallDraft {
            enable: true,
            ..Default::default()
        }
    }

    /// The mod name the install will use.
    pub fn mod_name(&self) -> String {
        let n = self.name.trim();
        if n.is_empty() {
            crate::install::default_name(Path::new(self.source.trim()))
        } else {
            n.to_owned()
        }
    }

    /// Why the install cannot start yet, given the installed mods; `None`
    /// when it can.
    pub fn problem(&self, installed: &[String]) -> Option<String> {
        if self.source.trim().is_empty() {
            return Some("choose a folder or a .zip archive".to_owned());
        }
        let taken: &[String] = if self.replace { &[] } else { installed };
        check_new_name(&self.mod_name(), taken, None)
            .err()
            .map(|e| {
                if self.replace {
                    e
                } else {
                    format!("{e}; tick Replace to overwrite it")
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reorder<T: Clone>(v: &[T], from: usize, slot: usize) -> Vec<T> {
        let mut v = v.to_vec();
        let x = v.remove(from);
        v.insert(moved_index(from, slot), x);
        v
    }

    #[test]
    fn a_dropped_row_lands_in_the_gap_it_was_dropped_in() {
        let v = ["a", "b", "c", "d"];
        // Down: into the gap before "d".
        assert_eq!(reorder(&v, 0, 3), ["b", "c", "a", "d"]);
        // Up: before "a".
        assert_eq!(reorder(&v, 2, 0), ["c", "a", "b", "d"]);
        // After the last row.
        assert_eq!(reorder(&v, 1, 4), ["a", "c", "d", "b"]);
        // Either gap around itself changes nothing.
        assert_eq!(reorder(&v, 1, 1), v);
        assert_eq!(reorder(&v, 1, 2), v);
        assert!(!drop_moves(1, 1) && !drop_moves(1, 2));
        assert!(drop_moves(1, 0) && drop_moves(1, 3));
        assert_eq!(drop_slot(2, false), 2);
        assert_eq!(drop_slot(2, true), 3);
    }

    #[test]
    fn a_dropped_plugin_goes_before_the_next_listed_one() {
        let rows: Vec<String> = ["Skyrim.esm", "A.esp", "B.esp", "Unlisted.esp", "C.esp"]
            .map(String::from)
            .to_vec();
        let listed = |n: &str| n.ends_with(".esp") && n != "Unlisted.esp";
        // Dropped above A: before A.
        assert_eq!(plugin_anchor(&rows, listed, 4, 1), Some("A.esp"));
        // Dropped above the official master: before the first listed row.
        assert_eq!(plugin_anchor(&rows, listed, 4, 0), Some("A.esp"));
        // Dropped above a row the profile does not list: the next listed one.
        assert_eq!(plugin_anchor(&rows, listed, 1, 3), Some("C.esp"));
        // Its own row does not count as the anchor.
        assert_eq!(plugin_anchor(&rows, listed, 2, 2), Some("C.esp"));
        // At the end.
        assert_eq!(plugin_anchor(&rows, listed, 1, 5), None);
    }

    #[test]
    fn filters_match_every_word_ignoring_case() {
        assert!(matches_filter("Unofficial Skyrim Patch", ""));
        assert!(matches_filter("Unofficial Skyrim Patch", "patch SKY"));
        assert!(!matches_filter("Unofficial Skyrim Patch", "patch oldrim"));
    }

    #[test]
    fn new_names_must_be_valid_and_free() {
        let taken = vec!["Main".to_owned(), "Survival".to_owned()];
        assert!(check_new_name("Other", &taken, None).is_ok());
        assert!(check_new_name("main", &taken, None).is_err());
        assert!(check_new_name("a/b", &taken, None).is_err());
        // Renaming Main to another case of itself is fine.
        assert!(check_new_name("MAIN", &taken, Some("Main")).is_ok());
        assert!(check_new_name("Survival", &taken, Some("Main")).is_err());
    }

    #[test]
    fn instance_dialogs_say_what_is_missing() {
        let taken = vec!["Main".to_owned()];
        let create = |name: &str, data: &str| InstanceDialog::Create {
            name: name.into(),
            data: data.into(),
        };
        assert!(create("", "/x").problem(&taken).is_some());
        assert!(create("Main", "/x").problem(&taken).is_some());
        assert_eq!(
            create("New", " ").problem(&taken).as_deref(),
            Some("choose the game's Data folder")
        );
        assert_eq!(create("New", "/x").problem(&taken), None);
        let rename = InstanceDialog::Rename {
            from: "Main".into(),
            name: "main".into(),
        };
        assert_eq!(rename.problem(&taken), None);
        assert_eq!(
            InstanceDialog::Delete {
                name: "Main".into()
            }
            .problem(&taken),
            None
        );
    }

    #[test]
    fn settings_round_trip_and_check_their_fields() {
        let t = tempfile::tempdir().expect("tmp");
        let data = t.path().join("Data");
        std::fs::create_dir_all(&data).expect("mkdir");
        let mut config = InstanceConfig::new(&data);
        config.launch.args = vec!["--worldspace".into(), "Tamriel".into()];
        config.launch.env.insert("RUST_LOG".into(), "info".into());
        let profiles = vec!["Default".to_owned(), "Survival".to_owned()];
        let mut draft = SettingsDraft::of(&config);
        assert_eq!(draft.args, "--worldspace\nTamriel");
        assert_eq!(draft.env, "RUST_LOG=info");
        assert_eq!(draft.executable, "");

        draft.default_profile = "survival".into();
        draft.args = "--no-lod\n\n  --fly  \n".into();
        draft.env = "# comment\nRUST_LOG=debug\nEMPTY=\n".into();
        draft.executable = "my-viewer".into();
        let warnings = draft.apply(&mut config, &profiles).expect("apply");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(config.default_profile, "Survival");
        assert_eq!(config.launch.args, ["--no-lod", "--fly"]);
        assert_eq!(
            config.launch.env.get("RUST_LOG").map(String::as_str),
            Some("debug")
        );
        assert_eq!(config.launch.env.get("EMPTY").map(String::as_str), Some(""));
        // A bare program name stays a name, for the PATH search.
        assert_eq!(config.launch.executable, Some(PathBuf::from("my-viewer")));

        let before = config.clone();
        for (field, bad) in [
            ("env", "NOEQUALS"),
            ("env", "=v"),
            ("profile", "Nope"),
            ("data", " "),
        ] {
            let mut d = SettingsDraft::of(&config);
            match field {
                "env" => d.env = bad.into(),
                "profile" => d.default_profile = bad.into(),
                _ => d.game_data = bad.into(),
            }
            assert!(d.apply(&mut config, &profiles).is_err(), "{field} {bad:?}");
            assert_eq!(config, before, "unchanged after an error");
        }

        let mut d = SettingsDraft::of(&config);
        d.game_data = t.path().join("Missing").display().to_string();
        d.executable = String::new();
        let warnings = d.apply(&mut config, &profiles).expect("apply");
        assert_eq!(warnings.len(), 1);
        assert_eq!(config.launch.executable, None);
    }

    #[test]
    fn installs_name_the_mod_and_refuse_clashes_unless_replacing() {
        let installed = vec!["Cool Mod".to_owned()];
        let mut d = InstallDraft::new();
        assert!(d.enable);
        assert!(d.problem(&installed).is_some());
        d.source = "/downloads/Cool Mod.zip".into();
        assert_eq!(d.mod_name(), "Cool Mod");
        assert!(d.problem(&installed).is_some_and(|p| p.contains("Replace")));
        d.replace = true;
        assert_eq!(d.problem(&installed), None);
        d.replace = false;
        d.name = "Other".into();
        assert_eq!(d.problem(&installed), None);
        d.name = String::new();
        // The name the install itself would pick: a folder keeps its
        // whole name, any file loses its extension.
        let t = tempfile::tempdir().expect("tmp");
        let folder = t.path().join("Folder.zip");
        std::fs::create_dir(&folder).expect("folder");
        d.source = folder.to_string_lossy().into_owned();
        assert_eq!(d.mod_name(), "Folder.zip");
        d.source = "/downloads/Packed.7z".into();
        assert_eq!(d.mod_name(), "Packed");
    }
}
