//! The on-disk formats: `instance.toml` and `profile.toml`.
//!
//! Both are TOML with a top-level `format_version` integer. A file whose
//! version is newer than [`FORMAT_VERSION`] is refused with
//! [`Error::FutureVersion`] instead of being misread; unknown keys of a
//! known version are ignored. Files are written atomically. The format is
//! documented in `docs/launcher.md`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result, io};
use crate::fsutil::atomic_write;

/// The newest format version this launcher reads and the one it writes.
pub const FORMAT_VERSION: u32 = 1;

/// File name of an instance's settings, in the instance folder.
pub const INSTANCE_FILE: &str = "instance.toml";
/// File name of a profile's settings, in the profile folder.
pub const PROFILE_FILE: &str = "profile.toml";

fn version() -> u32 {
    FORMAT_VERSION
}

fn default_profile() -> String {
    crate::DEFAULT_PROFILE.to_owned()
}

/// `instance.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceConfig {
    /// Always [`FORMAT_VERSION`] when written.
    #[serde(default = "version")]
    pub format_version: u32,
    /// The game's `Data` folder (a Steam or GOG install). Only read.
    pub game_data: PathBuf,
    /// Profile used when none is named.
    #[serde(default = "default_profile")]
    pub default_profile: String,
    /// Mods folder; relative paths are relative to the instance folder.
    /// Default `mods`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mods_dir: Option<PathBuf>,
    /// Overwrite folder; relative paths are relative to the instance
    /// folder. Default `overwrite`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overwrite_dir: Option<PathBuf>,
    /// How `launch` starts Skyforge.
    #[serde(default)]
    pub launch: LaunchOptions,
}

impl InstanceConfig {
    /// A new instance's settings for `game_data`.
    pub fn new(game_data: impl Into<PathBuf>) -> Self {
        InstanceConfig {
            format_version: FORMAT_VERSION,
            game_data: game_data.into(),
            default_profile: default_profile(),
            mods_dir: None,
            overwrite_dir: None,
            launch: LaunchOptions::default(),
        }
    }
}

/// How an instance starts Skyforge.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchOptions {
    /// The program to run; default: `skyforge-viewer` next to the
    /// launcher (or the `SKYFORGE_VIEWER` environment variable).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executable: Option<PathBuf>,
    /// Flags and arguments passed after `--instance`/`--profile`, e.g.
    /// `["--worldspace", "Tamriel", "--no-lod"]`.
    #[serde(default)]
    pub args: Vec<String>,
    /// Environment variables set for the run.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// An environment variable written `KEY=VALUE`, as the CLI's `--env` and
/// the launcher window take it: the key is trimmed and must not be empty;
/// the value is kept as written (it may be empty).
pub fn parse_env(kv: &str) -> Option<(String, String)> {
    let (k, v) = kv.split_once('=')?;
    let k = k.trim();
    (!k.is_empty()).then(|| (k.to_owned(), v.to_owned()))
}

/// One mod in a profile's mod list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModEntry {
    /// Folder name in the mods folder.
    pub name: String,
    /// Whether its files are part of the merged view.
    #[serde(default)]
    pub enabled: bool,
}

/// One plugin in a profile's plugin list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginEntry {
    /// File name, e.g. `SkyUI_SE.esp`.
    pub name: String,
    /// Whether the game loads it.
    #[serde(default)]
    pub enabled: bool,
}

/// `profile.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileConfig {
    /// Always [`FORMAT_VERSION`] when written.
    #[serde(default = "version")]
    pub format_version: u32,
    /// Saves live in the profile folder instead of the instance's.
    #[serde(default)]
    pub local_saves: bool,
    /// INIs come from the profile folder instead of the instance's.
    #[serde(default)]
    pub local_inis: bool,
    /// Mods, lowest priority first: a later mod's files win.
    #[serde(default)]
    pub mods: Vec<ModEntry>,
    /// Plugins in load order (the official masters always load first).
    #[serde(default)]
    pub plugins: Vec<PluginEntry>,
}

impl Default for ProfileConfig {
    fn default() -> Self {
        ProfileConfig {
            format_version: FORMAT_VERSION,
            local_saves: false,
            local_inis: false,
            mods: Vec::new(),
            plugins: Vec::new(),
        }
    }
}

/// Reads a versioned TOML file.
pub fn load<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = std::fs::read(path).map_err(io(path))?;
    parse(path, &bytes)
}

/// Parses a versioned TOML file's bytes (`path` is for errors).
pub fn parse<T: DeserializeOwned>(path: &Path, bytes: &[u8]) -> Result<T> {
    let malformed = |message: String| Error::Malformed {
        path: path.to_path_buf(),
        message,
    };
    let text = std::str::from_utf8(bytes).map_err(|e| malformed(e.to_string()))?;
    let table: toml::Table = text
        .parse()
        .map_err(|e: toml::de::Error| malformed(e.to_string()))?;
    match table.get("format_version") {
        None => return Err(malformed("missing format_version".into())),
        Some(toml::Value::Integer(v)) if *v > i64::from(FORMAT_VERSION) => {
            return Err(Error::FutureVersion {
                path: path.to_path_buf(),
                found: *v,
                supported: FORMAT_VERSION,
            });
        }
        Some(toml::Value::Integer(v)) if *v < 1 => {
            return Err(malformed(format!("format_version {v} is not a version")));
        }
        Some(toml::Value::Integer(_)) => {}
        Some(_) => return Err(malformed("format_version is not an integer".into())),
    }
    table
        .try_into()
        .map_err(|e: toml::de::Error| malformed(e.to_string()))
}

/// Writes a TOML file atomically, stamped with [`FORMAT_VERSION`].
pub fn save<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let text = toml::to_string(value).map_err(|e| Error::Malformed {
        path: path.to_path_buf(),
        message: e.to_string(),
    })?;
    atomic_write(path, text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p() -> &'static Path {
        Path::new("x.toml")
    }

    #[test]
    fn instance_round_trips() {
        let mut c = InstanceConfig::new("/games/Skyrim/Data");
        c.launch.args = vec!["--no-lod".into()];
        c.launch.env.insert("RUST_LOG".into(), "info".into());
        let text = toml::to_string(&c).expect("ser");
        let back: InstanceConfig = parse(p(), text.as_bytes()).expect("parse");
        assert_eq!(back, c);
    }

    #[test]
    fn profile_round_trips_and_defaults_fill_gaps() {
        let c: ProfileConfig = parse(
            p(),
            b"format_version = 1\n[[mods]]\nname = \"A\"\nenabled = true\n[[mods]]\nname = \"B\"\n",
        )
        .expect("parse");
        assert_eq!(c.mods.len(), 2);
        assert!(c.mods[0].enabled && !c.mods[1].enabled);
        assert!(c.plugins.is_empty() && !c.local_saves);
        let text = toml::to_string(&c).expect("ser");
        assert_eq!(
            parse::<ProfileConfig>(p(), text.as_bytes()).expect("parse"),
            c
        );
    }

    #[test]
    fn future_versions_are_refused_cleanly() {
        let r = parse::<ProfileConfig>(p(), b"format_version = 2\nsomething_new = 1\n");
        assert!(matches!(
            r,
            Err(Error::FutureVersion {
                found: 2,
                supported: 1,
                ..
            })
        ));
    }

    #[test]
    fn malformed_files_are_errors_not_panics() {
        for bad in [
            &b"not toml at all ["[..],
            b"",
            b"format_version = \"1\"",
            b"format_version = 0",
            b"format_version = -5",
            b"format_version = 1\nmods = 3",
            b"format_version = 1\n[[mods]]\nenabled = true",
            b"\xff\xfe",
        ] {
            let r = parse::<ProfileConfig>(p(), bad);
            assert!(matches!(r, Err(Error::Malformed { .. })), "{bad:?}: {r:?}");
        }
        // An instance needs its game data path.
        let r = parse::<InstanceConfig>(p(), b"format_version = 1\n");
        assert!(matches!(r, Err(Error::Malformed { .. })));
    }

    #[test]
    fn unknown_keys_of_a_known_version_are_ignored() {
        let c: InstanceConfig = parse(
            p(),
            b"format_version = 1\ngame_data = \"D\"\nicon = \"x\"\n[launch]\nargs = []\nfuture = 1\n",
        )
        .expect("parse");
        assert_eq!(c.game_data, PathBuf::from("D"));
        assert_eq!(c.default_profile, "Default");
    }

    #[test]
    fn env_pairs_need_a_key_and_keep_their_value() {
        let kv = |k: &str, v: &str| Some((k.to_owned(), v.to_owned()));
        assert_eq!(parse_env("RUST_LOG=info"), kv("RUST_LOG", "info"));
        assert_eq!(parse_env(" A =b=c "), kv("A", "b=c "));
        assert_eq!(parse_env("EMPTY="), kv("EMPTY", ""));
        assert_eq!(parse_env("=v"), None);
        assert_eq!(parse_env("NOEQUALS"), None);
    }
}
