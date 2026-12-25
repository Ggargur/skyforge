//! What the journal shows ([`sky_ui::journal_menu`]): the quests from the
//! runtime's state and their `QUST` records, and the saves of the save
//! directory.
//!
//! A quest is listed when it has a name and a displayed objective,
//! running, completed or failed (TODO(unverified): whether a log entry
//! alone lists it). The
//! description is the latest log entry's `CNAM` text; the objectives are
//! those scripts displayed, with their completed and failed marks. The
//! objectives of running quests of type "Miscellaneous" (6, UESP "QUST")
//! go in their own group. Text tags are filled as in dialogue
//! ([`Runtime::expand_text_in`]).
//!
//! TODO(unverified): the original's order (here by type, then name), that
//! completed miscellaneous quests are not listed, and that a quest whose
//! latest entry has no text shows the one before.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, UNIX_EPOCH};

use sky_loadorder::GlobalFormId;
use sky_records::quest::Qust;
use sky_records::{Flst, FormRef, LString, RecordView};
use sky_runtime::{ObjectNames, QuestStatus, Runtime};
use sky_ui::{JournalControl, JournalHelp, JournalObjective, JournalQuest, JournalStat, SaveRow};
use sky_world::World;

use crate::controls::{ControlMap, GAMEPLAY};
use crate::help::with_key_names;
use crate::names::Names;

/// The `QUST` type of miscellaneous quests.
const MISCELLANEOUS: u32 = 6;
/// Saves listed at most (the newest).
const MAX_SAVES: usize = 1000;
/// A file larger than this is listed as damaged without being read.
const MAX_SAVE_BYTES: u64 = 64 << 20;

/// `HelpManualPC`, the form list of the help topics with a keyboard
/// (`HelpManualXBox` is the gamepad's).
const HELP_LIST: GlobalFormId = GlobalFormId(0x163);
/// Topics listed, and the length of one's text, at most (mods add to the
/// list): vanilla has 43 of under 2 KiB.
const MAX_TOPICS: usize = 256;
const MAX_TOPIC: usize = 8 * 1024;

/// The help topics: the messages of `HelpManualPC`, their title and text,
/// the input tags as the keys bound, sorted by title as the movie sorts.
pub fn help(world: &World<'_>, names: &Names, keys: &ControlMap) -> Vec<JournalHelp> {
    let order = world.load_order();
    let forms = world.with_record(HELP_LIST, |info, body| {
        let list = Flst::decode(body, info.localized).ok()?;
        let resolve = |f: &FormRef| f.resolve(order, info.plugin).ok();
        Some(list.forms.iter().filter_map(resolve).collect::<Vec<_>>())
    });
    let Some(Ok(Some(forms))) = forms else {
        return Vec::new();
    };
    let mut out: Vec<JournalHelp> = forms
        .into_iter()
        .take(MAX_TOPICS)
        .filter_map(|id| {
            let title = names.full(world, id)?;
            let mut text = names.description(world, id)?;
            let mut end = text.len().min(MAX_TOPIC);
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
            let text = with_key_names(&text, keys);
            Some(JournalHelp { title, text })
        })
        .collect();
    out.sort_by(|a, b| a.title.cmp(&b.title));
    out
}

/// The rows of the controls page: the gameplay events the file lets a key
/// or a mouse button be changed for, in its order, each with what is bound.
/// TODO(unverified): that the original lists these, in this order.
pub fn controls(keys: &ControlMap) -> Vec<JournalControl> {
    keys.context(GAMEPLAY)
        .iter()
        .filter(|b| b.remappable[0] || b.remappable[1])
        .map(|b| {
            let last = |c: &[Vec<u16>]| c.first().and_then(|c| c.last().copied());
            let (button, code) = match (last(&b.keyboard), last(&b.mouse)) {
                (Some(code), _) => (key_art(code), code),
                (None, Some(code)) => (mouse_art(code), code),
                (None, None) => (String::new(), 0xff),
            };
            JournalControl {
                event: b.event.clone(),
                button,
                code,
            }
        })
        .collect()
}

/// The name the movie's art of a key is exported under, by its DirectInput
/// scan code; empty for a key it has none for.
fn key_art(code: u16) -> String {
    const ROWS: [(u16, &str); 4] = [
        (0x02, "1234567890"),
        (0x10, "QWERTYUIOP"),
        (0x1e, "ASDFGHJKL"),
        (0x2c, "ZXCVBNM"),
    ];
    for (start, row) in ROWS {
        let at = code.checked_sub(start).map(usize::from);
        if let Some(c) = at.and_then(|i| row.chars().nth(i)) {
            return c.to_string();
        }
    }
    if (0x3b..=0x44).contains(&code) {
        return format!("F{}", code - 0x3a);
    }
    match code {
        0x01 => "Esc",
        0x0c => "Hyphen",
        0x0d => "Equal",
        0x0e => "Backspace",
        0x0f => "Tab",
        0x1a => "Bracketleft",
        0x1b => "Bracketright",
        0x1c => "Enter",
        0x1d => "L-Ctrl",
        0x27 => "Semicolon",
        0x28 => "Quotesingle",
        0x29 => "Tilde",
        0x2a => "L-Shift",
        0x2b => "Backslash",
        0x33 => "Comma",
        0x34 => "Period",
        0x35 => "Slash",
        0x36 => "R-Shift",
        0x37 => "NumPadMult",
        0x38 => "L-Alt",
        0x39 => "Space",
        0x3a => "CapsLock",
        0x46 => "ScrollLock",
        0x47 => "NumPad7",
        0x48 => "NumPad8",
        0x49 => "NumPad9",
        0x4a => "NumPadMinus",
        0x4b => "NumPad4",
        0x4c => "NumPad5",
        0x4d => "NumPad6",
        0x4e => "NumPadPlus",
        0x4f => "NumPad1",
        0x50 => "NumPad2",
        0x51 => "NumPad3",
        0x52 => "NumPad0",
        0x53 => "NumPadDec",
        0x57 => "F11",
        0x58 => "F12",
        0x9d => "R-Ctrl",
        0xb5 => "NumPadDivide",
        0xb8 => "R-Alt",
        0xc5 => "Pause",
        0xc7 => "Home",
        0xc8 => "Up",
        0xc9 => "PgUp",
        0xcb => "Left",
        0xcd => "Right",
        0xcf => "End",
        0xd0 => "Down",
        0xd1 => "PgDn",
        0xd2 => "Insert",
        0xd3 => "Delete",
        _ => "",
    }
    .into()
}

/// The same for a mouse button of `controlmap.txt` (8 and 9: the wheel).
fn mouse_art(code: u16) -> String {
    match code {
        0..=7 => format!("Mouse{}", code + 1),
        8 | 9 => "Wheel".into(),
        _ => String::new(),
    }
}

/// The stats page's lines ([`sky_runtime::stats::PAGE`]), counted by
/// `rt`. TODO(unverified): the favourite weapon, spell, school and shout
/// are not kept, and show blank.
pub fn stats(rt: &Runtime) -> Vec<JournalStat> {
    sky_runtime::stats::PAGE
        .iter()
        .zip(0u8..)
        .flat_map(|(names, category)| {
            names.iter().map(move |&name| JournalStat {
                name,
                value: (!name.starts_with("Favorite ")).then(|| rt.query_stat(name)),
                category,
            })
        })
        .collect()
}

/// The quests of the journal and the miscellaneous objectives.
pub fn quests(
    rt: &mut Runtime,
    world: &World<'_>,
    names: Option<&Names>,
) -> (Vec<JournalQuest>, Vec<JournalObjective>) {
    let mut quests = Vec::new();
    let mut misc = Vec::new();
    for (id, state) in rt.journal_quests() {
        let Some(record) = read(world, names, id, &state) else {
            continue;
        };
        // Which objectives the map can be asked for.
        let on_map: HashSet<u16> = record
            .objectives
            .iter()
            // A finished run listed beside the current one has no targets.
            .filter(|(_, flags, _)| state.running && !flags.completed && !flags.failed)
            .map(|&(index, ..)| index)
            .filter(|&index| !rt.objective_targets(id, index).is_empty())
            .collect();
        let mut expand = |text: &str| {
            rt.expand_text_in(text.trim(), Some(id), &mut |base, form| {
                let n = names?;
                Some(ObjectNames {
                    full: n.name_of(world, base, form)?,
                    short: n.short_of(world, base, form),
                })
            })
        };
        let completed = state.completed || state.failed;
        let objectives: Vec<_> = record
            .objectives
            .iter()
            .map(|(index, flags, text)| JournalObjective {
                quest: id.0,
                index: *index,
                on_map: on_map.contains(index),
                text: expand(text),
                // The movie marks a tracked objective before it looks
                // whether it is over.
                active: state.active && !flags.completed && !flags.failed,
                completed: flags.completed,
                failed: flags.failed,
            })
            .collect();
        if record.kind == MISCELLANEOUS {
            if state.running && !completed {
                misc.extend(objectives.into_iter().filter(|o| !o.completed && !o.failed));
            }
            continue;
        }
        let description = record.log.as_deref().map(&mut expand).unwrap_or_default();
        // A log entry alone does not list a quest: some start with one
        // never meant to be read ("Dwarven horse startup stage.").
        if record.name.is_empty() || objectives.is_empty() {
            continue;
        }
        quests.push(JournalQuest {
            id: id.0,
            name: expand(&record.name),
            kind: record.kind,
            completed,
            active: state.active,
            description,
            objectives,
        });
    }
    quests.sort_by(|a, b| (a.completed, a.kind, &a.name).cmp(&(b.completed, b.kind, &b.name)));
    (quests, misc)
}

/// What a quest's record says of its state.
struct Record {
    name: String,
    kind: u32,
    log: Option<String>,
    /// The displayed objectives, in the record's order.
    objectives: Vec<(u16, sky_runtime::quest::ObjectiveState, String)>,
}

fn read(
    world: &World<'_>,
    names: Option<&Names>,
    id: GlobalFormId,
    state: &QuestStatus,
) -> Option<Record> {
    world
        .with_record(id, |info, body| {
            if info.signature.0 != *b"QUST" {
                return None;
            }
            let q = Qust::decode(body, info.localized).ok()?;
            let text = |s: &LString<'_>| match s {
                LString::Inline(t) => Some(t.to_string()),
                LString::Id { id, table } => names?.table_text(info.plugin, *id, *table),
            };
            let entry = |&(stage, entry): &(u16, u16)| {
                let s = q.stages.iter().find(|s| s.index == stage)?;
                let e = s.log_entries.get(usize::from(entry))?;
                text(e.text.as_ref()?).filter(|t| !t.trim().is_empty())
            };
            // A save from before the log was kept: the first entry with
            // text of the highest stage done.
            let log = state.log.iter().rev().find_map(entry).or_else(|| {
                if !state.log.is_empty() {
                    return None;
                }
                state.stages_done.iter().rev().find_map(|&stage| {
                    let s = q.stages.iter().find(|s| s.index == stage)?;
                    let t = s.log_entries.iter().find_map(|e| e.text.as_ref())?;
                    text(t).filter(|t| !t.trim().is_empty())
                })
            });
            let objectives = q
                .objectives
                .iter()
                .filter_map(|o| {
                    let flags = *state.objectives.get(&o.index).filter(|f| f.displayed)?;
                    let t = o.text.as_ref().and_then(text)?;
                    Some((o.index, flags, t))
                })
                .collect();
            Some(Record {
                name: q.full.as_ref().and_then(text).unwrap_or_default(),
                kind: q.data.unwrap_or_default().quest_type,
                log,
                objectives,
            })
        })?
        .ok()?
}

/// A save file of the list.
#[derive(Debug, Clone)]
pub struct SaveEntry {
    pub path: PathBuf,
    pub row: SaveRow,
}

/// The number of a manual save's file, `save-<n>.skysave`.
fn number(path: &Path) -> Option<u32> {
    path.file_stem()?
        .to_str()?
        .strip_prefix("save-")?
        .parse()
        .ok()
}

/// The file the next new save goes to.
pub fn new_save_path(dir: &Path) -> PathBuf {
    let last = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| number(&e.ok()?.path()))
        .max()
        .unwrap_or(0);
    let file = |n: u32| dir.join(format!("save-{n}.skysave"));
    // After the last number there is, the first one free.
    last.checked_add(1)
        .map(file)
        .or_else(|| (1..=u32::MAX).map(file).find(|p| !p.exists()))
        .unwrap_or_else(|| file(last))
}

/// The saves in `dir`, the newest first (by the time written in them,
/// else the file's). Reads every file: for a worker.
pub fn list_saves(dir: &Path) -> Vec<SaveEntry> {
    let mut found: Vec<((u64, Duration), SaveEntry)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let path = e.ok()?.path();
            if path.extension()? != "skysave" {
                return None;
            }
            let meta = std::fs::metadata(&path).ok().filter(|m| m.is_file())?;
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .unwrap_or_default();
            Some((modified, path, meta.len()))
        })
        .map(|(modified, path, len)| {
            let info = (len <= MAX_SAVE_BYTES)
                .then(|| std::fs::read(&path).ok())
                .flatten()
                .and_then(|b| sky_save::read_info(&b).ok());
            let stem = path
                .file_stem()
                .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
            let number = number(&path);
            let (at, row) = match &info {
                Some(i) => (
                    if i.saved_at == 0 {
                        modified.as_secs()
                    } else {
                        i.saved_at
                    },
                    SaveRow {
                        text: line(&i.description, &i.name),
                        date: date(i.game_days),
                        number,
                        corrupt: false,
                        place: i
                            .place
                            .chars()
                            .filter(|c| !c.is_control())
                            .take(64)
                            .collect(),
                        level: i.level,
                    },
                ),
                None => (
                    modified.as_secs(),
                    SaveRow {
                        text: format!("{} (damaged)", name(&stem)),
                        date: String::new(),
                        number,
                        corrupt: true,
                        ..SaveRow::default()
                    },
                ),
            };
            // The files' times order saves of the same second.
            ((at, modified), SaveEntry { path, row })
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.path.cmp(&a.1.path)));
    found.truncate(MAX_SAVES);
    found.into_iter().map(|(_, e)| e).collect()
}

/// Reads the picture of the save at `path` on a worker, as PNG: None when
/// it has none that can be read.
pub fn read_picture(path: PathBuf) -> Receiver<Option<Vec<u8>>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let shot = std::fs::File::open(path)
            .ok()
            .and_then(|f| sky_save::read_info_from(f).ok())
            .and_then(|i| i.screenshot);
        let _ = tx.send(shot.and_then(|s| png_of(&s)));
    });
    rx
}

fn png_of(shot: &sky_save::Screenshot) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, shot.width, shot.height);
    e.set_color(png::ColorType::Rgb);
    let mut w = e.write_header().ok()?;
    w.write_image_data(&shot.rgb).ok()?;
    w.finish().ok()?;
    Some(out)
}

/// A save's line: what it is.
fn name(description: &str) -> String {
    let what = match description {
        "quicksave" => "Quicksave",
        "autosave" => "Autosave",
        d => d,
    };
    // The description is the file's: a hostile one is cut.
    // A leading `$` is the movie's translation key ("$[NEW SAVE]" drops
    // the row), and an empty line shows nothing.
    let line: String = what
        .chars()
        .filter(|c| !c.is_control())
        .skip_while(|&c| c == '$')
        .take(64)
        .collect();
    if line.trim().is_empty() {
        "Saved game".into()
    } else {
        line
    }
}

/// A save's line with its character's name, which the movie cuts at 20
/// characters: what it is comes first.
// TODO(unverified): how the original's line puts the two together.
fn line(description: &str, character: &str) -> String {
    let what = name(description);
    let who: String = character
        .chars()
        .filter(|c| !c.is_control())
        .take(sky_runtime::character::MAX_NAME)
        .collect();
    if who.trim().is_empty() {
        what
    } else {
        format!("{what} - {who}")
    }
}

/// The game's day and hour at a save.
fn date(game_days: f64) -> String {
    let days = if game_days.is_finite() {
        game_days.clamp(0.0, 1e9)
    } else {
        0.0
    };
    let minutes = (days.fract() * 24.0 * 60.0) as u32;
    format!(
        "Day {}, {:02}:{:02}",
        days as u64,
        minutes / 60,
        minutes % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_save_takes_no_file_there_is() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(new_save_path(dir.path()), dir.path().join("save-1.skysave"));
        let last = dir.path().join(format!("save-{}.skysave", u32::MAX));
        std::fs::write(&last, b"x").unwrap();
        std::fs::write(dir.path().join("save-1.skysave"), b"x").unwrap();
        assert_eq!(new_save_path(dir.path()), dir.path().join("save-2.skysave"));
    }

    #[test]
    fn a_save_line_says_what_it_is_and_when() {
        assert_eq!(name("quicksave"), "Quicksave");
        assert_eq!(name("Riverwood"), "Riverwood");
        assert_eq!(name("a\nb"), "ab");
        assert_eq!(name("$[NEW SAVE]"), "[NEW SAVE]");
        assert_eq!(name(""), "Saved game");
        // An older save, and one from before character creation.
        assert_eq!(line("quicksave", ""), "Quicksave");
        assert_eq!(line("quicksave", "Ashe"), "Quicksave - Ashe");
        assert_eq!(
            line("$x", &"a\n".repeat(40)),
            format!("x - {}", "a".repeat(26))
        );
        assert_eq!(name(&"x".repeat(500)).len(), 64);
        assert_eq!(date(3.5), "Day 3, 12:00");
        assert_eq!(date(f64::NAN), "Day 0, 00:00");
    }
}
