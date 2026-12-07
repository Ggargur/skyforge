//! The mixer: voices (decoded clips or streams) resampled, attenuated by
//! distance, panned and summed into interleaved stereo `f32`.
//!
//! The mixer runs on the output thread and takes [`Command`]s from the
//! engine through a channel; it never decodes (decoding is on loader and
//! stream threads) and never blocks. Gains are ramped across each block,
//! so position and volume changes do not click.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, TryRecvError};
use std::time::Instant;

use crate::clip::Clip;

pub type VoiceId = u64;

/// Distance attenuation: full volume up to `min`, silent from `max`, and a
/// five-point gain curve (`0..=1`) at evenly spaced distances in between
/// (the shape of a `SOPM` attenuation curve).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Attenuation {
    pub min: f32,
    pub max: f32,
    pub curve: [f32; 5],
}

impl Default for Attenuation {
    /// Roughly inverse-distance from 100 to 4000 units.
    fn default() -> Self {
        Attenuation {
            min: 100.0,
            max: 4000.0,
            curve: [1.0, 0.5, 0.25, 0.1, 0.0],
        }
    }
}

impl Attenuation {
    pub fn gain(&self, distance: f32) -> f32 {
        if distance.is_nan() || distance <= self.min {
            return self.curve[0];
        }
        if distance >= self.max || self.max <= self.min {
            return self.curve[4];
        }
        let t = (distance - self.min) / (self.max - self.min) * 4.0;
        let i = (t as usize).min(3);
        let f = t - i as f32;
        self.curve[i] + (self.curve[i + 1] - self.curve[i]) * f
    }
}

/// Where the sound is heard from. Skyrim space: Z up, units of ~1.43 cm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Listener {
    pub position: [f32; 3],
    pub forward: [f32; 3],
    pub up: [f32; 3],
}

impl Default for Listener {
    fn default() -> Self {
        Listener {
            position: [0.0; 3],
            forward: [0.0, 1.0, 0.0],
            up: [0.0, 0.0, 1.0],
        }
    }
}

/// How a voice plays.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayParams {
    /// Linear gain.
    pub volume: f32,
    /// Playback rate multiplier (1 = as authored).
    pub pitch: f32,
    pub looping: bool,
    /// World position; `None` plays it unpositioned (2D).
    pub position: Option<[f32; 3]>,
    pub attenuation: Attenuation,
    /// Category the voice belongs to (opaque; see [`Command::SetCategory`]).
    pub category: u32,
    /// Seconds to fade in from silence.
    pub fade_in: f32,
}

impl Default for PlayParams {
    fn default() -> Self {
        PlayParams {
            volume: 1.0,
            pitch: 1.0,
            looping: false,
            position: None,
            attenuation: Attenuation::default(),
            category: 0,
            fade_in: 0.0,
        }
    }
}

/// Decoded blocks of a stream, fed by a decode thread.
pub struct StreamSource {
    pub rx: Receiver<Vec<f32>>,
    pub channels: usize,
    pub sample_rate: u32,
    buf: Vec<f32>,
    /// Spent blocks go back to the decode thread for reuse.
    recycle: Option<SyncSender<Vec<f32>>>,
    /// Frame index of `buf[0]` in the stream.
    base: usize,
    /// The frame before `buf[0]` (for interpolation across blocks).
    prev: [f32; 2],
    ended: bool,
}

impl StreamSource {
    pub fn new(rx: Receiver<Vec<f32>>, channels: usize, sample_rate: u32) -> StreamSource {
        StreamSource {
            rx,
            channels: channels.clamp(1, 2),
            sample_rate,
            buf: Vec::new(),
            recycle: None,
            base: 0,
            prev: [0.0; 2],
            ended: false,
        }
    }

    /// Sends spent blocks to `tx` (the decode thread's pool) instead of
    /// freeing them on the output thread.
    pub fn with_recycle(mut self, tx: SyncSender<Vec<f32>>) -> StreamSource {
        self.recycle = Some(tx);
        self
    }

    fn buf_frames(&self) -> usize {
        self.buf.len() / self.channels
    }

    /// Makes frame `i` (and `i + 1`) available; false when it is not yet
    /// decoded (underrun) or the stream ended.
    fn ensure(&mut self, i: usize) -> bool {
        while i + 1 >= self.base + self.buf_frames() {
            if self.ended {
                return i < self.base + self.buf_frames();
            }
            match self.rx.try_recv() {
                Ok(block) => {
                    let n = self.buf_frames();
                    if n > 0 {
                        self.prev = frame_of(&self.buf, self.channels, n - 1);
                        self.base += n;
                    }
                    let spent = std::mem::replace(&mut self.buf, block);
                    if let Some(r) = self.recycle.as_ref().filter(|_| spent.capacity() > 0) {
                        let _ = r.try_send(spent);
                    }
                }
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => self.ended = true,
            }
        }
        true
    }

    fn frame(&self, i: usize) -> [f32; 2] {
        if i < self.base {
            self.prev
        } else if i - self.base < self.buf_frames() {
            frame_of(&self.buf, self.channels, i - self.base)
        } else {
            [0.0; 2]
        }
    }
}

fn frame_of(s: &[f32], channels: usize, i: usize) -> [f32; 2] {
    if channels == 1 {
        [s[i], s[i]]
    } else {
        [s[i * channels], s[i * channels + 1]]
    }
}

/// What a voice plays.
pub enum Source {
    Clip(Arc<Clip>),
    Stream(Box<StreamSource>),
}

impl Source {
    fn rate(&self) -> u32 {
        match self {
            Source::Clip(c) => c.sample_rate,
            Source::Stream(s) => s.sample_rate,
        }
    }
}

/// Messages from the engine to the mixer.
pub enum Command {
    Play {
        id: VoiceId,
        source: Source,
        params: PlayParams,
    },
    /// Stop after fading out over `fade` seconds (0: at once).
    Stop {
        id: VoiceId,
        fade: f32,
    },
    SetPosition {
        id: VoiceId,
        position: [f32; 3],
    },
    SetVolume {
        id: VoiceId,
        volume: f32,
    },
    SetListener(Listener),
    /// Volume and pause state of every voice of `category`.
    SetCategory {
        category: u32,
        volume: f32,
        paused: bool,
    },
    StopAll,
}

/// Messages from the mixer to the engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MixEvent {
    /// The voice ended (or was stopped) and is gone.
    Finished(VoiceId),
}

/// Rendering cost, shared with the engine.
#[derive(Debug, Default)]
pub struct MixStats {
    pub blocks: AtomicU64,
    pub frames: AtomicU64,
    pub nanos: AtomicU64,
    pub max_nanos: AtomicU64,
    pub voices: AtomicU64,
    pub underruns: AtomicU64,
    /// The sound device failed after it started; mixing goes on without
    /// output.
    pub device_lost: AtomicBool,
}

#[derive(Debug, Clone, Copy)]
struct Category {
    volume: f32,
    paused: bool,
}

struct Voice {
    id: VoiceId,
    source: Source,
    params: PlayParams,
    /// Position in source frames.
    pos: f64,
    /// Envelope (fades) and its per-output-frame step.
    env: f32,
    env_step: f32,
    stopping: bool,
    /// Gains used at the end of the last block.
    last: [f32; 2],
    started: bool,
}

pub struct Mixer {
    rate: u32,
    voices: Vec<Voice>,
    listener: Listener,
    categories: HashMap<u32, Category>,
    rx: Receiver<Command>,
    events: Sender<MixEvent>,
    stats: Arc<MixStats>,
    /// Where finished voices' sources go to be freed off this thread.
    trash: Option<Sender<Source>>,
    /// Per-block scratch, kept so rendering does not allocate.
    gains_scratch: Vec<[f32; 2]>,
    finished: Vec<VoiceId>,
}

/// Voices preallocated for (more grow the list once).
const VOICES: usize = 256;

impl Mixer {
    pub fn new(
        rate: u32,
        rx: Receiver<Command>,
        events: Sender<MixEvent>,
        stats: Arc<MixStats>,
    ) -> Mixer {
        Mixer {
            rate: rate.max(1),
            voices: Vec::with_capacity(VOICES),
            listener: Listener::default(),
            categories: HashMap::new(),
            rx,
            events,
            stats,
            trash: None,
            gains_scratch: Vec::with_capacity(VOICES),
            finished: Vec::with_capacity(VOICES),
        }
    }

    /// Sends the sources of finished voices to `tx` to be dropped there
    /// (a last clip reference can free megabytes).
    pub fn with_trash(mut self, tx: Sender<Source>) -> Mixer {
        self.trash = Some(tx);
        self
    }

    fn discard(&self, source: Source) {
        if let Some(t) = &self.trash {
            let _ = t.send(source);
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.rate
    }

    fn apply(&mut self, c: Command) {
        match c {
            Command::Play { id, source, params } => {
                let (env, env_step) = if params.fade_in > 0.0 {
                    (0.0, 1.0 / (params.fade_in * self.rate as f32))
                } else {
                    (1.0, 0.0)
                };
                self.voices.push(Voice {
                    id,
                    source,
                    params,
                    pos: 0.0,
                    env,
                    env_step,
                    stopping: false,
                    last: [0.0; 2],
                    started: false,
                });
            }
            Command::Stop { id, fade } => {
                let rate = self.rate as f32;
                for v in self.voices.iter_mut().filter(|v| v.id == id) {
                    v.stopping = true;
                    v.env_step = if fade > 0.0 {
                        -v.env.max(1e-3) / (fade * rate)
                    } else {
                        -1.0
                    };
                }
            }
            Command::SetPosition { id, position } => {
                for v in self.voices.iter_mut().filter(|v| v.id == id) {
                    v.params.position = Some(position);
                }
            }
            Command::SetVolume { id, volume } => {
                for v in self.voices.iter_mut().filter(|v| v.id == id) {
                    v.params.volume = volume;
                }
            }
            Command::SetListener(l) => self.listener = l,
            Command::SetCategory {
                category,
                volume,
                paused,
            } => {
                self.categories
                    .insert(category, Category { volume, paused });
            }
            Command::StopAll => {
                while let Some(v) = self.voices.pop() {
                    let _ = self.events.send(MixEvent::Finished(v.id));
                    self.discard(v.source);
                }
            }
        }
    }

    /// Left/right gains of a voice for the current listener.
    fn gains(&self, v: &Voice) -> [f32; 2] {
        let cat = self
            .categories
            .get(&v.params.category)
            .map_or(1.0, |c| c.volume);
        let base = v.params.volume * cat;
        let Some(p) = v.params.position else {
            return [base, base];
        };
        let l = &self.listener;
        let d = [
            p[0] - l.position[0],
            p[1] - l.position[1],
            p[2] - l.position[2],
        ];
        let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        let g = base * v.params.attenuation.gain(dist);
        // Pan by the azimuth against the listener's right vector; sources
        // inside the minimum distance fade toward the centre.
        let right = cross(l.forward, l.up);
        let rn = (right[0] * right[0] + right[1] * right[1] + right[2] * right[2]).sqrt();
        let pan = if dist > 1e-3 && rn > 1e-6 {
            let s = (d[0] * right[0] + d[1] * right[1] + d[2] * right[2]) / (dist * rn);
            let near = (dist / v.params.attenuation.min.max(1.0)).min(1.0);
            s.clamp(-1.0, 1.0) * near
        } else {
            0.0
        };
        // Equal-power pan law.
        let a = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
        [
            g * a.cos() * std::f32::consts::SQRT_2,
            g * a.sin() * std::f32::consts::SQRT_2,
        ]
    }

    /// Renders `out.len() / 2` stereo frames (interleaved), replacing `out`.
    pub fn render(&mut self, out: &mut [f32]) {
        let t0 = Instant::now();
        while let Ok(c) = self.rx.try_recv() {
            self.apply(c);
        }
        out.fill(0.0);
        let frames = out.len() / 2;
        let mut finished = std::mem::take(&mut self.finished);
        finished.clear();
        let mut underruns = 0u64;
        let mut gains = std::mem::take(&mut self.gains_scratch);
        gains.clear();
        gains.extend(self.voices.iter().map(|v| self.gains(v)));
        for (v, &target) in self.voices.iter_mut().zip(&gains) {
            if self
                .categories
                .get(&v.params.category)
                .is_some_and(|c| c.paused)
            {
                continue;
            }
            if !v.started {
                v.last = target;
                v.started = true;
            }
            let step = f64::from(v.source.rate()) * f64::from(v.params.pitch.max(0.01))
                / f64::from(self.rate);
            let positional = v.params.position.is_some();
            let mut done = false;
            for f in 0..frames {
                let k = (f + 1) as f32 / frames as f32;
                let gl = v.last[0] + (target[0] - v.last[0]) * k;
                let gr = v.last[1] + (target[1] - v.last[1]) * k;
                let i = v.pos as usize;
                let frac = (v.pos - i as f64) as f32;
                let (a, b) = match &mut v.source {
                    Source::Clip(c) => {
                        let n = c.frames();
                        let ch = usize::from(c.channels).clamp(1, 2);
                        if n == 0 || (i >= n && !v.params.looping) {
                            done = true;
                            break;
                        }
                        let i = i % n;
                        let j = if i + 1 < n {
                            i + 1
                        } else if v.params.looping {
                            0
                        } else {
                            i
                        };
                        (frame_of(&c.samples, ch, i), frame_of(&c.samples, ch, j))
                    }
                    Source::Stream(s) => {
                        if !s.ensure(i) {
                            if s.ended {
                                done = true;
                            } else {
                                underruns += 1;
                            }
                            break;
                        }
                        (s.frame(i), s.frame(i + 1))
                    }
                };
                let mut l = a[0] + (b[0] - a[0]) * frac;
                let mut r = a[1] + (b[1] - a[1]) * frac;
                if positional {
                    let m = 0.5 * (l + r);
                    l = m;
                    r = m;
                }
                out[2 * f] += l * gl * v.env;
                out[2 * f + 1] += r * gr * v.env;
                v.env = (v.env + v.env_step).clamp(0.0, 1.0);
                if v.env_step > 0.0 && v.env >= 1.0 {
                    v.env_step = 0.0;
                }
                if v.stopping && v.env <= 0.0 {
                    done = true;
                    break;
                }
                v.pos += step;
                if let Source::Clip(c) = &v.source {
                    let n = c.frames() as f64;
                    if v.params.looping && v.pos >= n && n > 0.0 {
                        v.pos -= n;
                    }
                }
            }
            v.last = target;
            if done {
                finished.push(v.id);
            }
        }
        self.gains_scratch = gains;
        if !finished.is_empty() {
            let mut i = 0;
            while i < self.voices.len() {
                if finished.contains(&self.voices[i].id) {
                    let v = self.voices.swap_remove(i);
                    let _ = self.events.send(MixEvent::Finished(v.id));
                    self.discard(v.source);
                } else {
                    i += 1;
                }
            }
        }
        self.finished = finished;
        let ns = t0.elapsed().as_nanos() as u64;
        let s = &self.stats;
        s.blocks.fetch_add(1, Ordering::Relaxed);
        s.frames.fetch_add(frames as u64, Ordering::Relaxed);
        s.nanos.fetch_add(ns, Ordering::Relaxed);
        s.max_nanos.fetch_max(ns, Ordering::Relaxed);
        s.voices.store(self.voices.len() as u64, Ordering::Relaxed);
        s.underruns.fetch_add(underruns, Ordering::Relaxed);
    }
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{channel, sync_channel};

    fn mixer(rate: u32) -> (Mixer, Sender<Command>, Receiver<MixEvent>) {
        let (tx, rx) = channel();
        let (etx, erx) = channel();
        (Mixer::new(rate, rx, etx, Arc::default()), tx, erx)
    }

    fn clip(rate: u32, channels: u16, samples: Vec<f32>) -> Source {
        Source::Clip(Arc::new(Clip {
            sample_rate: rate,
            channels,
            samples,
        }))
    }

    fn render(m: &mut Mixer, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames * 2];
        m.render(&mut out);
        out
    }

    #[test]
    fn attenuation_curve_is_piecewise_linear() {
        let a = Attenuation {
            min: 100.0,
            max: 500.0,
            curve: [1.0, 0.7, 0.35, 0.15, 0.0],
        };
        assert_eq!(a.gain(0.0), 1.0);
        assert_eq!(a.gain(100.0), 1.0);
        assert!((a.gain(200.0) - 0.7).abs() < 1e-6);
        assert!((a.gain(250.0) - 0.525).abs() < 1e-6);
        assert_eq!(a.gain(500.0), 0.0);
        assert_eq!(a.gain(1e9), 0.0);
        assert_eq!(a.gain(f32::NAN), 1.0);
    }

    #[test]
    fn a_2d_mono_clip_plays_once_at_its_volume_then_finishes() {
        let (mut m, tx, ev) = mixer(100);
        tx.send(Command::Play {
            id: 7,
            source: clip(100, 1, vec![0.5; 30]),
            params: PlayParams {
                volume: 0.5,
                ..Default::default()
            },
        })
        .unwrap();
        let out = render(&mut m, 20);
        assert!(out.iter().all(|&s| (s - 0.25).abs() < 1e-6), "{out:?}");
        assert!(ev.try_recv().is_err());
        let out = render(&mut m, 20);
        assert!((out[0] - 0.25).abs() < 1e-6 && out[2 * 10] == 0.0);
        assert_eq!(ev.try_recv(), Ok(MixEvent::Finished(7)));
    }

    #[test]
    fn finished_sources_are_freed_off_the_output_thread() {
        let (m, tx, ev) = mixer(100);
        let (ttx, trash) = channel();
        let mut m = m.with_trash(ttx);
        let samples = Arc::new(Clip {
            sample_rate: 100,
            channels: 1,
            samples: vec![0.5; 10],
        });
        tx.send(Command::Play {
            id: 1,
            source: Source::Clip(samples.clone()),
            params: PlayParams::default(),
        })
        .unwrap();
        drop(samples);
        render(&mut m, 20);
        assert_eq!(ev.try_recv(), Ok(MixEvent::Finished(1)));
        let Ok(Source::Clip(c)) = trash.try_recv() else {
            panic!("the source goes to the trash")
        };
        assert_eq!(Arc::strong_count(&c), 1, "the last reference left");
    }

    #[test]
    fn spent_stream_blocks_go_back_to_the_decoder() {
        let (mut m, tx, _ev) = mixer(100);
        let (btx, brx) = sync_channel(4);
        let (back, pool) = sync_channel(4);
        let s = StreamSource::new(brx, 1, 100).with_recycle(back);
        btx.send(vec![0.5; 10]).unwrap();
        btx.send(vec![0.5; 10]).unwrap();
        tx.send(Command::Play {
            id: 1,
            source: Source::Stream(Box::new(s)),
            params: PlayParams::default(),
        })
        .unwrap();
        render(&mut m, 15);
        assert_eq!(pool.try_recv().map(|b| b.len()), Ok(10));
    }

    #[test]
    fn resamples_by_source_rate_and_pitch() {
        let (mut m, tx, ev) = mixer(100);
        let ramp: Vec<f32> = (0..50).map(|i| i as f32 / 100.0).collect();
        tx.send(Command::Play {
            id: 1,
            source: clip(50, 1, ramp),
            params: PlayParams {
                pitch: 2.0,
                ..Default::default()
            },
        })
        .unwrap();
        // 50 Hz at pitch 2 against a 100 Hz output: one source frame per
        // output frame.
        let out = render(&mut m, 50);
        assert!((out[2 * 10] - 0.10).abs() < 1e-6);
        assert!((out[2 * 49] - 0.49).abs() < 1e-6);
        render(&mut m, 2);
        assert_eq!(ev.try_recv(), Ok(MixEvent::Finished(1)));
        // Half speed interpolates.
        tx.send(Command::Play {
            id: 2,
            source: clip(50, 1, vec![0.0, 1.0, 0.0]),
            params: PlayParams::default(),
        })
        .unwrap();
        let out = render(&mut m, 3);
        assert_eq!([out[0], out[2], out[4]], [0.0, 0.5, 1.0]);
    }

    #[test]
    fn loops_until_stopped_with_a_fade() {
        let (mut m, tx, ev) = mixer(100);
        tx.send(Command::Play {
            id: 3,
            source: clip(100, 1, vec![1.0; 7]),
            params: PlayParams {
                looping: true,
                ..Default::default()
            },
        })
        .unwrap();
        let out = render(&mut m, 100);
        assert!(out.iter().all(|&s| (s - 1.0).abs() < 1e-6));
        tx.send(Command::Stop { id: 3, fade: 0.1 }).unwrap();
        let out = render(&mut m, 100);
        assert!(out[0] > 0.8 && out[2 * 5] < out[0]);
        assert_eq!(out[2 * 50], 0.0, "silent after the 10-frame fade");
        assert_eq!(ev.try_recv(), Ok(MixEvent::Finished(3)));
    }

    #[test]
    fn positional_voices_attenuate_and_pan() {
        let (mut m, tx, _ev) = mixer(100);
        tx.send(Command::SetListener(Listener::default())).unwrap();
        // Listener at the origin looking +Y, Z up: +X is to the right.
        let play = |id, pos: [f32; 3]| Command::Play {
            id,
            source: clip(100, 1, vec![1.0; 1000]),
            params: PlayParams {
                position: Some(pos),
                attenuation: Attenuation {
                    min: 10.0,
                    max: 1000.0,
                    curve: [1.0, 0.5, 0.25, 0.1, 0.0],
                },
                ..Default::default()
            },
        };
        tx.send(play(1, [500.0, 0.0, 0.0])).unwrap();
        let out = render(&mut m, 4);
        assert!(out[1] > 0.3 && out[0] < 1e-6, "right only: {out:?}");
        tx.send(Command::StopAll).unwrap();
        tx.send(play(2, [0.0, 5.0, 0.0])).unwrap();
        let out = render(&mut m, 4);
        assert!(
            (out[0] - 1.0).abs() < 1e-5 && (out[1] - 1.0).abs() < 1e-5,
            "{out:?}"
        );
        tx.send(Command::StopAll).unwrap();
        tx.send(play(3, [-2000.0, 0.0, 0.0])).unwrap();
        assert!(render(&mut m, 4).iter().all(|&s| s == 0.0));
    }

    #[test]
    fn moving_a_voice_ramps_its_gain_across_the_block() {
        let (mut m, tx, _ev) = mixer(100);
        tx.send(Command::Play {
            id: 1,
            source: clip(100, 1, vec![1.0; 1000]),
            params: PlayParams {
                position: Some([0.0, 0.0, 0.0]),
                ..Default::default()
            },
        })
        .unwrap();
        render(&mut m, 10);
        tx.send(Command::SetPosition {
            id: 1,
            position: [0.0, 1e6, 0.0],
        })
        .unwrap();
        let out = render(&mut m, 10);
        assert!(out[0] > 0.8 && out[0] < 1.0, "{}", out[0]);
        assert!(out[2 * 9].abs() < 1e-6);
    }

    #[test]
    fn categories_scale_and_pause() {
        let (mut m, tx, _ev) = mixer(100);
        tx.send(Command::Play {
            id: 1,
            source: clip(100, 2, vec![1.0, -1.0, 1.0, -1.0, 1.0, -1.0]),
            params: PlayParams {
                category: 9,
                ..Default::default()
            },
        })
        .unwrap();
        tx.send(Command::SetCategory {
            category: 9,
            volume: 0.5,
            paused: false,
        })
        .unwrap();
        assert_eq!(render(&mut m, 1), vec![0.5, -0.5]);
        tx.send(Command::SetCategory {
            category: 9,
            volume: 0.5,
            paused: true,
        })
        .unwrap();
        assert_eq!(render(&mut m, 1), vec![0.0, 0.0]);
        tx.send(Command::SetCategory {
            category: 9,
            volume: 1.0,
            paused: false,
        })
        .unwrap();
        assert_eq!(render(&mut m, 1), vec![1.0, -1.0], "paused, not advanced");
    }

    #[test]
    fn streams_play_across_blocks_and_wait_on_underrun() {
        let (mut m, tx, ev) = mixer(100);
        let (btx, brx) = sync_channel(4);
        btx.send(vec![0.1; 3]).unwrap();
        tx.send(Command::Play {
            id: 4,
            source: Source::Stream(Box::new(StreamSource::new(brx, 1, 100))),
            params: PlayParams::default(),
        })
        .unwrap();
        let out = render(&mut m, 5);
        assert!((out[0] - 0.1).abs() < 1e-6);
        assert_eq!(out[2 * 4], 0.0, "underrun: silence");
        btx.send(vec![0.2; 3]).unwrap();
        drop(btx);
        let out = render(&mut m, 8);
        assert!(out.chunks(2).any(|f| (f[0] - 0.2).abs() < 1e-6));
        assert_eq!(ev.try_recv(), Ok(MixEvent::Finished(4)));
    }
}
