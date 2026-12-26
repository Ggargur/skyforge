//! The sequences a model stores, run as its graph's state plays them
//! (`BGSGamebryoSequenceGenerator`).
//!
//! A sequence's text keys name events: the word on High Hrothgar's floor
//! leaves its state `Play` on `end`, which nothing but that sequence's
//! key is there to raise, and its script waits for it. So each key passed
//! is raised, one a line of its text (some hold several).
//! TODO(unverified): no public source says how the game raises them.
//!
//! Nothing here is saved: a graph started in the state it was left in
//! plays a sequence its state waits on from the start again, so that the
//! event still comes, and stands at the end of any other.

use std::sync::Arc;

use sky_nif::{Block, ExtraValue, Nif};
use sky_render::Playing;

/// The longest a sequence keeps its object's graph stepped. The longest
/// of the game's placed activators is a loop of 300 seconds (`WaterLoop`
/// of `seruinstemplepuzzle01.nif`), the next one of 85.
const MOST_SECONDS: f32 = 400.0;

/// Text keys kept of one sequence.
const MOST_KEYS: usize = 64;

/// One sequence of a model: when it has run, and its keys.
#[derive(Debug)]
pub(crate) struct Sequence {
    name: String,
    /// Seconds to its end or its last key, whichever is later.
    length: f32,
    /// Seconds of one turn of one that loops.
    period: Option<f32>,
    /// Seconds into it, and the event.
    keys: Vec<(f32, String)>,
}

impl Sequence {
    pub(crate) fn new(
        name: &str,
        seconds: f32,
        loops: bool,
        keys: impl IntoIterator<Item = (f32, String)>,
    ) -> Sequence {
        let sane = |t: f32| {
            if t.is_finite() {
                t.clamp(0.0, MOST_SECONDS)
            } else {
                0.0
            }
        };
        let keys: Vec<_> = keys
            .into_iter()
            .flat_map(|(t, text)| {
                let lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
                lines
                    .map(move |l| (sane(t), l.to_owned()))
                    .collect::<Vec<_>>()
            })
            .take(MOST_KEYS)
            .collect();
        let seconds = sane(seconds);
        Sequence {
            name: name.to_owned(),
            length: keys.iter().map(|k| k.0).fold(seconds, f32::max),
            period: (loops && seconds > 0.0).then_some(seconds),
            keys,
        }
    }
}

/// The sequences `nif` stores.
pub(crate) fn read(nif: &Nif) -> Vec<Sequence> {
    nif.blocks()
        .iter()
        .filter_map(|b| {
            let Block::Sequence(s) = b else {
                return None;
            };
            let keys = s.text_keys.and_then(|i| match nif.block(i) {
                Some(Block::ExtraData(e)) => match &e.value {
                    ExtraValue::TextKeys(k) => Some(k.as_slice()),
                    _ => None,
                },
                _ => None,
            });
            let speed = if s.frequency > 0.0 { s.frequency } else { 1.0 };
            let at = |t: f32| (t - s.start_time) / speed;
            Some(Sequence::new(
                s.name.as_deref()?,
                at(s.stop_time),
                s.cycle_type == 0,
                keys.unwrap_or_default()
                    .iter()
                    .filter_map(|(t, k)| Some((at(*t), k.clone()?))),
            ))
        })
        .collect()
}

#[derive(Debug, Clone, Copy)]
struct Running {
    sequence: usize,
    /// Seconds it has run.
    at: f32,
    /// Its keys at the start are still to be raised.
    fresh: bool,
}

/// The sequences one graph's state plays, and how far each is.
#[derive(Debug, Default)]
pub(crate) struct Clock {
    running: Vec<Running>,
}

impl Clock {
    /// Takes `names`, what the graph plays now: one that played already
    /// goes on, the others start. Whether that is not what played.
    pub(crate) fn follow(&mut self, all: &[Sequence], names: &[String]) -> bool {
        let next: Vec<Running> = names
            .iter()
            .filter_map(|n| all.iter().position(|s| s.name.eq_ignore_ascii_case(n)))
            .map(|sequence| {
                let old = self.running.iter().find(|r| r.sequence == sequence);
                old.copied().unwrap_or(Running {
                    sequence,
                    at: 0.0,
                    fresh: true,
                })
            })
            .collect();
        let same = next.iter().map(|r| r.sequence);
        let changed = !same.eq(self.running.iter().map(|r| r.sequence));
        self.running = next;
        changed
    }

    /// Runs `dt` seconds on; `keys` gets the events passed, each once.
    pub(crate) fn advance<'a>(&mut self, all: &'a [Sequence], dt: f32, keys: &mut Vec<&'a str>) {
        for r in &mut self.running {
            let Some(s) = all.get(r.sequence) else {
                continue;
            };
            // One just started is at its start, not `dt` into it.
            let (from, to) = if r.fresh {
                (-1.0, 0.0)
            } else {
                (r.at, r.at + dt)
            };
            (r.at, r.fresh) = (to, false);
            for (t, key) in &s.keys {
                let passed = match s.period {
                    // Which turn's pass of the key `x` seconds in is past.
                    Some(p) => {
                        let turn = |x: f32| ((x - t) / p).floor().max(-1.0);
                        turn(to) > turn(from)
                    }
                    None => from < *t && *t <= to,
                };
                if passed && !keys.contains(&key.as_str()) {
                    keys.push(key);
                }
            }
        }
    }

    /// Whether one has yet to run once.
    pub(crate) fn running(&self, all: &[Sequence]) -> bool {
        // One of no length still has its keys to raise.
        let short = |r: &Running| (all.get(r.sequence)).is_some_and(|s| r.fresh || r.at < s.length);
        self.running.iter().any(short)
    }

    /// Of a graph started where it was left: a sequence whose key `awaits`
    /// is to run again from its start, the others have run.
    pub(crate) fn resume(&mut self, all: &[Sequence], awaits: impl Fn(&str) -> bool) {
        for r in &mut self.running {
            let Some(s) = all.get(r.sequence) else {
                continue;
            };
            let again = s.keys.iter().any(|(_, k)| awaits(k));
            (r.at, r.fresh) = (if again { 0.0 } else { s.length }, again);
        }
    }

    /// What the scene plays.
    pub(crate) fn playing(&self, all: &[Sequence], cue: u32) -> Arc<Playing> {
        let running = |r: &Running| Some((all.get(r.sequence)?.name.clone(), r.at));
        let (sequences, at) = self.running.iter().filter_map(running).unzip();
        Arc::new(Playing { sequences, at, cue })
    }
}
