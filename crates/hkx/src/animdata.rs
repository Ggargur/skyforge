//! A behavior project's animation data: the text files of
//! `meshes/animationdata/` that list each clip generator's clip and the
//! clips' root motion.
//!
//! # Format
//!
//! Lines of text (CRLF or LF). The **project file**
//! (`animationdata/<project>.txt`) is:
//!
//! ```text
//! 1                         (unknown, 1 in every vanilla file)
//! <n>                       files of the project, then n paths
//! 1                         clip data follows (0: none)
//! <clip blocks>
//! ```
//!
//! A clip block is the clip generator's name, its clip id, playback
//! speed, crop start and crop end, a trigger count and that many
//! `event:time` triggers, then an empty line.
//!
//! The **motion file** (`animationdata/boundanims/anims_<project>.txt`)
//! is a list of blocks: a clip id, the clip's duration (seconds), a
//! count of root translations then `time x y z` lines, a count of root
//! rotations then `time x y z w` lines, an empty line.
//!
//! The **single file** (`meshes/animationdatasinglefile.txt`) holds every
//! project: a count of projects and their names (`ChickenProject.txt`),
//! then per project a line count and that many lines of its project
//! file, and, when that file has clip data, a line count and that many
//! lines of its motion file ([`single_file_project`]). The single file
//! lists all 429 vanilla projects; the archives keep separate files for
//! only some of them (none of the DLC creatures'), and those differ:
//! `defaultmale.txt` has 2 135 clips, the single file's section 2 520,
//! numbered otherwise. The single file is the one the community's
//! animation generators (FNIS, Nemesis) write for SSE, so it is the one
//! the game reads, and the one read here first.
//!
//! The layout is the one those tools document (their notes on
//! `animationdatasinglefile.txt`); it was checked on `defaultmale.txt`
//! (every clip id has a motion block) and on the vanilla single file
//! (every line of it read).

use std::collections::HashMap;

use crate::error::{HkxError, Result};

/// Upper bound on any count read from the text (lines, triggers, keys).
const MAX_COUNT: usize = 1 << 20;

/// One clip generator's entry.
#[derive(Debug, Clone, PartialEq)]
pub struct ClipInfo {
    /// The clip generator's name (as in the behavior graph).
    pub name: String,
    /// Key into the motion data.
    pub id: u32,
    pub playback_speed: f32,
    pub crop_start: f32,
    pub crop_end: f32,
    /// `(event, time)` pairs.
    pub triggers: Vec<(String, f32)>,
}

/// One clip's length and root motion.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Motion {
    pub duration: f32,
    /// `(time, translation)` of the root, in the actor's frame (`y`
    /// forward).
    pub translations: Vec<(f32, [f32; 3])>,
    /// `(time, rotation [x, y, z, w])` of the root.
    pub rotations: Vec<(f32, [f32; 4])>,
}

impl Motion {
    /// Average speed of the root over the clip (units per second).
    pub fn speed(&self) -> f32 {
        match self.translations.last() {
            Some((_, t)) if self.duration > 0.0 => {
                (t[0] * t[0] + t[1] * t[1]).sqrt() / self.duration
            }
            _ => 0.0,
        }
    }
}

/// The clip data of a project.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProjectClips {
    pub files: Vec<String>,
    pub clips: Vec<ClipInfo>,
}

impl ProjectClips {
    /// Clip generator name (lowercase) → index in [`ProjectClips::clips`].
    pub fn by_name(&self) -> HashMap<String, usize> {
        self.clips
            .iter()
            .enumerate()
            .map(|(i, c)| (c.name.to_ascii_lowercase(), i))
            .collect()
    }
}

struct Lines<'a> {
    it: std::iter::Peekable<std::str::Lines<'a>>,
    line: usize,
}

impl<'a> Lines<'a> {
    fn new(text: &'a str) -> Lines<'a> {
        Lines {
            it: text.lines().peekable(),
            line: 0,
        }
    }

    fn next(&mut self) -> Option<&'a str> {
        self.line += 1;
        self.it.next().map(str::trim)
    }

    fn need(&mut self, what: &str) -> Result<&'a str> {
        self.next().ok_or_else(|| {
            HkxError::Malformed(format!("animation data: no {what} at line {}", self.line))
        })
    }

    fn number<T: std::str::FromStr>(&mut self, what: &str) -> Result<T> {
        let s = self.need(what)?;
        s.parse().map_err(|_| {
            HkxError::Malformed(format!(
                "animation data: {what} {s:?} at line {}",
                self.line
            ))
        })
    }

    fn count(&mut self, what: &str) -> Result<usize> {
        let n: usize = self.number(what)?;
        if n > MAX_COUNT {
            return Err(HkxError::Malformed(format!("animation data: {n} {what}")));
        }
        Ok(n)
    }

    /// Skips empty lines; false at the end.
    fn more(&mut self) -> bool {
        while let Some(l) = self.it.peek() {
            if l.trim().is_empty() {
                self.next();
            } else {
                return true;
            }
        }
        false
    }
}

fn floats<const N: usize>(line: &str, what: &str) -> Result<[f32; N]> {
    let mut out = [0.0; N];
    let mut parts = line.split_ascii_whitespace();
    for o in &mut out {
        *o = parts
            .next()
            .and_then(|p| p.parse().ok())
            .ok_or_else(|| HkxError::Malformed(format!("animation data: {what} {line:?}")))?;
    }
    Ok(out)
}

/// Reads a project file (see the module docs).
pub fn parse_project(text: &str) -> Result<ProjectClips> {
    let mut l = Lines::new(text);
    let mut out = ProjectClips::default();
    l.need("header")?;
    let n = l.count("files")?;
    for _ in 0..n {
        out.files.push(l.need("file")?.to_owned());
    }
    let has_clips: u32 = l.number("clip flag")?;
    if has_clips == 0 {
        return Ok(out);
    }
    while l.more() {
        let name = l.need("clip name")?.to_owned();
        let id = l.number("clip id")?;
        let playback_speed = l.number("playback speed")?;
        let crop_start = l.number("crop start")?;
        let crop_end = l.number("crop end")?;
        let n = l.count("triggers")?;
        let mut triggers = Vec::with_capacity(n.min(64));
        for _ in 0..n {
            let t = l.need("trigger")?;
            // The event name may itself hold a colon: the time follows
            // the last one.
            let (event, time) = t
                .rsplit_once(':')
                .and_then(|(e, s)| Some((e, s.parse::<f32>().ok()?)))
                .ok_or_else(|| HkxError::Malformed(format!("animation data: trigger {t:?}")))?;
            triggers.push((event.to_owned(), time));
        }
        out.clips.push(ClipInfo {
            name,
            id,
            playback_speed,
            crop_start,
            crop_end,
            triggers,
        });
    }
    Ok(out)
}

/// Reads a motion file (see the module docs): clip id → motion.
pub fn parse_motion(text: &str) -> Result<HashMap<u32, Motion>> {
    let mut l = Lines::new(text);
    let mut out = HashMap::new();
    while l.more() {
        let id = l.number("clip id")?;
        let duration = l.number("duration")?;
        let n = l.count("translations")?;
        let mut translations = Vec::with_capacity(n.min(256));
        for _ in 0..n {
            let [t, x, y, z] = floats::<4>(l.need("translation")?, "translation")?;
            translations.push((t, [x, y, z]));
        }
        let n = l.count("rotations")?;
        let mut rotations = Vec::with_capacity(n.min(256));
        for _ in 0..n {
            let [t, x, y, z, w] = floats::<5>(l.need("rotation")?, "rotation")?;
            rotations.push((t, [x, y, z, w]));
        }
        out.insert(
            id,
            Motion {
                duration,
                translations,
                rotations,
            },
        );
    }
    Ok(out)
}

/// The project file and motion file of `project` (its file name, with
/// or without `.txt`, any case) in the single file `text` (see the module
/// docs); `None` when the single file does not list it.
pub fn single_file_project(
    text: &str,
    project: &str,
) -> Result<Option<(ProjectClips, HashMap<u32, Motion>)>> {
    let want = project.to_ascii_lowercase();
    let want = want.strip_suffix(".txt").unwrap_or(&want);
    let mut l = Lines::new(text);
    let n = l.count("projects")?;
    let mut index = None;
    for i in 0..n {
        let name = l.need("project name")?.to_ascii_lowercase();
        if name.strip_suffix(".txt").unwrap_or(&name) == want && index.is_none() {
            index = Some(i);
        }
    }
    let Some(index) = index else {
        return Ok(None);
    };
    // The lines of the next `count` block, joined.
    let block = |l: &mut Lines<'_>, what: &str, keep: bool| -> Result<Option<String>> {
        let count = l.count(what)?;
        let mut out = keep.then(String::new);
        for _ in 0..count {
            let line = l.need(what)?;
            if let Some(o) = &mut out {
                o.push_str(line);
                o.push('\n');
            }
        }
        Ok(out)
    };
    for i in 0..=index {
        let keep = i == index;
        let head = block(&mut l, "project lines", true)?.unwrap_or_default();
        // The motion block follows when the project has clip data. Only
        // the project wanted is parsed: one another tool wrote oddly does
        // not stop the rest loading.
        let has_clips = has_clips(&head)
            .ok_or_else(|| HkxError::Malformed("animation data: project lines".into()))?;
        let motion = if has_clips {
            block(&mut l, "motion lines", keep)?
        } else {
            None
        };
        if keep {
            let clips = parse_project(&head)?;
            let motion = match motion {
                Some(m) => parse_motion(&m)?,
                None => HashMap::new(),
            };
            return Ok(Some((clips, motion)));
        }
    }
    Ok(None)
}

/// Whether a project's lines (in the single file) say it has clip data:
/// the line after its file list.
fn has_clips(head: &str) -> Option<bool> {
    let mut lines = head.lines();
    lines.next()?;
    let files: usize = lines.next()?.trim().parse().ok()?;
    Some(lines.nth(files).is_some_and(|f| f.trim() != "0"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROJECT: &str = "1\r\n2\r\nBehaviors\\0_Master.hkx\r\nCharacters\\Man.hkx\r\n1\r\n\
        MT_Walk\r\n7\r\n1\r\n0\r\n0\r\n2\r\nFootLeft:0.2\r\nFootRight:0.766667\r\n\r\n\
        Weird\r\n8\r\n0.5\r\n0.1\r\n0.2\r\n1\r\nA:B:1.5\r\n\r\n";

    const MOTION: &str =
        "7\n1.2\n2\n0.6 0 40 0\n1.2 0 99 0\n1\n1.2 0 0 0 1\n\n8\n2\n1\n2 0 0 0\n1\n2 0 0 0 1\n";

    #[test]
    fn project_clips_parse() {
        let p = parse_project(PROJECT).unwrap();
        assert_eq!(p.files, ["Behaviors\\0_Master.hkx", "Characters\\Man.hkx"]);
        assert_eq!(p.clips.len(), 2);
        let w = &p.clips[0];
        assert_eq!(
            (w.name.as_str(), w.id, w.playback_speed),
            ("MT_Walk", 7, 1.0)
        );
        assert_eq!(w.triggers[1], ("FootRight".to_owned(), 0.766667));
        let x = &p.clips[1];
        assert_eq!((x.crop_start, x.crop_end), (0.1, 0.2));
        assert_eq!(x.triggers, [("A:B".to_owned(), 1.5)]);
        assert_eq!(p.by_name()["weird"], 1);
    }

    #[test]
    fn motion_parses_and_gives_a_speed() {
        let m = parse_motion(MOTION).unwrap();
        assert_eq!(m.len(), 2);
        let walk = &m[&7];
        assert_eq!(walk.duration, 1.2);
        assert_eq!(walk.translations[1], (1.2, [0.0, 99.0, 0.0]));
        assert!((walk.speed() - 82.5).abs() < 1e-4);
        assert_eq!(m[&8].speed(), 0.0);
    }

    /// Two projects: a trap without clip data (no motion block) and the
    /// walker of [`PROJECT`] and [`MOTION`].
    fn single() -> String {
        let lines = |t: &str| t.lines().count();
        let trap = "1\n1\nBehaviors\\Trap.hkx\n0\n";
        format!(
            "2\nTrapProject.txt\nWalkerProject.txt\n{}\n{trap}{}\n{}{}\n{}",
            lines(trap),
            lines(PROJECT),
            PROJECT.replace("\r\n", "\n"),
            lines(MOTION),
            MOTION
        )
    }

    #[test]
    fn the_single_file_gives_each_projects_sections() {
        let text = single();
        let (clips, motion) = single_file_project(&text, "walkerproject")
            .unwrap()
            .unwrap();
        assert_eq!(clips, parse_project(PROJECT).unwrap());
        assert_eq!(motion, parse_motion(MOTION).unwrap());
        let (trap, none) = single_file_project(&text, "TrapProject.txt")
            .unwrap()
            .unwrap();
        assert_eq!(trap.files, ["Behaviors\\Trap.hkx"]);
        assert!(trap.clips.is_empty() && none.is_empty());
        assert_eq!(single_file_project(&text, "other").unwrap(), None);
        // Cut short: an error, not a panic.
        assert!(single_file_project(&text[..text.len() - 40], "walkerproject").is_err());
    }

    /// A project another tool wrote oddly does not stop the ones after it
    /// loading: only the one wanted is parsed.
    #[test]
    fn a_malformed_project_before_the_one_wanted_is_skipped() {
        let lines = |t: &str| t.lines().count();
        // Clip data whose clip id is not a number.
        let odd = "1\n1\nBehaviors\\Odd.hkx\n1\nOdd\nx\n";
        assert!(parse_project(odd).is_err());
        let text = format!(
            "2\nOddProject.txt\nWalkerProject.txt\n{}\n{odd}0\n{}\n{}{}\n{}",
            lines(odd),
            lines(PROJECT),
            PROJECT.replace("\r\n", "\n"),
            lines(MOTION),
            MOTION
        );
        let (clips, _) = single_file_project(&text, "walkerproject")
            .unwrap()
            .unwrap();
        assert_eq!(clips, parse_project(PROJECT).unwrap());
        assert!(single_file_project(&text, "oddproject").is_err());
    }

    #[test]
    fn bad_text_fails_cleanly() {
        assert!(parse_project("").is_err());
        assert!(parse_project("1\n99999999999\n").is_err());
        assert!(parse_project("1\n0\n1\nA\nx\n").is_err());
        assert!(parse_motion("7\n1\n1\n0 0\n").is_err());
        assert!(parse_project("1\n0\n0\n").unwrap().clips.is_empty());
    }
}
