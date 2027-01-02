//! A playtest report played again (issue #657): its base save loaded, what
//! the save does not hold put back (`start.txt`), and `input.txt` fed frame
//! by frame with the recorded time steps, the eye held against the recorded
//! one. The viewer drives one with `--replay`, a test with [`Replay::run`].
//!
//! The game is not deterministic (dice, loader threads, the frames the load
//! takes), so a replay may leave the recorded path: it says when and where,
//! and with `correct` puts the player back on it. A correction moves the
//! player within the place he is in: another cell is not gone to.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use glam::Vec3;

use crate::adapt::EYE_HEIGHT;
use crate::audio::AudioOut;
use crate::recorder::{self, REPORT_KEY};
use crate::session::{Input, Pointer, Session};
use crate::settings::Settings;
use crate::sink::{NoRender, RecordingScene, SceneSink};

/// How far the player's eye may be from the recorded one, game units, and
/// how far turned, radians, before it has left the path. Our own marks.
const OFF: f32 = 64.0;
const TURNED: f32 = 0.1;
/// A move in one frame that is no step: a door, a trip, a load.
const JUMP: f32 = 500.0;
/// The frames after one in either game that are not held against each other:
/// one may have arrived and the other not.
const SETTLE: usize = 30;
/// The longest a load or a loading screen is waited for.
const WAIT_MOST: Duration = Duration::from_secs(180);
/// Of each text file of a report: its frames are bounded by 64 MiB.
const MOST_READ: u64 = 256 << 20;

struct Line {
    dt: f32,
    hidden: bool,
    waiting: bool,
    view: [f32; 5],
    input: Input,
    console: Vec<String>,
}

/// A line of `input.txt`, or `None` for a damaged one.
fn line(text: &str) -> Option<Line> {
    let (dt, waiting, mut input) = recorder::decode(text)?;
    let mut fields = text.split('\t').skip(1);
    let hidden = fields.next()?.contains('h');
    let mut view = [0.0f32; 5];
    let mut words = fields.next()?.split(' ');
    for v in &mut view {
        *v = words.next()?.parse().ok().filter(|v: &f32| v.is_finite())?;
    }
    let console = fields
        .filter_map(|f| f.strip_prefix("L "))
        // Another report of the replay is of no use.
        .filter(|l| {
            let word = l.split_whitespace().next();
            !word.is_some_and(|w| w.eq_ignore_ascii_case("report"))
        })
        .map(str::to_owned)
        .collect();
    input.keys.retain(|k| k.code != REPORT_KEY);
    Some(Line {
        dt,
        hidden,
        waiting,
        view,
        input,
        console,
    })
}

/// What the next frame is stepped with.
pub struct Step {
    pub dt: f32,
    /// Recorded without a picture.
    pub hidden: bool,
    pub input: Input,
}

impl Step {
    fn idle() -> Step {
        Step {
            dt: 1.0 / 60.0,
            hidden: false,
            input: Input::default(),
        }
    }
}

/// Where a replay first left the recorded path.
#[derive(Debug, Clone, Copy)]
pub struct Left {
    /// Seconds before the report, as `trace.txt` counts them.
    pub at: f64,
    /// The line of `input.txt`, from 0.
    pub frame: usize,
    /// The feet then, and in the replay.
    pub recorded: Vec3,
    pub here: Vec3,
}

/// What a replay came to.
#[derive(Debug, Clone, Copy)]
pub struct Outcome {
    pub frames: usize,
    pub left: Option<Left>,
    /// The frames after which the player was put back.
    pub corrections: usize,
    /// Units between the last recorded eye and the replay's.
    pub end_off: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Load,
    /// With the saves swapped in before the base.
    Loading(u32),
    Play,
    Done,
}

/// The `key value` lines of `options.txt` that are settings.
fn settings(options: &str) -> Vec<(String, f32)> {
    options
        .lines()
        .filter_map(|l| l.split_once(' '))
        .filter(|(key, _)| Settings::is_option(key))
        .filter_map(|(key, value)| Some((key.to_owned(), value.parse().ok()?)))
        .collect()
}

pub struct Replay {
    base: PathBuf,
    settings: Vec<(String, f32)>,
    start: String,
    lines: Vec<Line>,
    correct: bool,
    state: State,
    /// The next line.
    at: usize,
    /// The line just stepped, to be held against.
    stepped: Option<usize>,
    /// Seconds of the lines before `at`, less those of all.
    time: f64,
    /// What a skipped line let go, and the console lines it ran.
    carried: (Input, Vec<String>),
    /// Since when the session is waited for.
    waiting_since: Option<Instant>,
    left: Option<Left>,
    /// The frames still to pass since a jump.
    settling: usize,
    /// The eyes after the last frame, recorded and here.
    last: Option<(Vec3, Vec3)>,
    corrections: usize,
    end_off: f32,
    failed: Option<String>,
}

impl Replay {
    /// Reads the report in `folder`.
    pub fn open(folder: &Path, correct: bool) -> Result<Replay, String> {
        let read = |name: &str| {
            let mut text = String::new();
            let path = folder.join(name);
            std::fs::File::open(&path)
                .and_then(|f| f.take(MOST_READ).read_to_string(&mut text))
                .map(|_| text)
                .map_err(|e| format!("{}: {e}", path.display()))
        };
        let base = folder.join("base.skysave");
        if !base.is_file() {
            return Err("the report has no base.skysave: nothing to play from".into());
        }
        let lines = read("input.txt")?
            .lines()
            .enumerate()
            .map(|(n, l)| line(l).ok_or_else(|| format!("input.txt: line {} is damaged", n + 1)))
            .collect::<Result<Vec<_>, _>>()?;
        let time = -lines.iter().map(|l| f64::from(l.dt)).sum::<f64>();
        Ok(Replay {
            base,
            settings: settings(&read("options.txt")?),
            start: read("start.txt")?,
            lines,
            correct,
            state: State::Load,
            at: 0,
            stepped: None,
            time,
            carried: Default::default(),
            waiting_since: None,
            left: None,
            settling: 0,
            last: None,
            corrections: 0,
            end_off: 0.0,
            failed: None,
        })
    }

    pub fn done(&self) -> bool {
        self.state == State::Done
    }

    /// What it came to, once [`Replay::done`].
    pub fn outcome(&self) -> Result<Outcome, String> {
        match &self.failed {
            Some(why) => Err(why.clone()),
            None => Ok(Outcome {
                frames: self.at,
                left: self.left,
                corrections: self.corrections,
                end_off: self.end_off,
            }),
        }
    }

    /// The next frame's step, from the report; the console lines of it are
    /// run here, before the step.
    pub fn drive<A: AudioOut>(&mut self, s: &mut Session<A>) -> Step {
        match self.state {
            State::Load => {
                s.load_when_ready(self.base.clone());
                self.state = State::Loading(s.saves_applied());
                return Step::idle();
            }
            State::Loading(before) => {
                if !s.replay_ready() {
                    self.wait(s);
                    return Step::idle();
                }
                if s.saves_applied() == before {
                    self.fail("the base save could not be loaded".into());
                    return Step::idle();
                }
                s.replay_settings(&self.settings);
                s.replay_start(&self.start);
                eprintln!("replay: the base is in, {} frames", self.lines.len());
                self.state = State::Play;
            }
            State::Play => {}
            State::Done => return Step::idle(),
        }
        // A load takes its own time in each run: one still under way is
        // waited for, and the frames the recorded game spent in one are
        // passed over once this one has arrived.
        let waiting = s.waiting();
        while let Some(l) = self.lines.get(self.at)
            && l.waiting
            && !waiting
        {
            self.carried
                .0
                .keys
                .extend(l.input.keys.iter().filter(|k| !k.pressed));
            self.carried
                .0
                .pointer
                .extend(l.input.pointer.iter().filter(|p| {
                    matches!(
                        p,
                        Pointer::FocusLost | Pointer::Button { pressed: false, .. }
                    )
                }));
            self.carried.1.extend(l.console.iter().cloned());
            self.time += f64::from(l.dt);
            self.at += 1;
        }
        let Some(l) = self.lines.get(self.at) else {
            self.finish();
            s.replay_over();
            return Step::idle();
        };
        if waiting && !l.waiting {
            self.wait(s);
            return Step::idle();
        }
        self.waiting_since = None;
        let (mut input, mut console) = std::mem::take(&mut self.carried);
        input.merge(l.input.clone());
        console.extend(l.console.iter().cloned());
        let step = Step {
            dt: l.dt,
            hidden: l.hidden,
            input,
        };
        self.stepped = Some(self.at);
        self.time += f64::from(l.dt);
        self.at += 1;
        for line in console {
            let answer = s.console(&line);
            eprintln!("replay: console {line}: {answer}");
        }
        step
    }

    fn wait<A: AudioOut>(&mut self, s: &Session<A>) {
        let since = *self.waiting_since.get_or_insert_with(Instant::now);
        if since.elapsed() > WAIT_MOST {
            let what = match s.replay_ready() {
                true => "the loading screen",
                false => "the base save",
            };
            self.fail(format!("{what} was waited for too long"));
        }
    }

    fn fail(&mut self, why: String) {
        eprintln!("replay: failed: {why}");
        self.failed = Some(why);
        self.state = State::Done;
    }

    /// Holds the frame just stepped against the recorded one.
    pub fn check<A: AudioOut>(&mut self, s: &mut Session<A>) {
        let Some(n) = self.stepped.take() else {
            return;
        };
        let [x, y, z, yaw, pitch] = self.lines[n].view;
        let recorded = Vec3::new(x, y, z);
        let eye = s.camera();
        let off = eye.position.distance(recorded);
        let turn = (eye.yaw - yaw + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU);
        let turned = (turn - std::f32::consts::PI).abs();
        self.end_off = off;
        let jumped = self
            .last
            .replace((recorded, eye.position))
            .is_some_and(|l| recorded.distance(l.0) > JUMP || eye.position.distance(l.1) > JUMP);
        self.settling = match jumped {
            true => SETTLE,
            false => self.settling.saturating_sub(1),
        };
        // A load under way has the player where he was.
        let held = self.settling == 0 && !s.waiting() && !self.lines[n].waiting;
        if held && (off > OFF || turned > TURNED) {
            let up = Vec3::Z * EYE_HEIGHT;
            if self.left.is_none() {
                let left = Left {
                    at: self.time,
                    frame: n,
                    recorded: recorded - up,
                    here: eye.position - up,
                };
                eprintln!(
                    "replay: left the recorded path at {:.1} s (frame {n}): the feet at {:.0}, \
                     recorded at {:.0}, turned {turned:.2} rad off",
                    left.at, left.here, left.recorded
                );
                self.left = Some(left);
            }
            if self.correct {
                s.replay_put(recorded, yaw, pitch);
                self.corrections += 1;
            }
        }
        if self.at >= self.lines.len() {
            self.finish();
            s.replay_over();
        }
    }

    fn finish(&mut self) {
        if self.state != State::Done {
            self.state = State::Done;
            eprintln!(
                "replay: done: {} frames, {} units off at the end, {} corrections",
                self.at, self.end_off as i64, self.corrections
            );
        }
    }

    /// The whole replay over a session with no window.
    pub fn run<A: AudioOut>(
        mut self,
        session: &mut Session<A>,
        scene: &mut RecordingScene,
    ) -> Result<Outcome, String> {
        while !self.done() {
            let step = self.drive(session);
            if step.hidden {
                session.step_hidden(step.dt, &step.input, scene, &mut NoRender);
            } else {
                session.step(step.dt, &step.input, scene, &mut NoRender);
            }
            session.presented(scene.load_stats());
            self.check(session);
            // The loader threads' turn.
            std::thread::sleep(Duration::from_millis(2));
        }
        self.outcome()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_s_lines_read_back_and_a_damaged_report_is_refused() {
        let l =
            line("0.5\th\t1 2 3 0.5 0\tK 17 1 0 0\tL tgm\tL Report x\tK 68 1 0 0").expect("a line");
        assert!(l.hidden && !l.waiting);
        assert_eq!(l.view, [1.0, 2.0, 3.0, 0.5, 0.0]);
        assert_eq!(l.console, ["tgm"]);
        assert_eq!(l.input.keys.len(), 1, "without the report key");
        assert!(line("0.5\t-\t1 2 NaN 0 0").is_none());
        assert!(line("0.5\t-\t1 2").is_none());

        let dir = tempfile::tempdir().expect("temp dir");
        let put = |name: &str, text: &str| {
            std::fs::write(dir.path().join(name), text).expect("written");
        };
        let refused = || Replay::open(dir.path(), false).err().expect("refused");
        assert!(refused().contains("base.skysave"));
        put("base.skysave", "");
        put("start.txt", "");
        put(
            "options.txt",
            "flags x\nskyforge 1\nlook_sensitivity 0.02\nplugin a b\n",
        );
        put("input.txt", "0.5\t-\t0 0 0 0 0\nnonsense\n");
        assert!(refused().contains("line 2"), "{}", refused());
        put("input.txt", "");
        let r = Replay::open(dir.path(), false).expect("read");
        assert_eq!(r.settings, [("look_sensitivity".to_owned(), 0.02)]);
    }
}
