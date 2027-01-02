//! The playtest recorder (issue #657): the last minutes of play, kept in
//! memory, and the report written from them.
//!
//! It keeps each frame's [`Input`], time step and view, a few lines of what
//! happened, and a base save about every two minutes. A report is a folder
//! (docs/testing.md, "Playtest reports"): `base.skysave`, `start.txt` (what
//! the save does not hold), `input.txt` from that save on, `trace.txt`,
//! `options.txt`, `words.txt` and `picture.png`. Nothing leaves the machine.
//!
//! The session fills it (`session/recording.rs`); no save holds any of it,
//! and a load begins it anew.

use std::collections::{BTreeSet, VecDeque};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::Duration;

use winit::keyboard::KeyCode;

use crate::controls::{key_of_scan, scan_code};
use crate::session::{Input, Key, Pointer, PointerButton};

/// The key that writes a report. The original's controls name F5, F9, F12
/// and Print Screen (UESP "Skyrim:Controls"), the viewer's own are F1 to F8.
pub const REPORT_KEY: KeyCode = KeyCode::F10;

/// Seconds of play between two base saves.
const BASE_EVERY: f64 = 120.0;
/// A base save holds the frame for some tens of ms, so one that is due
/// waits for a moment it goes unnoticed: the player has done nothing for
/// this long, or has just arrived somewhere.
const QUIET: f64 = 1.0;
/// Seconds after the last base when it no longer waits for the player to
/// stand still (a fight it still waits out).
const BASE_LATEST: f64 = 900.0;
/// The folder, inside a report's, of the play before the last death.
const DEATH: &str = "death";
/// The oldest base kept is the last one at least this old, seconds.
const KEEP: f64 = 180.0;
/// The most the recording holds; the oldest frames go first.
const MAX_BYTES: usize = 64 << 20;
/// Automatically named reports kept.
const REPORTS_KEPT: usize = 20;
/// Slowest frames the trace names.
const SLOW: usize = 20;
/// How long the writer waits for the picture.
const PICTURE_WAIT: Duration = Duration::from_secs(10);
/// The files of a report: only these are removed with an old one.
const FILES: [&str; 7] = [
    "base.skysave",
    "start.txt",
    "input.txt",
    "trace.txt",
    "options.txt",
    "words.txt",
    "picture.png",
];

/// The parts of a frame in milliseconds ([`crate::frame_parts`]).
pub type Parts = [f32; crate::frame_parts::COLUMNS];

/// One frame as it was played.
#[derive(Debug, Clone)]
pub struct Frame {
    pub dt: f32,
    /// Ticked without a picture ([`crate::session::Session::step_hidden`]).
    pub hidden: bool,
    /// A loading screen or a trip had the player waiting: how long that
    /// takes differs from run to run, and a replay is to know.
    pub waiting: bool,
    pub input: Input,
    /// Console lines run from outside the keys since the frame before (a
    /// socket's, a test's): what is typed in the window is in `input`.
    pub console: Vec<String>,
    /// The eye after the frame: x, y, z, yaw, pitch.
    pub view: [f32; 5],
    pub parts: Option<Parts>,
}

impl Frame {
    fn bytes(&self) -> usize {
        let i = &self.input;
        size_of::<Frame>()
            + i.pointer.len() * size_of::<Pointer>()
            + i.keys.len() * size_of::<Key>()
            + i.actions.len() * 16
            + i.acts.len() * 16
            + self.console.iter().map(|l| l.len()).sum::<usize>()
    }
}

#[derive(Debug, Clone)]
struct Base {
    /// The first frame to play over the save.
    at: u64,
    time: f64,
    /// What is held down and how the player looks on: not in a save.
    start: String,
    /// Filled by the thread that encodes it.
    save: Arc<OnceLock<Vec<u8>>>,
}

#[derive(Debug, Default)]
pub struct Recorder {
    /// The start-up options and the version, a line each.
    pub options: String,
    frames: VecDeque<Frame>,
    /// The number of `frames[0]`.
    first: u64,
    bases: VecDeque<Base>,
    /// What happened, with the number of the frame it did in.
    events: VecDeque<(u64, String)>,
    /// Seconds recorded since it began.
    time: f64,
    /// Of `frames` and `events`.
    bytes: usize,
    /// Console lines for the next frame.
    console: Vec<String>,
    /// The keys and buttons down, for [`Recorder::wants_base`].
    held: BTreeSet<String>,
    /// When the next base may be tried.
    base_after: f64,
    /// When the player last did something.
    active: f64,
    writers: Vec<JoinHandle<()>>,
    /// The play up to the load after the last death.
    death: Option<Arc<Recorder>>,
    /// The time of the last report asked for, and its number in it.
    last_name: (String, u32),
}

/// The user's home folder; empty when it is not known.
fn home() -> String {
    std::env::home_dir().map_or_else(String::new, |h| h.to_string_lossy().into_owned())
}

/// `text` with the home folder as `~`, and so without the user's name.
/// A Windows path may also be there with its backslashes escaped (`{:?}`)
/// or as forward slashes.
fn without_home(text: &str, home: &str) -> String {
    let home = home.trim_end_matches(['/', '\\']);
    if home.is_empty() {
        return text.to_owned();
    }
    text.replace(&home.replace('\\', r"\\"), "~")
        .replace(home, "~")
        .replace(&home.replace('\\', "/"), "~")
}

impl Recorder {
    pub fn new(options: String) -> Recorder {
        Recorder {
            options,
            ..Recorder::default()
        }
    }

    /// Forgets the play so far: another game begins (a load).
    pub fn restart(&mut self) {
        let writers = std::mem::take(&mut self.writers);
        let last_name = std::mem::take(&mut self.last_name);
        *self = Recorder {
            options: std::mem::take(&mut self.options),
            death: self.death.take(),
            writers,
            last_name,
            ..Recorder::default()
        };
    }

    /// A load after a death: the play up to here is set apart, for a
    /// report to write beside its own. The next death takes its place.
    pub fn keep_death(&mut self) {
        if self.frames.is_empty() {
            return;
        }
        self.death = Some(Arc::new(Recorder {
            frames: std::mem::take(&mut self.frames),
            first: self.first,
            bases: std::mem::take(&mut self.bases),
            events: std::mem::take(&mut self.events),
            time: self.time,
            ..Recorder::default()
        }));
    }

    /// Whether a base save is held.
    pub fn has_base(&self) -> bool {
        !self.bases.is_empty()
    }

    /// The number the next frame gets.
    fn next(&self) -> u64 {
        self.first + self.frames.len() as u64
    }

    /// The parts of the frame pushed last, known once the next begins.
    pub fn parts_of_last(&mut self, parts: Parts) {
        if let Some(f) = self.frames.back_mut() {
            f.parts = Some(parts);
        }
    }

    pub fn push(&mut self, mut frame: Frame) {
        // The times in a report are sums of these; NaN is not finite.
        frame.dt = match frame.dt.is_finite() {
            true => frame.dt.clamp(0.0, 1.0),
            false => 0.0,
        };
        frame.console = std::mem::take(&mut self.console);
        for p in &frame.input.pointer {
            match p {
                Pointer::Button { button, pressed } => {
                    let name = format!("B {}", button_name(*button));
                    if *pressed {
                        self.held.insert(name);
                    } else {
                        self.held.remove(&name);
                    }
                }
                Pointer::FocusLost => self.held.clear(),
                _ => {}
            }
        }
        for k in &frame.input.keys {
            if let Some(code) = scan_code(k.code) {
                let name = format!("K {code}");
                if k.pressed {
                    self.held.insert(name);
                } else {
                    self.held.remove(&name);
                }
            }
        }
        self.time += f64::from(frame.dt);
        if !frame.input.is_empty() || !self.held.is_empty() {
            self.active = self.time;
        }
        self.bytes += frame.bytes();
        self.frames.push_back(frame);
        self.trim(MAX_BYTES);
    }

    /// A console line run from outside the keys, before the next frame.
    pub fn console(&mut self, line: &str) {
        let line = line.chars().map(|c| if c.is_control() { ' ' } else { c });
        // Far more than a frame's requests: nothing runs them in a loop.
        if self.console.len() < 256 {
            self.console.push(line.collect());
        }
    }

    /// Something that happened in the frame pushed last (or about to be).
    pub fn event(&mut self, line: String) {
        let at = self.next();
        let line: String = line.chars().filter(|c| !c.is_control()).take(300).collect();
        self.bytes += line.len();
        self.events.push_back((at, line));
    }

    /// Whether a base save is to be taken now; `arrived` says the player
    /// has just come to another cell.
    pub fn wants_base(&self, arrived: bool) -> bool {
        let unnoticed = || {
            self.bases.back().is_none_or(|b| {
                arrived || self.time - self.active >= QUIET || self.time - b.time >= BASE_LATEST
            })
        };
        self.time >= self.base_after && unnoticed()
    }

    /// The base could not be taken now: asked again in a second.
    pub fn base_later(&mut self) {
        self.base_after = self.time + 1.0;
    }

    /// A save of the game as it is now, before the next frame: `encode`
    /// runs on a thread. `view` is what the save leaves out of how the
    /// player looks on.
    pub fn base(&mut self, view: &str, encode: impl FnOnce() -> Vec<u8> + Send + 'static) {
        self.base_after = self.time + BASE_EVERY;
        let save = Arc::new(OnceLock::new());
        let slot = Arc::clone(&save);
        std::thread::spawn(move || {
            let bytes = std::panic::catch_unwind(std::panic::AssertUnwindSafe(encode));
            let _ = slot.set(bytes.unwrap_or_default());
        });
        let start = format!("{view}\n");
        self.bases.push_back(Base {
            at: self.next(),
            time: self.time,
            start,
            save,
        });
    }

    /// Drops what no report needs, and the oldest beyond `most` bytes.
    fn trim(&mut self, most: usize) {
        while self.bases.len() >= 2 && self.time - self.bases[1].time >= KEEP {
            self.bases.pop_front();
            self.drop_frames_before(self.bases[0].at);
        }
        let saves = |r: &Recorder| -> usize {
            r.bases
                .iter()
                .filter_map(|b| b.save.get())
                .map(Vec::len)
                .sum()
        };
        while self.bytes + saves(self) > most && self.frames.len() > 1 {
            if self.bases.len() > 1 {
                self.bases.pop_front();
                self.drop_frames_before(self.bases[0].at);
            } else {
                self.drop_frames_before(self.first + 1);
                // A base whose first frames are gone can play nothing.
                self.bases.retain(|b| b.at >= self.first);
            }
        }
    }

    fn drop_frames_before(&mut self, at: u64) {
        while self.first < at
            && let Some(f) = self.frames.pop_front()
        {
            self.bytes -= f.bytes();
            self.first += 1;
        }
        while self.events.front().is_some_and(|e| e.0 < self.first) {
            if let Some((_, line)) = self.events.pop_front() {
                self.bytes -= line.len();
            }
        }
    }

    /// Writes a report into a new folder of `dir` on a thread, and gives
    /// its name. `made` is the date and time it is named by, `picture`
    /// sends the picture of the moment (dropped: there is none).
    pub fn report(
        &mut self,
        dir: PathBuf,
        made: &str,
        words: &str,
        picture: Receiver<sky_save::Screenshot>,
    ) -> String {
        // The folder of one asked for just before may not be there yet.
        let mut n = match &self.last_name {
            (last, n) if last == made => n + 1,
            _ => 1,
        };
        let numbered = |n| match n {
            1 => made.to_owned(),
            n => format!("{made}_{n:02}"),
        };
        while dir.join(numbered(n)).exists() {
            n += 1;
        }
        let name = numbered(n);
        self.last_name = (made.to_owned(), n);
        let copy = Recorder {
            options: self.options.clone(),
            frames: self.frames.clone(),
            first: self.first,
            bases: self.bases.clone(),
            events: self.events.clone(),
            time: self.time,
            death: self.death.clone(),
            ..Recorder::default()
        };
        let words = words.to_owned();
        let folder = dir.join(&name);
        self.writers.retain(|w| !w.is_finished());
        self.writers.push(std::thread::spawn(move || {
            let written = copy.write(&folder, &copy.options, &words, picture);
            if let Some(death) = &copy.death {
                let none = std::sync::mpsc::channel().1;
                let into = folder.join(DEATH);
                if let Err(e) = death.write(&into, &copy.options, &words, none) {
                    eprintln!("recorder: {} not written: {e}", into.display());
                }
            }
            match written {
                Ok(bytes) => eprintln!(
                    "recorder: report {} written, {:.1} MiB",
                    folder.display(),
                    bytes as f64 / f64::from(1 << 20)
                ),
                Err(e) => eprintln!("recorder: report {} not written: {e}", folder.display()),
            }
            prune(&dir);
        }));
        name
    }

    /// Waits for the reports being written.
    pub fn finish(&mut self) {
        for w in self.writers.drain(..) {
            let _ = w.join();
        }
    }

    fn write(
        &self,
        folder: &Path,
        options: &str,
        words: &str,
        picture: Receiver<sky_save::Screenshot>,
    ) -> std::io::Result<u64> {
        std::fs::create_dir_all(folder)?;
        let home = home();
        let put =
            |file: &str, text: &str| std::fs::write(folder.join(file), without_home(text, &home));
        put("words.txt", words)?;
        put("options.txt", options)?;
        put("trace.txt", &self.trace())?;
        // The input from the base on; all of it without one.
        let from = self.bases.front().map_or(self.first, |b| b.at);
        let mut input = String::new();
        for f in self.frames.iter().skip((from - self.first) as usize) {
            input.push_str(&encode(f));
            input.push('\n');
        }
        put("input.txt", &input)?;
        if let Some(base) = self.bases.front() {
            put("start.txt", &base.start)?;
            std::fs::write(folder.join("base.skysave"), base.save.wait())?;
        }
        if let Ok(shot) = picture.recv_timeout(PICTURE_WAIT) {
            let rgba: Vec<u8> = (shot.rgb.as_chunks::<3>().0.iter())
                .flat_map(|p| [p[0], p[1], p[2], 255])
                .collect();
            let file = std::fs::File::create(folder.join("picture.png"))?;
            crate::console_socket::write_png(
                std::io::BufWriter::new(file),
                shot.width,
                shot.height,
                &rgba,
            )
            .map_err(std::io::Error::other)?;
        }
        Ok(std::fs::read_dir(folder)?
            .filter_map(|f| f.ok()?.metadata().ok())
            .map(|m| m.len())
            .sum())
    }

    /// A line a second, the events between them, and the slowest frames.
    /// Times are seconds before the report.
    fn trace(&self) -> String {
        let total: f64 = self.frames.iter().map(|f| f64::from(f.dt)).sum();
        let ms = |f: &Frame| f.parts.map_or(f.dt * 1e3, |p| p[p.len() - 1]);
        let mut out = String::new();
        let mut events = self.events.iter().peekable();
        let (mut time, mut second, mut frames, mut worst) = (-total, -total, 0u32, 0.0f32);
        for (i, f) in self.frames.iter().enumerate() {
            time += f64::from(f.dt);
            (frames, worst) = (frames + 1, worst.max(ms(f)));
            while let Some((_, line)) = events.next_if(|e| e.0 <= self.first + i as u64) {
                let _ = writeln!(out, "{time:.1} {line}");
            }
            if time - second >= 1.0 || i + 1 == self.frames.len() {
                let [x, y, z, yaw, _] = f.view;
                let feet = z - crate::adapt::EYE_HEIGHT;
                let heading = (std::f32::consts::FRAC_PI_2 - yaw)
                    .to_degrees()
                    .rem_euclid(360.0);
                let _ = writeln!(
                    out,
                    "{time:.1} at {x:.0} {y:.0} {feet:.0} heading {heading:.0}, \
                     {frames} frames, worst {worst:.1} ms"
                );
                (second, frames, worst) = (time, 0, 0.0);
            }
        }
        for (_, line) in events {
            let _ = writeln!(out, "0.0 {line}");
        }
        let mut time = -total;
        let mut slow: Vec<(f64, &Frame)> = (self.frames.iter())
            .map(|f| {
                time += f64::from(f.dt);
                (time, f)
            })
            .collect();
        slow.sort_by(|a, b| ms(b.1).total_cmp(&ms(a.1)));
        for (time, f) in slow.into_iter().take(SLOW) {
            let _ = write!(out, "{time:.1} slow {:.1} ms", ms(f));
            if let Some(parts) = f.parts {
                let _ = write!(out, ": {}", crate::frame_parts::describe(&parts));
            }
            out.push('\n');
        }
        out
    }
}

/// Whether `name` is one a report is given: `2026-01-31_23-59-59`, maybe
/// with a number. A report the player renamed is the player's.
fn automatic(name: &str) -> bool {
    let shape = b"0000-00-00_00-00-00";
    let b = name.as_bytes();
    b.len() >= shape.len()
        && b.iter().zip(shape).all(|(c, s)| match s {
            b'0' => c.is_ascii_digit(),
            s => c == s,
        })
        && match &b[shape.len()..] {
            [] => true,
            [b'_', rest @ ..] => !rest.is_empty() && rest.iter().all(u8::is_ascii_digit),
            _ => false,
        }
}

/// Removes all but the newest reports of `dir` that the player has neither
/// renamed nor given words. A file of the player's own keeps its folder.
fn prune(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| {
            let e = e.ok()?;
            let name = e.file_name().into_string().ok()?;
            let path = e.path();
            (e.file_type().ok()?.is_dir()
                && automatic(&name)
                && std::fs::metadata(path.join("words.txt")).is_ok_and(|m| m.len() == 0))
            .then_some(name)
        })
        .collect();
    names.sort();
    let old = names.len().saturating_sub(REPORTS_KEPT);
    for name in &names[..old] {
        let folder = dir.join(name);
        for folder in [folder.join(DEATH), folder] {
            for file in FILES {
                let _ = std::fs::remove_file(folder.join(file));
            }
            let _ = std::fs::remove_dir(folder);
        }
    }
}

fn button_name(b: PointerButton) -> &'static str {
    match b {
        PointerButton::Left => "left",
        PointerButton::Right => "right",
        PointerButton::Middle => "middle",
        PointerButton::Other => "other",
    }
}

/// A line of `input.txt`: the time step, `h` for a hidden frame and `w` for
/// a waiting one (else `-`), the view,
/// then a field for each thing done, apart by tabs. A key the game has no
/// scan code for is left out: nothing can be bound to it.
pub fn encode(f: &Frame) -> String {
    let [x, y, z, yaw, pitch] = f.view;
    let flags = match (f.hidden, f.waiting) {
        (false, false) => "-",
        (true, false) => "h",
        (false, true) => "w",
        (true, true) => "hw",
    };
    let mut out = format!("{}\t{flags}\t{x} {y} {z} {yaw} {pitch}", f.dt);
    for p in &f.input.pointer {
        let _ = match *p {
            Pointer::Cursor { x, y } => write!(out, "\tC {x} {y}"),
            Pointer::Button { button, pressed } => {
                let p = u8::from(pressed);
                write!(out, "\tB {} {p}", button_name(button))
            }
            Pointer::Motion { dx, dy } => write!(out, "\tM {dx} {dy}"),
            Pointer::Wheel { notches } => write!(out, "\tW {notches}"),
            Pointer::FocusLost => write!(out, "\tF"),
        };
    }
    for k in &f.input.keys {
        if let Some(code) = scan_code(k.code) {
            let (p, r) = (u8::from(k.pressed), u8::from(k.repeat));
            let text = k.text.map_or(0, u32::from);
            let _ = write!(out, "\tK {code} {p} {r} {text}");
        }
    }
    for line in &f.console {
        let _ = write!(out, "\tL {line}");
    }
    // Only a viewer's start-up flags make these; a replay does not.
    for a in &f.input.actions {
        let _ = write!(out, "\tA {a:?}");
    }
    for a in &f.input.acts {
        let _ = write!(out, "\tX {a:?}");
    }
    out
}

/// A number of the mouse's: no file makes the view turn without end.
fn number(word: &str) -> Option<f64> {
    word.parse().ok().filter(|n: &f64| n.abs() <= 1e6)
}

/// The time step, whether the frame was waiting, and what the mouse and the
/// keys did, of a line of `input.txt`. `None` for a line that is not one.
pub fn decode(line: &str) -> Option<(f32, bool, Input)> {
    let mut fields = line.split('\t');
    let dt: f32 = fields.next()?.parse().ok()?;
    let waiting = fields.next()?.contains('w');
    fields.next()?;
    if !dt.is_finite() || !(0.0..=1.0).contains(&dt) {
        return None;
    }
    let mut input = Input::default();
    for field in fields {
        let mut words = field.split(' ');
        let kind = words.next()?;
        let mut word = || words.next();
        match kind {
            "C" => input.pointer.push(Pointer::Cursor {
                x: number(word()?)?,
                y: number(word()?)?,
            }),
            "B" => {
                let button = match word()? {
                    "left" => PointerButton::Left,
                    "right" => PointerButton::Right,
                    "middle" => PointerButton::Middle,
                    _ => PointerButton::Other,
                };
                let pressed = word()? == "1";
                input.pointer.push(Pointer::Button { button, pressed });
            }
            "M" => input.pointer.push(Pointer::Motion {
                dx: number(word()?)? as f32,
                dy: number(word()?)? as f32,
            }),
            "W" => input.pointer.push(Pointer::Wheel {
                notches: number(word()?)? as f32,
            }),
            "F" => input.pointer.push(Pointer::FocusLost),
            "K" => input.keys.push(Key {
                code: key_of_scan(word()?.parse().ok()?)?,
                pressed: word()? == "1",
                repeat: word()? == "1",
                text: char::from_u32(word()?.parse().ok()?).filter(|&c| c != '\0'),
            }),
            _ => {}
        }
    }
    Some((dt, waiting, input))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A report's picture that nobody will take.
    fn no_picture() -> Receiver<sky_save::Screenshot> {
        std::sync::mpsc::channel().1
    }

    fn frame(dt: f32, input: Input) -> Frame {
        Frame {
            dt,
            hidden: false,
            waiting: true,
            input,
            console: Vec::new(),
            view: [1.0, 2.0, 200.0, 0.5, -0.25],
            parts: None,
        }
    }

    #[test]
    fn a_line_of_input_reads_back_and_a_damaged_one_does_not() {
        let mut input = Input::press(KeyCode::KeyW);
        input.keys[0].text = Some(' ');
        input.pointer = vec![
            Pointer::Cursor { x: 1.5, y: -2.0 },
            Pointer::Button {
                button: PointerButton::Right,
                pressed: true,
            },
            Pointer::Motion { dx: 0.1, dy: -7.0 },
            Pointer::Wheel { notches: -1.0 },
            Pointer::FocusLost,
        ];
        let line = encode(&frame(0.016_666_7, input.clone()));
        let (dt, waiting, read) = decode(&line).expect("a line");
        assert_eq!((dt, waiting), (0.016_666_7, true));
        assert_eq!(read.pointer, input.pointer);
        assert_eq!(read.keys, input.keys);
        for bad in [
            "",
            "x\t0\tv",
            "NaN\t0\tv",
            "1e30\t0\tv",
            "0.1\t0\tv\tK 99999 1 0 0",
            "0.1\t0\tv\tM 1",
            "0.1\t0\tv\tM NaN 0",
            "0.1\t0\tv\tC 1e30 0",
            "0.1\t0\tv\tW inf",
        ] {
            assert!(decode(bad).is_none(), "{bad}");
        }
    }

    /// A frame of a second a time, a base whenever one is due.
    fn play(r: &mut Recorder, seconds: usize) {
        for _ in 0..seconds {
            r.push(frame(1.0, Input::default()));
            if r.wants_base(false) {
                r.base("view", Vec::new);
            }
        }
    }

    #[test]
    fn the_last_base_three_minutes_old_and_all_after_it_are_kept() {
        let mut r = Recorder::new(String::new());
        play(&mut r, 1000);
        let age = r.time - r.bases[0].time;
        assert!((KEEP..KEEP + BASE_EVERY).contains(&age), "{age}");
        assert_eq!(r.first, r.bases[0].at);
        assert!(r.frames.len() < (KEEP + BASE_EVERY) as usize);
        // An hour more changes nothing of its size.
        let bytes = r.bytes;
        play(&mut r, 3600);
        assert!(r.bytes <= bytes + 120 * size_of::<Frame>(), "{}", r.bytes);
        r.event("stage".into());
        r.restart();
        assert!(r.frames.is_empty() && r.bases.is_empty() && r.events.is_empty());
        assert!(r.wants_base(false));
    }

    #[test]
    fn a_base_waits_for_a_quiet_moment_an_arrival_or_long_enough() {
        let mut r = Recorder::new(String::new());
        r.push(frame(1.0, Input::press(KeyCode::KeyW)));
        assert!(r.wants_base(false), "the first does not wait");
        r.base("view", Vec::new);
        let busy = |r: &mut Recorder, s: usize| {
            for _ in 0..s {
                r.push(frame(1.0, Input::default()));
            }
        };
        busy(&mut r, 200);
        assert!(!r.wants_base(false), "W is held");
        assert!(r.wants_base(true));
        busy(&mut r, 700);
        assert!(r.wants_base(false), "long enough");
        r.base("view", Vec::new);
        r.push(frame(1.0, Input::release(KeyCode::KeyW)));
        busy(&mut r, 130);
        assert!(r.wants_base(false), "nothing is done");
    }

    #[test]
    fn the_play_before_a_death_is_written_beside_the_report_after_the_load() {
        let dir = tempfile::tempdir().expect("temp dir");
        let mut r = Recorder::new("skyforge test".into());
        r.base("view", || b"SAVE".to_vec());
        r.push(frame(0.5, Input::default()));
        r.event("died".into());
        r.keep_death();
        r.restart();
        // A load with no death keeps it.
        r.restart();
        r.push(frame(0.5, Input::default()));
        let name = r.report(
            dir.path().to_owned(),
            "2026-01-01_00-00-00",
            "",
            no_picture(),
        );
        r.finish();
        let death = dir.path().join(name).join("death");
        let read = |f: &str| std::fs::read_to_string(death.join(f)).expect(f);
        assert_eq!(read("base.skysave"), "SAVE");
        assert!(read("trace.txt").contains("died"));
        assert_eq!(read("options.txt"), "skyforge test");
    }

    #[test]
    fn the_bytes_are_bounded_when_no_base_can_be_taken() {
        let mut r = Recorder::new(String::new());
        r.base("view", Vec::new);
        for _ in 0..100 {
            r.event("x".repeat(20));
            r.push(frame(1.0, Input::default()));
        }
        r.trim(10 * size_of::<Frame>());
        assert!(r.frames.len() <= 10 && r.events.len() <= 10);
        assert!(r.bases.is_empty(), "its first frames are gone");
        assert!(r.bytes <= 10 * size_of::<Frame>());
    }

    #[test]
    fn no_path_of_the_home_folder_stays_in_a_text() {
        let unix = without_home("at /home/ann/saves", "/home/ann");
        assert_eq!(unix, "at ~/saves");
        // As a path prints, as `{:?}` prints it, and with the other slash.
        let home = r"C:\Users\ann";
        for said in [
            r"C:\Users\ann\saves",
            r"C:\\Users\\ann\\saves",
            "C:/Users/ann/saves",
        ] {
            let text = without_home(said, home);
            assert!(text.starts_with('~') && !text.contains("ann"), "{text}");
        }
        // No home, or the root: nothing to hide.
        assert_eq!(without_home("a/b", ""), "a/b");
        assert_eq!(without_home("a/b", "/"), "a/b");
    }

    #[test]
    fn a_report_is_written_and_old_ones_go_but_the_player_s_stay() {
        let dir = tempfile::tempdir().expect("temp dir");
        let reports = dir.path().join("reports");
        let mut r = Recorder::new("skyforge test".into());
        r.push(frame(0.5, Input::press(KeyCode::KeyW)));
        r.base("view third 0", || b"SAVE".to_vec());
        r.event(format!("message {}/saves is full", home()));
        r.push(frame(0.5, Input::release(KeyCode::KeyW)));
        let first = r.report(
            reports.clone(),
            "2026-01-01_00-00-00",
            "stuck",
            no_picture(),
        );
        r.finish();
        for i in 0..25 {
            r.report(reports.clone(), "2026-01-02_00-00-00", "", no_picture());
            r.finish();
            if i == 0 {
                std::fs::rename(
                    reports.join("2026-01-02_00-00-00"),
                    reports.join("the door"),
                )
                .expect("rename");
            }
        }
        let kept = std::fs::read_dir(&reports).expect("reports").count();
        assert_eq!(
            kept,
            REPORTS_KEPT + 2,
            "the newest, the named and the worded"
        );
        assert!(reports.join("the door").exists());
        let folder = reports.join(first);
        let read = |f: &str| std::fs::read_to_string(folder.join(f)).expect(f);
        assert_eq!(read("words.txt"), "stuck");
        assert_eq!(read("base.skysave"), "SAVE");
        assert_eq!(read("start.txt"), "view third 0\n");
        assert_eq!(read("input.txt").lines().count(), 1, "from the base on");
        let trace = read("trace.txt");
        assert!(trace.contains("message ~/saves is full"), "{trace}");
        assert!(trace.contains(" at 1 2 "), "{trace}");
        assert!(trace.contains(" slow 500.0 ms"), "{trace}");
    }
}
