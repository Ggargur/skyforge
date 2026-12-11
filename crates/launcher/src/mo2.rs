//! Importing a Mod Organizer 2 profile.
//!
//! MO2 keeps, per instance, `ModOrganizer.ini`, a `mods/` folder with one
//! folder per mod, an `overwrite/` folder and `profiles/<name>/`. A profile
//! holds `modlist.txt` (one mod per line, highest priority first: `+Name`
//! enabled, `-Name` disabled, `*Name` unmanaged such as DLC; folders named
//! `..._separator` are separators), `plugins.txt` (`*Name.esp` active),
//! `loadorder.txt` (every plugin in order), and `settings.ini` with
//! `LocalSaves` and `LocalSettings`; local INIs and `saves/` sit next to
//! them. This follows MO2's documented behaviour; no MO2 code is used.

use std::fs;
use std::path::{Path, PathBuf};

use sky_loadorder::{parse_loadorder_txt, parse_plugins_txt};

use crate::config::{ModEntry, PluginEntry};
use crate::error::{Error, Result, io};
use crate::fsutil::{absolute, copy_dir, find_ignoring_case, validate_name};
use crate::home::Home;
use crate::instance::Instance;

/// The INI files a profile with local settings carries.
const INI_FILES: [&str; 3] = ["Skyrim.ini", "SkyrimPrefs.ini", "SkyrimCustom.ini"];

/// One line of `modlist.txt`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mo2Mod {
    /// The mod's folder name.
    pub name: String,
    /// `+` (enabled) or `-` (disabled).
    pub enabled: bool,
}

/// Parses `modlist.txt` into managed mods, lowest priority first (the file
/// lists the highest first). Unmanaged (`*`) entries and separators are
/// left out; comment and unknown lines are ignored.
pub fn parse_modlist(text: &str) -> Vec<Mo2Mod> {
    let mut out: Vec<Mo2Mod> = text
        .lines()
        .map(str::trim_end)
        .filter_map(|l| {
            let (enabled, name) = match l.split_at_checked(1)? {
                ("+", n) => (true, n),
                ("-", n) => (false, n),
                _ => return None,
            };
            let name = name.trim();
            (!name.is_empty() && !name.ends_with("_separator")).then(|| Mo2Mod {
                name: name.to_owned(),
                enabled,
            })
        })
        .collect();
    out.reverse();
    out
}

/// Reads `key` of `[section]` from an INI's text (section and key
/// case-insensitive). Keys of the same name in other sections, such as a
/// plugin's settings, are not taken.
fn ini_value<'a>(text: &'a str, section: &str, key: &str) -> Option<&'a str> {
    let mut inside = false;
    text.lines().find_map(|l| {
        let l = l.trim();
        if let Some(s) = l.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            inside = s.trim().eq_ignore_ascii_case(section);
            return None;
        }
        let (k, v) = l.split_once('=')?;
        (inside && k.trim().eq_ignore_ascii_case(key)).then(|| v.trim())
    })
}

fn ini_flag(text: &str, section: &str, key: &str) -> bool {
    ini_value(text, section, key).is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1")
}

/// A path value from `ModOrganizer.ini`: `@ByteArray(...)` unwrapped,
/// doubled backslashes undone, `%BASE_DIR%` replaced by `base`.
fn ini_path(value: &str, base: &Path) -> PathBuf {
    let v = value
        .strip_prefix("@ByteArray(")
        .and_then(|v| v.strip_suffix(')'))
        .unwrap_or(value)
        .replace("\\\\", "\\");
    match v.strip_prefix("%BASE_DIR%") {
        Some(rest) => base.join(rest.trim_start_matches(['/', '\\'])),
        None => PathBuf::from(v),
    }
}

/// How [`import_mo2`] behaves.
#[derive(Debug, Clone, Default)]
pub struct Mo2Options {
    /// Name of the new instance.
    pub name: String,
    /// The game's Data folder; default: `gamePath` from
    /// `ModOrganizer.ini` plus `Data`.
    pub game_data: Option<PathBuf>,
    /// Copy the mods and Overwrite into the instance instead of using
    /// MO2's folders in place.
    pub copy: bool,
}

/// What [`import_mo2`] did.
#[derive(Debug, Clone, Default)]
pub struct Mo2Report {
    /// Mods imported.
    pub mods: usize,
    /// Mods listed in `modlist.txt` whose folder is missing.
    pub missing_mods: Vec<String>,
    /// Plugins imported.
    pub plugins: usize,
    /// Local INIs copied.
    pub inis: usize,
    /// Saves copied.
    pub saves: usize,
}

/// Imports the MO2 profile in `profile_dir` (`<MO2>/profiles/<name>`) as
/// a new instance with one profile of the same name. Relative paths are
/// taken from the current folder; the instance stores them absolute.
pub fn import_mo2(
    home: &Home,
    profile_dir: &Path,
    opts: &Mo2Options,
) -> Result<(Instance, Mo2Report)> {
    // Made absolute first: `<MO2>` and the folders found from it are saved
    // in the instance, which reads relative paths against its own folder.
    let profile_dir = &absolute(profile_dir);
    let err = |m: String| Error::Mo2(m);
    let read = |p: &Path| fs::read_to_string(p).map_err(io(p));
    let modlist_path = profile_dir.join("modlist.txt");
    if !modlist_path.is_file() {
        return Err(err(format!("{} has no modlist.txt", profile_dir.display())));
    }
    let profile_name = profile_dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    validate_name(&profile_name)?;
    // `<MO2>/profiles/<name>`.
    let root = profile_dir
        .parent()
        .and_then(Path::parent)
        .ok_or_else(|| {
            err(format!(
                "{} is not in an MO2 instance",
                profile_dir.display()
            ))
        })?
        .to_path_buf();
    let mo2_ini = fs::read_to_string(root.join("ModOrganizer.ini")).unwrap_or_default();
    // A relative folder in the INI is relative to the MO2 instance.
    let base = ini_value(&mo2_ini, "Settings", "base_directory")
        .map_or_else(|| root.clone(), |v| root.join(ini_path(v, &root)));
    let dir_setting = |key: &str, default: &str| {
        ini_value(&mo2_ini, "Settings", key)
            .map_or_else(|| base.join(default), |v| base.join(ini_path(v, &base)))
    };
    let mods_dir = dir_setting("mod_directory", "mods");
    let overwrite_dir = dir_setting("overwrite_directory", "overwrite");
    let game_data = match &opts.game_data {
        Some(d) => absolute(d),
        None => ini_value(&mo2_ini, "General", "gamePath")
            .map(|v| ini_path(v, &root).join("Data"))
            .filter(|d| d.is_dir())
            .ok_or_else(|| {
                err(
                    "the game path in ModOrganizer.ini is missing or not on this machine; \
                     give the game's Data folder"
                        .into(),
                )
            })?,
    };

    let mut report = Mo2Report::default();
    let mut mods = Vec::new();
    for m in parse_modlist(&read(&modlist_path)?) {
        match find_ignoring_case(&mods_dir, &m.name) {
            Some(real) if mods_dir.join(&real).is_dir() => mods.push(ModEntry {
                name: real,
                enabled: m.enabled,
            }),
            _ => report.missing_mods.push(m.name),
        }
    }
    report.mods = mods.len();

    let plugins_txt = fs::read_to_string(profile_dir.join("plugins.txt")).unwrap_or_default();
    let active = parse_plugins_txt(&plugins_txt);
    let order = fs::read_to_string(profile_dir.join("loadorder.txt"))
        .map(|t| parse_loadorder_txt(&t))
        .unwrap_or_default();
    let mut plugins: Vec<PluginEntry> = Vec::new();
    let is_active = |n: &str| {
        active
            .iter()
            .any(|e| e.active && e.name.eq_ignore_ascii_case(n))
    };
    for n in order.iter().chain(active.iter().map(|e| &e.name)) {
        if !plugins.iter().any(|p| p.name.eq_ignore_ascii_case(n)) {
            plugins.push(PluginEntry {
                name: n.clone(),
                enabled: is_active(n),
            });
        }
    }
    report.plugins = plugins.len();

    let settings = fs::read_to_string(profile_dir.join("settings.ini")).unwrap_or_default();
    let local_saves = ini_flag(&settings, "General", "LocalSaves");
    let local_inis = ini_flag(&settings, "General", "LocalSettings");

    let mut instance = home.create(&opts.name, game_data)?;
    let built = (|| {
        if opts.copy {
            for m in &mods {
                copy_dir(&mods_dir.join(&m.name), &instance.mods_dir().join(&m.name))?;
            }
            if overwrite_dir.is_dir() {
                copy_dir(&overwrite_dir, &instance.overwrite_dir())?;
            }
        } else {
            let c = instance.config_mut();
            c.mods_dir = Some(mods_dir.clone());
            c.overwrite_dir = Some(overwrite_dir.clone());
        }
        let default = instance.config().default_profile.clone();
        if !default.eq_ignore_ascii_case(&profile_name) {
            instance.create_profile(&profile_name, None)?;
            let old = instance.profile(Some(&default))?;
            fs::remove_dir_all(old.dir()).map_err(io(old.dir()))?;
            instance
                .config_mut()
                .default_profile
                .clone_from(&profile_name);
        }
        instance.save()?;
        let mut profile = instance.profile(Some(&profile_name))?;
        {
            let c = profile.config_mut();
            c.mods = mods;
            c.plugins = plugins;
            c.local_saves = local_saves;
            c.local_inis = local_inis;
        }
        profile.save()?;
        if local_inis {
            let ini_dir = instance.ini_dir(&profile);
            for f in INI_FILES {
                if let Some(real) = find_ignoring_case(profile_dir, f) {
                    fs::create_dir_all(&ini_dir).map_err(io(&ini_dir))?;
                    let dst = ini_dir.join(f);
                    fs::copy(profile_dir.join(real), &dst).map_err(io(&dst))?;
                    report.inis += 1;
                }
            }
        }
        if local_saves && let Some(saves) = find_ignoring_case(profile_dir, "saves") {
            report.saves = copy_dir(&profile_dir.join(saves), &instance.saves_dir(&profile))?;
        }
        Ok(())
    })();
    if let Err(e) = built {
        let _ = home.delete(&opts.name);
        return Err(e);
    }
    Ok((Instance::open(instance.dir())?, report))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modlist_is_reversed_and_skips_unmanaged_and_separators() {
        let text = "# This file was automatically generated by Mod Organizer.\r\n\
                    +Top Mod\r\n-Disabled Mod\r\n*DLC: Dawnguard\r\n+Gameplay_separator\r\n+Bottom Mod\r\n\r\n";
        assert_eq!(
            parse_modlist(text),
            [
                Mo2Mod {
                    name: "Bottom Mod".into(),
                    enabled: true
                },
                Mo2Mod {
                    name: "Disabled Mod".into(),
                    enabled: false
                },
                Mo2Mod {
                    name: "Top Mod".into(),
                    enabled: true
                },
            ]
        );
    }

    #[test]
    fn ini_paths_unwrap_byte_arrays_and_base_dir() {
        let base = Path::new("/mo2");
        assert_eq!(
            ini_path("@ByteArray(C:\\\\Games\\\\Skyrim)", base),
            PathBuf::from("C:\\Games\\Skyrim")
        );
        assert_eq!(ini_path("%BASE_DIR%/mods", base), base.join("mods"));
        assert_eq!(
            ini_value("[General]\nLocalSaves = true\n", "general", "localsaves"),
            Some("true")
        );
        assert!(ini_flag(
            "[General]\nLocalSettings=true",
            "General",
            "LocalSettings"
        ));
        assert!(!ini_flag(
            "[General]\nLocalSettings=false",
            "General",
            "LocalSettings"
        ));
        // Outside any section, or in another one, the key is not taken.
        assert!(!ini_flag("LocalSettings=true", "General", "LocalSettings"));
        let ini = "[Plugins]\nmod_directory=elsewhere\n[Settings]\nmod_directory=here\n";
        assert_eq!(ini_value(ini, "Settings", "mod_directory"), Some("here"));
        assert_eq!(
            ini_value("[Plugins]\ngamePath=x\n", "General", "gamePath"),
            None
        );
    }
}
