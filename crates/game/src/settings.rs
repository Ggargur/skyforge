//! The journal's settings and the player's own preferences file.
//!
//! A value is, in order: the command line's, the player's (the
//! preferences file), the ini text's, else the default. The file is the
//! port's own, `preferences.txt` in the folder the launcher already keeps
//! ([`sky_launcher::platform_dir`]): `key = value` lines, only the
//! values that differ from the ini's and the default's. It is read once, as
//! the game starts, and written by renaming a temporary file over it, with
//! the keys this run changed laid over what it holds then (another copy of
//! the game may have written). Every other line is kept: keys it does not
//! know, `#` lines. A file that cannot be read (too large, not text) is
//! never replaced, and changes a write failed on are tried again.
//!
//! The ini's names are those of the `SkyrimPrefs.ini` the game writes:
//! `[GamePlay] iDifficulty`, `[Controls] fMouseHeadingSensitivity` and
//! `bInvertYValues`, `[Interface] bGeneralSubtitles` and
//! `bDialogueSubtitles`, `[MAIN] bCrosshairEnabled`, `fHUDOpacity` and
//! `bSaveOnTravel`, `[AudioMenu] fAudioMasterVolume` and the pairs `uIDn`
//! (a sound category's form id) with `fValn` (its volume).
//! TODO(unverified): that `iDifficulty` counts from Novice.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::lod::ViewDistances;
use crate::view::FovSettings;

pub const FILE_NAME: &str = "preferences.txt";
/// A larger file is not read.
const MAX_FILE: u64 = 64 * 1024;

pub const DIFFICULTY: &str = "difficulty";
pub const INVERT_Y: &str = "invert_y";
pub const SENSITIVITY: &str = "look_sensitivity";
pub const SAVE_ON_TRAVEL: &str = "save_on_travel";
pub const BRIGHTNESS: &str = "brightness";
pub const HUD_OPACITY: &str = "hud_opacity";
pub const CROSSHAIR: &str = "crosshair";
pub const DIALOGUE_SUBTITLES: &str = "dialogue_subtitles";
pub const GENERAL_SUBTITLES: &str = "general_subtitles";
pub const MASTER_VOLUME: &str = "volume.master";
/// Before a sound category's editor id.
pub const VOLUME_PREFIX: &str = "volume.";

/// Key, ini section, ini key, default, lowest, highest.
const OPTIONS: [(&str, &str, &str, f32, f32, f32); 10] = [
    (DIFFICULTY, "GamePlay", "iDifficulty", 2.0, 0.0, 5.0),
    (INVERT_Y, "Controls", "bInvertYValues", 0.0, 0.0, 1.0),
    (
        SENSITIVITY,
        "Controls",
        "fMouseHeadingSensitivity",
        0.0125,
        0.0001,
        1.0,
    ),
    (SAVE_ON_TRAVEL, "MAIN", "bSaveOnTravel", 1.0, 0.0, 1.0),
    (BRIGHTNESS, "", "", 0.5, 0.0, 1.0),
    (HUD_OPACITY, "MAIN", "fHUDOpacity", 1.0, 0.0, 1.0),
    (CROSSHAIR, "MAIN", "bCrosshairEnabled", 1.0, 0.0, 1.0),
    // The port's subtitles are on unless something turns them off.
    (
        DIALOGUE_SUBTITLES,
        "Interface",
        "bDialogueSubtitles",
        1.0,
        0.0,
        1.0,
    ),
    (
        GENERAL_SUBTITLES,
        "Interface",
        "bGeneralSubtitles",
        1.0,
        0.0,
        1.0,
    ),
    (
        MASTER_VOLUME,
        "AudioMenu",
        "fAudioMasterVolume",
        1.0,
        0.0,
        1.0,
    ),
];

/// The values in an ini text's sections, by `section/key` in lower case.
pub(crate) fn ini_values(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut section = String::new();
    for line in text.lines() {
        let line = line.split(';').next().unwrap_or_default().trim();
        if let Some(s) = line.strip_prefix('[') {
            section = s.trim_end_matches(']').to_ascii_lowercase();
        } else if let Some((k, v)) = line.split_once('=') {
            let key = format!("{section}/{}", k.trim().to_ascii_lowercase());
            out.insert(key, v.trim().to_owned());
        }
    }
    out
}

fn number(text: &str, low: f32, high: f32) -> Option<f32> {
    let v = text.trim().parse::<f32>().ok()?;
    (low..=high).contains(&v).then_some(v)
}

/// The file's text, empty when there is none. None: it is there and could
/// not be read as ours, so it is not to be written over.
fn read_text(path: &Path) -> Option<String> {
    let mut bytes = Vec::new();
    let read = std::fs::File::open(path).and_then(|f| f.take(MAX_FILE + 1).read_to_end(&mut bytes));
    let why = match read {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(String::new()),
        Err(e) => e.to_string(),
        Ok(_) if bytes.len() as u64 > MAX_FILE => "it is too large".into(),
        Ok(_) => match String::from_utf8(bytes) {
            Ok(text) => return Some(text),
            Err(e) => e.to_string(),
        },
    };
    eprintln!("preferences: {}: {why}", path.display());
    None
}

/// The key and value of a line of the file; none of a `#` line.
fn entry(line: &str) -> Option<(&str, &str)> {
    let (k, v) = line
        .split_once('=')
        .filter(|_| !line.trim_start().starts_with('#'))?;
    Some((k.trim(), v.trim())).filter(|(k, _)| !k.is_empty())
}

/// `text` with `changes` made in place; every other line stays.
fn changed(text: &str, changes: &BTreeMap<String, Option<f32>>) -> String {
    let mut left = changes.clone();
    let mut out = String::new();
    for line in text.lines() {
        match entry(line).map(|(k, _)| k) {
            Some(key) if changes.contains_key(key) => {
                // A second line of the key goes.
                if let Some(Some(v)) = left.remove(key) {
                    out.push_str(&format!("{key} = {v}\n"));
                }
            }
            _ => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    for (key, value) in left {
        if let Some(v) = value {
            out.push_str(&format!("{key} = {v}\n"));
        }
    }
    out
}

/// The settings of a run.
#[derive(Debug, Default)]
pub struct Settings {
    path: Option<PathBuf>,
    ini: BTreeMap<String, String>,
    /// The ini's value or the default: what "reset to defaults" gives.
    base: BTreeMap<String, f32>,
    values: BTreeMap<String, f32>,
    /// How far things are drawn: the ini text's, until the viewer reads
    /// `SkyrimPrefs.ini` too.
    pub view: ViewDistances,
    /// The fields of view, read as [`Settings::view`] is.
    pub fov: FovSettings,
    /// The file's lines, with this run's changes.
    file: BTreeMap<String, String>,
    /// Changed and not written: a value, or `None` to forget the key.
    changes: BTreeMap<String, Option<f32>>,
}

impl Settings {
    /// From the ini text and the preferences file at `path` (none: nothing
    /// is read or written).
    pub fn load(path: Option<PathBuf>, ini_text: Option<&str>) -> Settings {
        let mut s = Settings {
            view: ini_text.map_or_else(ViewDistances::default, ViewDistances::from_ini),
            fov: ini_text.map_or_else(FovSettings::default, FovSettings::from_ini),
            ini: ini_text.map(ini_values).unwrap_or_default(),
            file: path
                .as_deref()
                .and_then(read_text)
                .unwrap_or_default()
                .lines()
                .filter_map(entry)
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect(),
            path,
            base: BTreeMap::new(),
            values: BTreeMap::new(),
            changes: BTreeMap::new(),
        };
        for (key, section, name, default, low, high) in OPTIONS {
            let ini = format!("{section}/{name}").to_ascii_lowercase();
            let base = s.ini.get(&ini).and_then(|v| match name.starts_with('b') {
                // A flag is on unless it is 0.
                true => number(v, f32::MIN, f32::MAX).map(|n| f32::from(u8::from(n != 0.0))),
                false => number(v, low, high),
            });
            s.add(key, base.unwrap_or(default), low, high);
        }
        s
    }

    fn add(&mut self, key: &str, base: f32, low: f32, high: f32) {
        self.base.insert(key.to_owned(), base);
        let player = self.file.get(key).and_then(|v| {
            let n = number(v, low, high);
            if n.is_none() {
                eprintln!("preferences: {key} = {v:?} is not from {low} to {high}");
            }
            n
        });
        self.values.insert(key.to_owned(), player.unwrap_or(base));
    }

    /// A sound category's volume (`editor_id`, `form`), `default` being
    /// its record's.
    pub fn add_volume(&mut self, editor_id: &str, form: u64, default: f32) {
        let key = format!("{VOLUME_PREFIX}{editor_id}");
        if self.base.contains_key(&key) {
            return;
        }
        let ini = (0..64)
            .find(|i| {
                let id = self.ini.get(&format!("audiomenu/uid{i}"));
                id.and_then(|v| v.parse().ok()) == Some(form)
            })
            .and_then(|i| self.ini.get(&format!("audiomenu/fval{i}")))
            .and_then(|v| number(v, 0.0, 1.0));
        let default = if (0.0..=1.0).contains(&default) {
            default
        } else {
            1.0
        };
        self.add(&key, ini.unwrap_or(default), 0.0, 1.0);
    }

    /// The command line's value: it stands for this run and is not kept.
    pub fn force(&mut self, key: &str, value: f32) {
        self.values.insert(key.to_owned(), value);
    }

    pub fn get(&self, key: &str) -> f32 {
        let default = || OPTIONS.iter().find(|o| o.0 == key).map(|o| o.3);
        let v = self.values.get(key).copied();
        v.or_else(default).unwrap_or(1.0)
    }

    /// Whether `key` is one [`Settings::listing`] names.
    pub fn is_option(key: &str) -> bool {
        OPTIONS.iter().any(|o| o.0 == key)
    }

    /// Every option and its value, a line each.
    pub fn listing(&self) -> String {
        (OPTIONS.iter())
            .map(|o| format!("{} {}\n", o.0, self.get(o.0)))
            .collect()
    }

    pub fn on(&self, key: &str) -> bool {
        self.get(key) >= 0.5
    }

    /// What "reset to defaults" gives.
    pub fn base(&self, key: &str) -> f32 {
        self.base.get(key).copied().unwrap_or_else(|| self.get(key))
    }

    /// The player's change. One back to the base forgets the key. False
    /// when nothing changed.
    pub fn set(&mut self, key: &str, value: f32) -> bool {
        let (low, high) = OPTIONS
            .iter()
            .find(|o| o.0 == key)
            .map_or((0.0, 1.0), |o| (o.4, o.5));
        if !value.is_finite() {
            return false;
        }
        let value = value.clamp(low, high);
        let kept = ((value - self.base(key)).abs() >= 1e-4).then_some(value);
        // Back to the base while the file still holds another (the
        // command line's stood over it): that too is to be forgotten.
        let forgets = kept.is_none() && self.file.contains_key(key);
        // A slider answers with a value a hair off the one it was given.
        if (value - self.get(key)).abs() < 1e-4 && !forgets {
            return false;
        }
        match kept {
            Some(v) => self.file.insert(key.to_owned(), v.to_string()),
            None => self.file.remove(key),
        };
        self.values
            .insert(key.to_owned(), kept.unwrap_or_else(|| self.base(key)));
        self.changes.insert(key.to_owned(), kept);
        true
    }

    /// Writes what changed. Nothing is written when nothing did.
    pub fn save(&mut self) {
        let Some(path) = self.path.as_deref() else {
            return;
        };
        if self.changes.is_empty() {
            return;
        }
        // What cannot be read or written keeps the changes for later.
        let Some(text) = read_text(path) else {
            return;
        };
        match write_file(path, &changed(&text, &self.changes)) {
            Ok(()) => self.changes.clear(),
            Err(e) => eprintln!("preferences: {} not written: {e}", path.display()),
        }
    }
}

impl Drop for Settings {
    fn drop(&mut self) {
        self.save();
    }
}

fn write_file(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let temp = path.with_extension(format!("tmp{}", std::process::id()));
    let mut file = std::fs::File::create(&temp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&temp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&temp);
    })
}
