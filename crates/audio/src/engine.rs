//! The engine: the game-thread face of the sound system.
//!
//! [`Engine::play`] returns at once; the file is read and decoded on
//! loader threads (short files whole, into a byte-budgeted cache; long
//! files streamed by a decode thread per voice), then handed to the mixer
//! on the output thread. [`Engine::update`] (once per frame) moves loaded
//! sounds to the mixer and reports finished voices.
//!
//! Output is a [`Backend`]: the sound device (feature `device`), a null
//! output that mixes in real time into nothing (headless runs, CI), or
//! manual rendering for tests.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::clip::{Clip, Decoder, probe};
use crate::mixer::{
    Command, Listener, MixEvent, MixStats, Mixer, PlayParams, Source, StreamSource, VoiceId,
};

/// Reads a file by path (from the VFS); `None` when missing.
pub type Reader = Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

/// Where the mix goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backend {
    /// The default sound device; falls back to [`Backend::Null`] when
    /// there is none or the `device` feature is off.
    Device,
    /// Mixes in real time on a thread and discards the result.
    Null,
    /// Nothing runs on its own: [`Engine::render`] mixes on demand.
    Manual,
}

#[derive(Debug, Clone)]
pub struct EngineConfig {
    pub backend: Backend,
    /// Output rate for the null and manual backends.
    pub sample_rate: u32,
    /// Decoded clips kept for reuse, in bytes.
    pub cache_bytes: usize,
    /// Files longer than this stream instead of decoding whole.
    pub stream_seconds: f64,
    pub loader_threads: usize,
}

impl Default for EngineConfig {
    fn default() -> Self {
        EngineConfig {
            backend: Backend::Device,
            sample_rate: 48_000,
            cache_bytes: 96 << 20,
            stream_seconds: 12.0,
            loader_threads: 2,
        }
    }
}

/// What [`Engine::update`] reports.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The voice ended or was stopped.
    Finished(VoiceId),
    /// The file could not be read or decoded; the voice is gone.
    Failed(VoiceId, String),
}

/// Engine counters (the mixer's are rendering cost on the output thread).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EngineStats {
    pub backend: Option<Backend>,
    pub sample_rate: u32,
    pub voices: usize,
    pub mixed_blocks: u64,
    pub mixed_frames: u64,
    pub mix_time: Duration,
    pub mix_max: Duration,
    pub underruns: u64,
    pub decoded_files: u64,
    pub decode_time: Duration,
    pub decode_max: Duration,
    pub streams: u64,
    pub cache_bytes: usize,
    pub cache_hits: u64,
    pub failures: u64,
}

impl EngineStats {
    /// Mixing cost as a fraction of real time (0.01 = 1% of one core).
    pub fn mix_load(&self) -> f64 {
        if self.mixed_frames == 0 || self.sample_rate == 0 {
            return 0.0;
        }
        self.mix_time.as_secs_f64() / (self.mixed_frames as f64 / f64::from(self.sample_rate))
    }
}

enum Loaded {
    Clip(Arc<Clip>, Duration),
    Stream(Arc<[u8]>),
    Failed(String),
}

struct Job {
    path: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Loading,
    Playing,
}

struct Pending {
    id: VoiceId,
    params: PlayParams,
}

pub struct Engine {
    config: EngineConfig,
    backend: Backend,
    sample_rate: u32,
    tx: Sender<Command>,
    events: Receiver<MixEvent>,
    mix_stats: Arc<MixStats>,
    /// The mixer when it runs on the caller ([`Backend::Manual`]).
    manual: Option<Mixer>,
    output: Option<Output>,
    jobs: Option<Sender<Job>>,
    loaded: Receiver<(String, Loaded)>,
    loaders: Vec<JoinHandle<()>>,
    waiting: HashMap<String, Vec<Pending>>,
    voices: HashMap<VoiceId, State>,
    cache: HashMap<String, (Arc<Clip>, u64)>,
    cache_size: usize,
    tick: u64,
    next_id: VoiceId,
    stats: EngineStats,
    /// Voices of the current loop step that stopped before playing.
    stopped_early: Vec<VoiceId>,
}

/// A running output (thread or device stream holder).
struct Output {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Output {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Engine {
    pub fn new(config: EngineConfig, reader: Reader) -> Engine {
        let (mut tx, rx) = channel();
        let (etx, events) = channel();
        let mix_stats = Arc::new(MixStats::default());
        let mut backend = config.backend;
        let mut sample_rate = config.sample_rate;
        let mut manual = None;
        let mut output = None;
        let mut rx = Some(rx);
        if backend == Backend::Device {
            match device_output(rx.take().unwrap(), etx.clone(), mix_stats.clone()) {
                Ok((o, rate)) => {
                    output = Some(o);
                    sample_rate = rate;
                }
                Err(e) => {
                    eprintln!("audio: no sound device ({e}); using the null output");
                    let (t, r) = channel();
                    tx = t;
                    rx = Some(r);
                    backend = Backend::Null;
                }
            }
        }
        match backend {
            Backend::Null => {
                let m = Mixer::new(sample_rate, rx.take().unwrap(), etx, mix_stats.clone());
                output = Some(null_output(m));
            }
            Backend::Manual => {
                manual = Some(Mixer::new(
                    sample_rate,
                    rx.take().unwrap(),
                    etx,
                    mix_stats.clone(),
                ));
            }
            Backend::Device => {}
        }
        let (jobs_tx, jobs_rx) = channel::<Job>();
        let jobs_rx = Arc::new(Mutex::new(jobs_rx));
        let (done_tx, loaded) = channel();
        let loaders = (0..config.loader_threads.max(1))
            .map(|i| {
                let jobs = jobs_rx.clone();
                let done = done_tx.clone();
                let reader = reader.clone();
                let stream_seconds = config.stream_seconds;
                std::thread::Builder::new()
                    .name(format!("audio-load-{i}"))
                    .spawn(move || loader(jobs, done, reader, stream_seconds))
                    .expect("spawn audio loader")
            })
            .collect();
        Engine {
            stats: EngineStats {
                backend: Some(backend),
                sample_rate,
                ..Default::default()
            },
            config,
            backend,
            sample_rate,
            tx,
            events,
            mix_stats,
            manual,
            output,
            jobs: Some(jobs_tx),
            loaded,
            loaders,
            waiting: HashMap::new(),
            voices: HashMap::new(),
            cache: HashMap::new(),
            cache_size: 0,
            tick: 0,
            next_id: 1,
            stopped_early: Vec::new(),
        }
    }

    /// The backend in use (after any fallback).
    pub fn backend(&self) -> Backend {
        self.backend
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Starts `path` (a VFS path such as `sound/fx/foo.wav`); it plays once
    /// loaded. The id stays valid until [`Event::Finished`]/`Failed`.
    pub fn play(&mut self, path: &str, params: PlayParams) -> VoiceId {
        let id = self.next_id;
        self.next_id += 1;
        let key = path.to_ascii_lowercase();
        self.tick += 1;
        if let Some((clip, used)) = self.cache.get_mut(&key) {
            *used = self.tick;
            let source = Source::Clip(clip.clone());
            self.stats.cache_hits += 1;
            self.voices.insert(id, State::Playing);
            let _ = self.tx.send(Command::Play { id, source, params });
            return id;
        }
        self.voices.insert(id, State::Loading);
        let first = !self.waiting.contains_key(&key);
        self.waiting
            .entry(key.clone())
            .or_default()
            .push(Pending { id, params });
        if first && let Some(jobs) = &self.jobs {
            let _ = jobs.send(Job { path: key });
        }
        id
    }

    /// Stops a voice, fading out over `fade` seconds.
    pub fn stop(&mut self, id: VoiceId, fade: f32) {
        match self.voices.get(&id) {
            Some(State::Playing) => {
                let _ = self.tx.send(Command::Stop { id, fade });
            }
            Some(State::Loading) => {
                for list in self.waiting.values_mut() {
                    list.retain(|p| p.id != id);
                }
                self.voices.remove(&id);
                self.stopped_early.push(id);
            }
            None => {}
        }
    }

    pub fn set_position(&mut self, id: VoiceId, position: [f32; 3]) {
        if let Some(p) = self.pending_mut(id) {
            p.params.position = Some(position);
        } else {
            let _ = self.tx.send(Command::SetPosition { id, position });
        }
    }

    pub fn set_volume(&mut self, id: VoiceId, volume: f32) {
        if let Some(p) = self.pending_mut(id) {
            p.params.volume = volume;
        } else {
            let _ = self.tx.send(Command::SetVolume { id, volume });
        }
    }

    fn pending_mut(&mut self, id: VoiceId) -> Option<&mut Pending> {
        if self.voices.get(&id) != Some(&State::Loading) {
            return None;
        }
        self.waiting
            .values_mut()
            .flat_map(|l| l.iter_mut())
            .find(|p| p.id == id)
    }

    pub fn set_listener(&mut self, listener: Listener) {
        let _ = self.tx.send(Command::SetListener(listener));
    }

    pub fn set_category(&mut self, category: u32, volume: f32, paused: bool) {
        let _ = self.tx.send(Command::SetCategory {
            category,
            volume,
            paused,
        });
    }

    /// Whether the voice is loading or playing.
    pub fn is_active(&self, id: VoiceId) -> bool {
        self.voices.contains_key(&id)
    }

    pub fn active_voices(&self) -> usize {
        self.voices.len()
    }

    /// Moves loaded sounds to the mixer and collects finished voices.
    pub fn update(&mut self) -> Vec<Event> {
        let mut out: Vec<Event> = self.stopped_early.drain(..).map(Event::Finished).collect();
        while let Ok((key, loaded)) = self.loaded.try_recv() {
            let waiting = self.waiting.remove(&key).unwrap_or_default();
            match loaded {
                Loaded::Clip(clip, took) => {
                    self.stats.decoded_files += 1;
                    self.stats.decode_time += took;
                    self.stats.decode_max = self.stats.decode_max.max(took);
                    self.tick += 1;
                    self.cache_size += clip.bytes();
                    self.cache.insert(key, (clip.clone(), self.tick));
                    self.evict();
                    for p in waiting {
                        self.start(p, Source::Clip(clip.clone()));
                    }
                }
                Loaded::Stream(bytes) => {
                    for p in waiting {
                        match spawn_stream(bytes.clone(), p.params.looping) {
                            Ok(s) => {
                                self.stats.streams += 1;
                                let mut params = p.params;
                                params.looping = false; // The stream thread loops.
                                self.start(
                                    Pending { id: p.id, params },
                                    Source::Stream(Box::new(s)),
                                );
                            }
                            Err(e) => {
                                self.stats.failures += 1;
                                self.voices.remove(&p.id);
                                out.push(Event::Failed(p.id, e));
                            }
                        }
                    }
                }
                Loaded::Failed(e) => {
                    for p in waiting {
                        self.stats.failures += 1;
                        self.voices.remove(&p.id);
                        out.push(Event::Failed(p.id, format!("{key}: {e}")));
                    }
                }
            }
        }
        while let Ok(MixEvent::Finished(id)) = self.events.try_recv() {
            if self.voices.remove(&id).is_some() {
                out.push(Event::Finished(id));
            }
        }
        out
    }

    fn start(&mut self, p: Pending, source: Source) {
        if self.voices.get(&p.id) != Some(&State::Loading) {
            return;
        }
        self.voices.insert(p.id, State::Playing);
        let _ = self.tx.send(Command::Play {
            id: p.id,
            source,
            params: p.params,
        });
    }

    fn evict(&mut self) {
        while self.cache_size > self.config.cache_bytes && self.cache.len() > 1 {
            let Some(oldest) = self
                .cache
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some((c, _)) = self.cache.remove(&oldest) {
                self.cache_size -= c.bytes();
            }
        }
    }

    /// Mixes `frames` stereo frames now ([`Backend::Manual`] only; other
    /// backends return silence).
    pub fn render(&mut self, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0; frames * 2];
        if let Some(m) = &mut self.manual {
            m.render(&mut out);
        }
        out
    }

    /// Waits until every requested load has finished (tests, tools).
    pub fn wait_loaded(&mut self, timeout: Duration) -> Vec<Event> {
        let end = Instant::now() + timeout;
        let mut events = Vec::new();
        loop {
            events.extend(self.update());
            if self.waiting.is_empty() || Instant::now() > end {
                return events;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    pub fn stats(&self) -> EngineStats {
        let m = &self.mix_stats;
        EngineStats {
            voices: m.voices.load(Ordering::Relaxed) as usize,
            mixed_blocks: m.blocks.load(Ordering::Relaxed),
            mixed_frames: m.frames.load(Ordering::Relaxed),
            mix_time: Duration::from_nanos(m.nanos.load(Ordering::Relaxed)),
            mix_max: Duration::from_nanos(m.max_nanos.load(Ordering::Relaxed)),
            underruns: m.underruns.load(Ordering::Relaxed),
            cache_bytes: self.cache_size,
            ..self.stats.clone()
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::StopAll);
        self.output = None;
        self.jobs = None;
        for t in self.loaders.drain(..) {
            let _ = t.join();
        }
    }
}

fn loader(
    jobs: Arc<Mutex<Receiver<Job>>>,
    done: Sender<(String, Loaded)>,
    reader: Reader,
    stream_seconds: f64,
) {
    loop {
        let job = {
            let rx = jobs.lock().unwrap_or_else(|e| e.into_inner());
            rx.recv()
        };
        let Ok(job) = job else { return };
        let t = Instant::now();
        let result = match reader(&job.path) {
            None => Loaded::Failed("file not found".into()),
            Some(bytes) => match probe(&bytes) {
                Err(e) => Loaded::Failed(e.to_string()),
                Ok(info) if info.seconds() > stream_seconds => Loaded::Stream(Arc::from(bytes)),
                Ok(_) => match crate::clip::decode(&bytes) {
                    Ok(c) => Loaded::Clip(Arc::new(c), t.elapsed()),
                    Err(e) => Loaded::Failed(e.to_string()),
                },
            },
        };
        if done.send((job.path, result)).is_err() {
            return;
        }
    }
}

/// Frames per block a stream thread sends.
const STREAM_BLOCK: usize = 4096;
/// Blocks a stream thread decodes ahead (~0.7 s at 44.1 kHz).
const STREAM_AHEAD: usize = 8;

/// Starts a decode thread for one voice; it ends when the voice is gone.
fn spawn_stream(bytes: Arc<[u8]>, looping: bool) -> Result<StreamSource, String> {
    let mut dec = Decoder::open(bytes).map_err(|e| e.to_string())?;
    let (channels, rate) = (dec.channels(), dec.sample_rate());
    let (tx, rx) = sync_channel::<Vec<f32>>(STREAM_AHEAD);
    std::thread::Builder::new()
        .name("audio-stream".into())
        .spawn(move || {
            let mut block = Vec::with_capacity(STREAM_BLOCK * channels * 2);
            let mut produced_any = false;
            loop {
                match dec.next_block(&mut block) {
                    Ok(true) => produced_any = true,
                    Ok(false) if looping && produced_any => dec.restart(),
                    Ok(false) | Err(_) => break,
                }
                if block.len() >= STREAM_BLOCK * channels {
                    let full = std::mem::replace(
                        &mut block,
                        Vec::with_capacity(STREAM_BLOCK * channels * 2),
                    );
                    if tx.send(full).is_err() {
                        return;
                    }
                }
            }
            if !block.is_empty() {
                let _ = tx.send(block);
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(StreamSource::new(rx, channels, rate))
}

/// Block length of the null output.
const NULL_BLOCK: Duration = Duration::from_millis(10);

fn null_output(mut mixer: Mixer) -> Output {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let thread = std::thread::Builder::new()
        .name("audio-null".into())
        .spawn(move || {
            let rate = f64::from(mixer.sample_rate());
            let start = Instant::now();
            let mut mixed = 0u64;
            let mut buf = Vec::new();
            while !flag.load(Ordering::Relaxed) {
                let due = (start.elapsed().as_secs_f64() * rate) as u64;
                // Catch up in blocks of at most 10 ms (after a stall, at
                // most 100 ms is mixed; the rest is skipped).
                let want = due.saturating_sub(mixed).min((rate * 0.1) as u64);
                mixed = mixed.max(due - want);
                if want > 0 {
                    buf.resize(want as usize * 2, 0.0);
                    mixer.render(&mut buf);
                    mixed += want;
                }
                std::thread::sleep(NULL_BLOCK);
            }
        })
        .expect("spawn audio null output");
    Output {
        stop,
        thread: Some(thread),
    }
}

type DeviceResult = Result<(Output, u32), String>;

#[cfg(not(feature = "device"))]
fn device_output(_: Receiver<Command>, _: Sender<MixEvent>, _: Arc<MixStats>) -> DeviceResult {
    Err("built without the `device` feature".into())
}

#[cfg(feature = "device")]
fn device_output(
    rx: Receiver<Command>,
    events: Sender<MixEvent>,
    stats: Arc<MixStats>,
) -> DeviceResult {
    crate::device::open(rx, events, stats).map(|(stop, thread, rate)| {
        (
            Output {
                stop,
                thread: Some(thread),
            },
            rate,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::riff::riff;

    fn wav(samples: &[i16], rate: u32) -> Vec<u8> {
        let mut f = Vec::new();
        f.extend(1u16.to_le_bytes());
        f.extend(1u16.to_le_bytes());
        f.extend(rate.to_le_bytes());
        f.extend((rate * 2).to_le_bytes());
        f.extend(2u16.to_le_bytes());
        f.extend(16u16.to_le_bytes());
        let d: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        riff(b"WAVE", &[(b"fmt ", &f), (b"data", &d)])
    }

    fn files() -> Reader {
        Arc::new(|p: &str| match p {
            "sound/a.wav" => Some(wav(&[16384; 100], 100)),
            "sound/long.wav" => Some(wav(&[8192; 2000], 100)),
            "sound/bad.wav" => Some(b"RIFF....WAVEjunk".to_vec()),
            _ => None,
        })
    }

    fn manual(stream_seconds: f64) -> Engine {
        Engine::new(
            EngineConfig {
                backend: Backend::Manual,
                sample_rate: 100,
                stream_seconds,
                ..Default::default()
            },
            files(),
        )
    }

    #[test]
    fn plays_a_loaded_clip_then_reports_it_finished() {
        let mut e = manual(10.0);
        let id = e.play("Sound/A.wav", PlayParams::default());
        assert!(e.is_active(id));
        assert!(e.wait_loaded(Duration::from_secs(5)).is_empty());
        let out = e.render(50);
        assert!((out[0] - 0.5).abs() < 1e-6);
        e.render(60);
        assert_eq!(e.update(), vec![Event::Finished(id)]);
        assert!(!e.is_active(id));
        // A second play hits the cache and starts at once.
        let id2 = e.play("sound/a.wav", PlayParams::default());
        assert!((e.render(1)[0] - 0.5).abs() < 1e-6);
        let s = e.stats();
        assert_eq!((s.decoded_files, s.cache_hits), (1, 1));
        assert_eq!(s.cache_bytes, 400);
        assert!(e.is_active(id2));
    }

    #[test]
    fn missing_and_broken_files_fail_their_voices() {
        let mut e = manual(10.0);
        let a = e.play("sound/none.wav", PlayParams::default());
        let b = e.play("sound/bad.wav", PlayParams::default());
        let ev = e.wait_loaded(Duration::from_secs(5));
        assert_eq!(ev.len(), 2);
        assert!(
            ev.iter()
                .any(|x| matches!(x, Event::Failed(i, _) if *i == a))
        );
        assert!(
            ev.iter()
                .any(|x| matches!(x, Event::Failed(i, _) if *i == b))
        );
        assert_eq!(e.active_voices(), 0);
    }

    #[test]
    fn long_files_stream_and_loop_on_their_thread() {
        let mut e = manual(5.0);
        let id = e.play(
            "sound/long.wav",
            PlayParams {
                looping: true,
                ..Default::default()
            },
        );
        e.wait_loaded(Duration::from_secs(5));
        assert_eq!(e.stats().streams, 1);
        // 2000 frames at 100 Hz; render 5000 frames (looped) in pieces,
        // giving the decode thread time to keep up.
        let mut loud = 0;
        for _ in 0..50 {
            std::thread::sleep(Duration::from_millis(2));
            loud += e
                .render(100)
                .iter()
                .filter(|&&s| (s - 0.25).abs() < 1e-6)
                .count();
        }
        assert!(loud > 8000, "{loud}");
        assert!(e.is_active(id));
        e.stop(id, 0.0);
        e.render(10);
        assert_eq!(e.update(), vec![Event::Finished(id)]);
    }

    #[test]
    fn stopping_while_loading_finishes_without_playing() {
        let mut e = manual(10.0);
        let id = e.play("sound/a.wav", PlayParams::default());
        e.stop(id, 0.0);
        let ev = e.wait_loaded(Duration::from_secs(5));
        assert_eq!(ev, vec![Event::Finished(id)]);
        assert!(e.render(10).iter().all(|&s| s == 0.0));
    }

    #[test]
    fn cache_evicts_the_least_recently_used() {
        let mut e = Engine::new(
            EngineConfig {
                backend: Backend::Manual,
                sample_rate: 100,
                cache_bytes: 500,
                ..Default::default()
            },
            Arc::new(|p: &str| Some(wav(&[1; 100], if p.contains('1') { 100 } else { 50 }))),
        );
        for p in ["s1.wav", "s2.wav", "s3.wav"] {
            e.play(p, PlayParams::default());
            e.wait_loaded(Duration::from_secs(5));
        }
        assert_eq!(e.stats().cache_bytes, 400);
    }

    #[test]
    fn null_backend_mixes_in_real_time() {
        let mut e = Engine::new(
            EngineConfig {
                backend: Backend::Null,
                sample_rate: 8000,
                ..Default::default()
            },
            files(),
        );
        assert_eq!(e.backend(), Backend::Null);
        let id = e.play("sound/a.wav", PlayParams::default());
        let t = Instant::now();
        let mut done = false;
        while t.elapsed() < Duration::from_secs(5) && !done {
            done = e.update().contains(&Event::Finished(id));
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(done, "a 1 s clip finishes in real time");
        assert!(t.elapsed() >= Duration::from_millis(900));
        assert!(e.stats().mixed_frames >= 8000 * 9 / 10);
    }
}
