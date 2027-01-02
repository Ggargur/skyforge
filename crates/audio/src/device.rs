//! Output to the default sound device through `cpal`. The stream lives on
//! its own thread (it is not `Send` on every platform) until stopped; the
//! mixer runs inside the device callback. An underrun and the like leave
//! the stream running and are passed over. A device that fails after it
//! started (unplugged, the server went away) is dropped, the same mixer
//! goes on in real time without output so that voices still finish, and
//! the default device is opened again.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};

use crate::engine::run_realtime;
use crate::mixer::{Command, MixEvent, MixStats, Mixer, Source};

type Opened = (Arc<AtomicBool>, JoinHandle<()>, u32);

/// How long a lost device is left alone between two tries to open one.
const REOPEN_EVERY: Duration = Duration::from_secs(1);

/// Whether the stream goes on playing after an error of this kind, as
/// cpal documents its [`cpal::ErrorKind`]s: a glitch, a route the host
/// followed by itself, a refused real-time priority, a busy moment.
fn harmless(kind: cpal::ErrorKind) -> bool {
    use cpal::ErrorKind as K;
    matches!(
        kind,
        K::Xrun | K::DeviceChanged | K::RealtimeDenied | K::DeviceBusy
    )
}

/// Device buffers up to this many frames mix without allocating.
const PREALLOCATED_FRAMES: usize = 16384;

/// Starts the device; on failure the command receiver is gone and the
/// engine opens a fresh channel for its fallback.
pub(crate) fn open(
    rx: Receiver<Command>,
    events: Sender<MixEvent>,
    stats: Arc<MixStats>,
    trash: Sender<Source>,
) -> Result<Opened, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let (ready_tx, ready) = sync_channel::<Result<u32, String>>(1);
    let thread = std::thread::Builder::new()
        .name("audio-device".into())
        .spawn(move || {
            let failed = Arc::new(AtomicBool::new(false));
            let (stream, out) = match build(rx, events, stats.clone(), trash, &failed) {
                Ok(s) => s,
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };
            let rate = out.lock().map_or(0, |o| o.mixer.sample_rate());
            let _ = ready_tx.send(Ok(rate));
            let reopen = |out: &Arc<Mutex<Out>>| reopen(out, &failed);
            watch(
                stream,
                &out,
                &failed,
                &flag,
                &stats,
                REOPEN_EVERY,
                reopen,
            );
        })
        .map_err(|e| e.to_string());
    let thread = thread?;
    match ready.recv() {
        Ok(Ok(rate)) => Ok((stop, thread, rate)),
        Ok(Err(e)) => {
            let _ = thread.join();
            Err(e)
        }
        Err(_) => {
            let _ = thread.join();
            Err("audio device thread ended".into())
        }
    }
}

/// Holds `stream` until `stop`. When the device fails, drops it, mixes
/// on in real time without output and asks `open` for a new stream `every`
/// so often.
pub(crate) fn watch<S>(
    stream: S,
    out: &Arc<Mutex<Out>>,
    failed: &AtomicBool,
    stop: &AtomicBool,
    stats: &MixStats,
    every: Duration,
    mut open: impl FnMut(&Arc<Mutex<Out>>) -> Result<S, String>,
) {
    let mut stream = stream;
    loop {
        while !stop.load(Ordering::Relaxed) && !failed.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(20));
        }
        drop(stream);
        if stop.load(Ordering::Relaxed) {
            return;
        }
        eprintln!("audio: the sound device failed; mixing on until one opens");
        stats.device_lost.store(true, Ordering::Relaxed);
        let rate = out.lock().map_or(48_000, |o| o.mixer.sample_rate());
        let mut opened = None;
        let mut tried = Instant::now();
        let done = || {
            if stop.load(Ordering::Relaxed) {
                return true;
            }
            if tried.elapsed() >= every {
                // Cleared first: the new stream may fail at once.
                failed.store(false, Ordering::Relaxed);
                opened = open(out).ok();
                tried = Instant::now();
            }
            opened.is_some()
        };
        run_realtime(rate, done, |buf| {
            if let Ok(mut o) = out.lock() {
                o.mixer.render(buf);
            }
        });
        stream = match opened {
            Some(s) => s,
            None => return,
        };
        eprintln!("audio: a sound device is open again");
        stats.device_lost.store(false, Ordering::Relaxed);
    }
}

/// The default output device and the format it asks for.
fn default_output() -> Result<(cpal::Device, cpal::SupportedStreamConfig), String> {
    let host = cpal::default_host();
    let Some(device) = host.default_output_device() else {
        return Err("no default output device".into());
    };
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    Ok((device, supported))
}

fn build(
    rx: Receiver<Command>,
    events: Sender<MixEvent>,
    stats: Arc<MixStats>,
    trash: Sender<Source>,
    failed: &Arc<AtomicBool>,
) -> Result<(cpal::Stream, Arc<Mutex<Out>>), String> {
    let (device, supported) = default_output()?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let rate = config.sample_rate;
    let channels = usize::from(config.channels).max(1);
    let out = Arc::new(Mutex::new(Out::new(
        Mixer::new(rate, rx, events, stats).with_trash(trash),
        channels,
    )));
    let stream = start(&device, format, config, &out, failed)?;
    Ok((stream, out))
}

/// A stream for the mixer that `out` holds already, on the default device
/// of now: at the mixer's rate when the device takes it, else at its own.
fn reopen(out: &Arc<Mutex<Out>>, failed: &Arc<AtomicBool>) -> Result<cpal::Stream, String> {
    let (device, supported) = default_output()?;
    let format = supported.sample_format();
    let own: cpal::StreamConfig = supported.into();
    let rate = {
        let mut o = out.lock().map_err(|e| e.to_string())?;
        o.channels = usize::from(own.channels).max(1);
        o.mixer.sample_rate()
    };
    let mut kept = own;
    kept.sample_rate = rate;
    if let Ok(s) = start(&device, format, kept, out, failed) {
        return Ok(s);
    }
    if let Ok(mut o) = out.lock() {
        o.mixer.set_rate(own.sample_rate);
    }
    start(&device, format, own, out, failed)
}

fn start(
    device: &cpal::Device,
    format: cpal::SampleFormat,
    config: cpal::StreamConfig,
    out: &Arc<Mutex<Out>>,
    failed: &Arc<AtomicBool>,
) -> Result<cpal::Stream, String> {
    use cpal::SampleFormat as F;
    let failed = failed.clone();
    let stream = match format {
        F::F32 => stream::<f32>(device, config, out, failed),
        F::F64 => stream::<f64>(device, config, out, failed),
        F::I8 => stream::<i8>(device, config, out, failed),
        F::I16 => stream::<i16>(device, config, out, failed),
        F::I24 => stream::<cpal::I24>(device, config, out, failed),
        F::I32 => stream::<i32>(device, config, out, failed),
        F::I64 => stream::<i64>(device, config, out, failed),
        F::U8 => stream::<u8>(device, config, out, failed),
        F::U16 => stream::<u16>(device, config, out, failed),
        F::U24 => stream::<cpal::U24>(device, config, out, failed),
        F::U32 => stream::<u32>(device, config, out, failed),
        F::U64 => stream::<u64>(device, config, out, failed),
        other => return Err(format!("unsupported device sample format {other:?}")),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

/// A stream of samples `T`, converted from the mixer's `f32`.
fn stream<T>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    out: &Arc<Mutex<Out>>,
    failed: Arc<AtomicBool>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32> + Default + Copy + Send + 'static,
{
    let out = out.clone();
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
                // Only the device thread's fallback takes it otherwise,
                // after this stream is gone.
                if let Ok(mut o) = out.lock() {
                    o.fill(data, T::from_sample_);
                }
            },
            move |e: cpal::Error| {
                if !harmless(e.kind()) {
                    eprintln!("audio: device error: {e}");
                    failed.store(true, Ordering::Relaxed);
                }
            },
            None,
        )
        .map_err(|e| e.to_string())
}

/// The mixer and its stereo buffer, inside the device callback.
pub(crate) struct Out {
    pub(crate) mixer: Mixer,
    stereo: Vec<f32>,
    channels: usize,
}

impl Out {
    pub(crate) fn new(mixer: Mixer, channels: usize) -> Out {
        Out {
            mixer,
            stereo: Vec::with_capacity(PREALLOCATED_FRAMES * 2),
            channels: channels.max(1),
        }
    }

    /// Mixes one device buffer: stereo into the first two channels (mono
    /// gets the mean, extra channels silence), clipped at full scale.
    pub(crate) fn fill<T: Copy + Default>(&mut self, out: &mut [T], conv: impl Fn(f32) -> T) {
        let ch = self.channels;
        self.stereo.resize(out.len() / ch * 2, 0.0);
        self.mixer.render(&mut self.stereo);
        for (frame, lr) in out.chunks_mut(ch).zip(self.stereo.chunks(2)) {
            let (l, r) = (lr[0].clamp(-1.0, 1.0), lr[1].clamp(-1.0, 1.0));
            if ch == 1 {
                frame[0] = conv(0.5 * (l + r));
                continue;
            }
            frame[0] = conv(l);
            frame[1] = conv(r);
            for s in &mut frame[2..] {
                *s = T::default();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clip::Clip;
    use crate::mixer::{PlayParams, Source};
    use std::sync::mpsc::channel;
    use std::time::Instant;

    fn out(
        channels: usize,
    ) -> (
        Arc<Mutex<Out>>,
        Sender<Command>,
        Receiver<MixEvent>,
        Arc<MixStats>,
    ) {
        let (tx, rx) = channel();
        let (etx, erx) = channel();
        let stats = Arc::new(MixStats::default());
        let m = Mixer::new(1000, rx, etx, stats.clone());
        (Arc::new(Mutex::new(Out::new(m, channels))), tx, erx, stats)
    }

    fn play(tx: &Sender<Command>, frames: usize) {
        let _ = tx.send(Command::Play {
            id: 1,
            source: Source::Clip(Arc::new(Clip {
                sample_rate: 1000,
                channels: 1,
                samples: vec![0.5; frames],
            })),
            params: PlayParams::default(),
        });
    }

    #[test]
    fn integer_and_multichannel_buffers_convert() {
        let (o, tx, _e, _) = out(4);
        play(&tx, 100);
        let mut buf = [0i16; 8];
        o.lock().unwrap().fill(&mut buf, i16::from_sample_);
        assert_eq!(&buf[..4], &[16384, 16384, 0, 0]);
        let mut buf = [0u8; 4];
        o.lock().unwrap().fill(&mut buf, u8::from_sample_);
        assert!(buf[0] > 128 && buf[2] == 0);
        let mut buf = [cpal::I24::default(); 4];
        o.lock().unwrap().fill(&mut buf, cpal::I24::from_sample_);
        assert!(buf[0] != cpal::I24::default() && buf[2] == cpal::I24::default());
    }

    #[test]
    fn an_underrun_does_not_lose_the_device() {
        assert!(harmless(cpal::ErrorKind::Xrun));
        assert!(!harmless(cpal::ErrorKind::DeviceNotAvailable));
        assert!(!harmless(cpal::ErrorKind::StreamInvalidated));
    }

    #[test]
    fn a_failed_device_mixes_on_and_is_opened_again() {
        let (o, tx, events, stats) = out(2);
        play(&tx, 50);
        let failed = AtomicBool::new(true);
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        let seen = stats.clone();
        let (opens, opened) = channel();
        let t = std::thread::spawn(move || {
            let mut tries = 0;
            let every = Duration::from_millis(100);
            watch((), &o, &failed, &s, &stats, every, |_| {
                tries += 1;
                let _ = opens.send(());
                if tries < 2 {
                    Err("no device".into())
                } else {
                    Ok(())
                }
            });
        });
        let end = Instant::now() + Duration::from_secs(5);
        let mut finished = false;
        while Instant::now() < end && !finished {
            finished = matches!(events.try_recv(), Ok(MixEvent::Finished(1)));
            std::thread::sleep(Duration::from_millis(5));
        }
        let wait = Duration::from_secs(5);
        opened.recv_timeout(wait).expect("a first try");
        opened.recv_timeout(wait).expect("a second try");
        std::thread::sleep(Duration::from_millis(100));
        let lost = seen.device_lost.load(Ordering::Relaxed);
        stop.store(true, Ordering::Relaxed);
        t.join().unwrap();
        assert!(finished, "the voice ended without a device");
        assert!(!lost, "the second try opened one");
    }
}
