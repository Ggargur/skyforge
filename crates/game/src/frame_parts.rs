//! The frame's time by part, for the viewer's exit report: what the frame
//! thread spent on the AI's walking and on the rest of it, the scripts, the
//! posing, the scene's uploads, the draw plan, recording, the HUD and the
//! wait for the display (docs/getting-started.md, "Where a frame goes").
//!
//! The parts are told where they happen ([`add`]) and kept for the frame
//! thread ([`end_frame`]). Nothing of it is game state: no save holds it.
//! It costs a clock read around each part.
//!
//! The console's `frames parts` turns on a finer record, for hitches
//! ([`FrameParts::watch`]): what was taken in ([`note`]) is kept with each
//! frame, the frames over 25 and 50 ms ([`SLOW_MS`]) are counted and
//! those over twice the median are logged. Off, it costs a test of a flag.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt::Write;
use std::time::{Duration, Instant};

/// Frames the report is made of, the last ones.
pub const KEPT: usize = 300;

/// The milliseconds over which `frames parts` counts a frame.
pub const SLOW_MS: [f32; 2] = [25.0, 50.0];
/// The worst frames `frames parts` keeps with their details.
const WORST: usize = 3;

/// What one step of a frame took, and how many things it took in.
type Note = (&'static str, Duration, usize);

/// The record `frames parts` keeps while it is on.
#[derive(Debug, Default)]
struct Watch {
    now: Vec<Note>,
    frames: u64,
    over: [u64; SLOW_MS.len()],
    /// The longest frames and what each did, longest first.
    worst: Vec<(f32, String)>,
}

/// The notes of a frame in words: those of 0.1 ms or more.
fn said(notes: &[Note]) -> String {
    let mut sums = notes.to_vec();
    sums.retain(|s| s.1.as_secs_f32() >= 1e-4);
    sums.sort_by_key(|s| std::cmp::Reverse(s.1));
    let words: Vec<String> = sums
        .iter()
        .map(|&(name, took, n)| {
            let ms = took.as_secs_f32() * 1e3;
            if n == 0 {
                format!("{name} {ms:.1}")
            } else {
                format!("{name} {ms:.1} ({n})")
            }
        })
        .collect();
    words.join(", ")
}

/// A part of a frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// Moving the actors that walk ([`sky_ai::actor::TickStats::walking`]).
    Walking,
    /// The rest of the AI's update: packages, paths, graphs, senses.
    Ai,
    Scripts,
    /// Posing skinned models, and the player's own body.
    Animation,
    /// The scene's update but for the posing: models and textures taken in.
    Upload,
    /// Which draws the frame makes, sorted.
    Plan,
    /// Recording and submitting the world's passes.
    Record,
    /// The interface movies, advanced and drawn.
    Hud,
    /// The swap chain's picture, the present, the time between frames
    /// (vsync) and, with vsync off, the wait for the GPU.
    Display,
}

const PARTS: [(Part, &str); 9] = [
    (Part::Walking, "AI walking"),
    (Part::Ai, "AI rest"),
    (Part::Scripts, "scripts"),
    (Part::Animation, "animation"),
    (Part::Upload, "scene upload"),
    (Part::Plan, "draw planning"),
    (Part::Record, "recording"),
    (Part::Hud, "HUD"),
    (Part::Display, "display wait"),
];

/// A frame's row: the parts, what none covers, and the whole.
pub const COLUMNS: usize = PARTS.len() + 2;

/// The last frames by part, in milliseconds: the parts, what none of them
/// covers, and the whole.
#[derive(Debug, Default)]
pub struct FrameParts {
    now: [Duration; PARTS.len()],
    kept: VecDeque<[f32; COLUMNS]>,
    /// Frames filed so far.
    filed: u64,
    watch: Option<Watch>,
}

impl FrameParts {
    pub fn add(&mut self, part: Part, took: Duration) {
        self.now[part as usize] += took;
    }

    /// The frame took `whole`; what was added to it is filed.
    pub fn end_frame(&mut self, whole: Duration) {
        let now = std::mem::take(&mut self.now);
        let mut row = [0.0; COLUMNS];
        for (slot, part) in row.iter_mut().zip(now) {
            *slot = part.as_secs_f32() * 1e3;
        }
        row[PARTS.len()] = whole.saturating_sub(now.iter().sum()).as_secs_f32() * 1e3;
        row[PARTS.len() + 1] = whole.as_secs_f32() * 1e3;
        let line = self.watch.as_mut().and_then(|w| w.file(&self.kept, &row));
        if let Some(line) = line {
            eprintln!("{line}");
        }
        if self.kept.len() == KEPT {
            self.kept.pop_front();
        }
        self.kept.push_back(row);
        self.filed += 1;
    }

    /// Mean, median and worst of each part; empty without a frame.
    pub fn report(&self) -> String {
        if self.kept.is_empty() {
            return String::new();
        }
        let mut out = format!(
            "frame by part over the last {} frames, ms: mean / median / worst",
            self.kept.len()
        );
        let names = PARTS.iter().map(|p| p.1).chain(["other", "frame"]);
        for (i, name) in names.enumerate() {
            let mut t: Vec<f32> = self.kept.iter().map(|row| row[i]).collect();
            t.sort_by(f32::total_cmp);
            let mean = t.iter().sum::<f32>() / t.len() as f32;
            let median = t[t.len() / 2];
            let worst = t[t.len() - 1];
            let _ = write!(out, "\n  {name}: {mean:.2} / {median:.2} / {worst:.2}");
        }
        out
    }

    /// The console's `frames` (ours): the frame rate over the last `n`
    /// frames and each part's median and worst; `None` without a frame.
    pub fn last(&self, n: usize) -> Option<String> {
        let rows = self.kept.iter().rev().take(n);
        let count = rows.len();
        let whole: f32 = rows.clone().map(|row| row[PARTS.len() + 1]).sum();
        if count == 0 || whole <= 0.0 {
            return None;
        }
        let rate = count as f32 * 1000.0 / whole;
        let names = PARTS.iter().map(|p| p.1).chain(["other", "frame"]);
        let mut parts: Vec<String> = names
            .enumerate()
            .map(|(i, name)| {
                let mut t: Vec<f32> = rows.clone().map(|row| row[i]).collect();
                t.sort_by(f32::total_cmp);
                format!("{name} {:.1}/{:.1}", t[count / 2], t[count - 1])
            })
            .collect();
        // The whole first, then two parts a line: the console's window
        // shows eight lines.
        let mut out = format!("last {count} frames: {rate:.1} frames a second");
        let frame = parts.pop().unwrap_or_default();
        let _ = write!(out, "\nms, median/worst: {frame}");
        for two in parts.chunks(2) {
            let _ = write!(out, "\n{}", two.join(", "));
        }
        Some(out)
    }

    /// Forgets the frame under way: it is not one of the game's.
    pub fn drop_frame(&mut self) {
        self.now = Default::default();
        if let Some(w) = &mut self.watch {
            w.now.clear();
        }
    }

    /// Starts the finer record anew, or ends it.
    pub fn watch(&mut self, on: bool) {
        self.watch = on.then(Watch::default);
    }

    pub fn note(&mut self, name: &'static str, took: Duration, count: usize) {
        let Some(w) = &mut self.watch else {
            return;
        };
        // Summed as noted: no frame is filed while the window is hidden,
        // and the notes of its ticks must not grow with the time.
        match w.now.iter_mut().find(|n| n.0 == name) {
            Some(n) => {
                n.1 += took;
                n.2 += count;
            }
            None => w.now.push((name, took, count)),
        }
    }

    /// The finer record: the frames since it was turned on, those over
    /// [`SLOW_MS`] and the worst with what they did. `None` while off.
    pub fn watched(&self) -> Option<String> {
        let w = self.watch.as_ref()?;
        let mut out = format!("{} frames", w.frames);
        for (ms, n) in SLOW_MS.iter().zip(w.over) {
            let _ = write!(out, ", {n} over {ms} ms");
        }
        for (_, line) in &w.worst {
            let _ = write!(out, "\n{line}");
        }
        Some(out)
    }
}

impl Watch {
    /// Counts `row`; the line to log when it is over twice the median of
    /// the frames in `kept`.
    fn file(&mut self, kept: &VecDeque<[f32; COLUMNS]>, row: &[f32; COLUMNS]) -> Option<String> {
        let notes = std::mem::take(&mut self.now);
        let whole = row[COLUMNS - 1];
        self.frames += 1;
        for (ms, n) in SLOW_MS.iter().zip(&mut self.over) {
            *n += u64::from(whole > *ms);
        }
        let mut before: Vec<f32> = kept.iter().map(|r| r[COLUMNS - 1]).collect();
        before.sort_by(f32::total_cmp);
        let slow = before
            .get(before.len() / 2)
            .is_some_and(|m| whole > 2.0 * m);
        let kept_as_worst =
            self.worst.len() < WORST || self.worst.last().is_some_and(|w| whole > w.0);
        if !slow && !kept_as_worst {
            return None;
        }
        let line = format!("{whole:.1} ms: {}; {}", describe(row), said(&notes));
        if kept_as_worst {
            let at = self.worst.partition_point(|w| w.0 >= whole);
            self.worst.insert(at, (whole, line.clone()));
            self.worst.truncate(WORST);
        }
        slow.then(|| format!("slow frame {}: {line}", self.frames))
    }
}

thread_local! {
    static FRAME: RefCell<FrameParts> = RefCell::default();
}

/// Adds `took` to a part of this thread's frame.
pub fn add(part: Part, took: Duration) {
    FRAME.with_borrow_mut(|f| f.add(part, took));
}

/// [`FrameParts::watch`] of this thread.
pub fn watch(on: bool) {
    FRAME.with_borrow_mut(|f| f.watch(on));
}

/// Whether this thread keeps the finer record.
pub fn watching() -> bool {
    FRAME.with_borrow(|f| f.watch.is_some())
}

/// [`FrameParts::note`] of this thread.
pub fn note(name: &'static str, took: Duration, count: usize) {
    FRAME.with_borrow_mut(|f| f.note(name, took, count));
}

/// Runs `work`, noting its time under `name` while the finer record is
/// kept.
pub fn noted<T>(name: &'static str, count: usize, work: impl FnOnce() -> T) -> T {
    if !watching() {
        return work();
    }
    let start = Instant::now();
    let out = work();
    note(name, start.elapsed(), count);
    out
}

/// [`FrameParts::watched`] of this thread.
pub fn watched() -> Option<String> {
    FRAME.with_borrow(FrameParts::watched)
}

/// Runs `work` and adds its time to `part`.
pub fn time<T>(part: Part, work: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let out = work();
    add(part, start.elapsed());
    out
}

/// This thread's frame took `whole`.
pub fn end_frame(whole: Duration) {
    FRAME.with_borrow_mut(|f| f.end_frame(whole));
}

/// [`FrameParts::drop_frame`] of this thread.
pub fn drop_frame() {
    FRAME.with_borrow_mut(FrameParts::drop_frame);
}

/// This thread's frame filed last, and its number.
pub fn latest() -> Option<(u64, [f32; COLUMNS])> {
    FRAME.with_borrow(|f| Some((f.filed, *f.kept.back()?)))
}

/// A row's parts in words, those of 0.1 ms or more.
pub fn describe(row: &[f32; COLUMNS]) -> String {
    let names = PARTS.iter().map(|p| p.1).chain(["other"]);
    let parts: Vec<String> = (names.zip(row))
        .filter(|(_, ms)| **ms >= 0.1)
        .map(|(name, ms)| format!("{name} {ms:.1}"))
        .collect();
    parts.join(", ")
}

/// This thread's last `n` frames ([`FrameParts::last`]).
pub fn last(n: usize) -> Option<String> {
    FRAME.with_borrow(|f| f.last(n))
}

/// This thread's report ([`FrameParts::report`]).
pub fn report() -> String {
    FRAME.with_borrow(FrameParts::report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_has_mean_median_and_worst_of_each_part_and_of_the_rest() {
        let ms = Duration::from_millis;
        let mut f = FrameParts::default();
        assert_eq!(f.report(), "");
        for walk in [1, 2, 9] {
            f.add(Part::Walking, ms(walk));
            f.add(Part::Display, ms(1));
            f.end_frame(ms(walk + 4));
        }
        let r = f.report();
        assert!(r.contains("last 3 frames"), "{r}");
        assert!(r.contains("AI walking: 4.00 / 2.00 / 9.00"), "{r}");
        assert!(r.contains("display wait: 1.00 / 1.00 / 1.00"), "{r}");
        assert!(r.contains("other: 3.00 / 3.00 / 3.00"), "{r}");
        assert!(r.contains("frame: 8.00 / 6.00 / 13.00"), "{r}");
        assert!(r.contains("HUD: 0.00"), "{r}");
    }

    #[test]
    fn the_last_frames_give_a_rate_and_a_median_and_worst_of_each_part() {
        let ms = Duration::from_millis;
        let mut f = FrameParts::default();
        assert_eq!(f.last(10), None);
        for walk in [50, 1, 2, 9] {
            f.add(Part::Walking, ms(walk));
            f.end_frame(ms(walk + 16));
        }
        // A frame dropped leaves nothing behind for the next.
        f.add(Part::Walking, ms(500));
        f.drop_frame();
        let r = f.last(3).expect("frames");
        // 60 ms of 3 frames.
        assert!(r.starts_with("last 3 frames: 50.0 frames a second"), "{r}");
        assert!(r.contains("AI walking 2.0/9.0, AI rest 0.0/0.0"), "{r}");
        assert!(r.contains("median/worst: frame 18.0/25.0"), "{r}");
        assert!(r.lines().count() <= 8, "{r}");
        assert!(f.last(1000).expect("frames").starts_with("last 4 frames"));
    }

    #[test]
    fn a_watch_counts_slow_frames_and_keeps_what_the_worst_did() {
        let ms = Duration::from_millis;
        let mut f = FrameParts::default();
        f.note("cells", ms(9), 1);
        assert_eq!(f.watched(), None, "off");
        f.watch(true);
        for whole in [10, 10, 60, 10, 30] {
            f.note("cells", ms(whole / 2), 1);
            f.note("cells", ms(1), 2);
            f.end_frame(ms(whole));
        }
        // A frame dropped leaves no note behind.
        f.note("lost", ms(5), 0);
        f.drop_frame();
        f.end_frame(ms(11));
        let r = f.watched().expect("on");
        assert!(r.starts_with("6 frames, 2 over 25 ms, 1 over 50 ms"), "{r}");
        let worst: Vec<&str> = r.lines().skip(1).collect();
        assert_eq!(worst.len(), 3, "{r}");
        assert!(worst[0].starts_with("60.0 ms: "), "{r}");
        assert!(worst[0].contains("cells 31.0 (3)"), "{r}");
        assert!(!r.contains("lost"), "{r}");
        f.watch(false);
        assert_eq!(f.watched(), None);
    }

    #[test]
    fn only_the_last_frames_are_kept_and_parts_longer_than_the_frame_leave_no_rest() {
        let mut f = FrameParts::default();
        for _ in 0..KEPT + 5 {
            f.add(Part::Plan, Duration::from_millis(3));
            f.end_frame(Duration::from_millis(1));
        }
        assert_eq!(f.kept.len(), KEPT);
        assert!(f.report().contains("other: 0.00 / 0.00 / 0.00"));
    }
}
