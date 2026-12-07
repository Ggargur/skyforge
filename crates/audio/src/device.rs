//! Output to the default sound device through `cpal`. The stream lives on
//! its own thread (it is not `Send` on every platform) until stopped; the
//! mixer runs inside the device callback.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, sync_channel};
use std::thread::JoinHandle;
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use crate::mixer::{Command, MixEvent, MixStats, Mixer};

type Opened = (Arc<AtomicBool>, JoinHandle<()>, u32);

/// Starts the device; on failure the command receiver is gone and the
/// engine opens a fresh channel for its fallback.
pub(crate) fn open(
    rx: Receiver<Command>,
    events: Sender<MixEvent>,
    stats: Arc<MixStats>,
) -> Result<Opened, String> {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let (ready_tx, ready) = sync_channel::<Result<u32, String>>(1);
    let thread = std::thread::Builder::new()
        .name("audio-device".into())
        .spawn(move || {
            let (stream, rate) = match build(rx, events, stats) {
                Ok(s) => s,
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                    return;
                }
            };
            let _ = ready_tx.send(Ok(rate));
            while !flag.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(20));
            }
            drop(stream);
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

fn build(
    rx: Receiver<Command>,
    events: Sender<MixEvent>,
    stats: Arc<MixStats>,
) -> Result<(cpal::Stream, u32), String> {
    let host = cpal::default_host();
    let Some(device) = host.default_output_device() else {
        return Err("no default output device".into());
    };
    let supported = device.default_output_config().map_err(|e| e.to_string())?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let rate = config.sample_rate;
    let channels = usize::from(config.channels).max(1);
    let mut out = Out {
        mixer: Mixer::new(rate, rx, events, stats),
        stereo: Vec::new(),
        channels,
    };
    let err = |e: cpal::Error| eprintln!("audio: device error: {e}");
    let stream = match format {
        cpal::SampleFormat::F32 => device.build_output_stream(
            config,
            move |data: &mut [f32], _: &cpal::OutputCallbackInfo| out.fill(data, |s| s),
            err,
            None,
        ),
        cpal::SampleFormat::I16 => device.build_output_stream(
            config,
            move |data: &mut [i16], _: &cpal::OutputCallbackInfo| {
                out.fill(data, |s| (s * 32767.0) as i16)
            },
            err,
            None,
        ),
        other => return Err(format!("unsupported device sample format {other:?}")),
    }
    .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok((stream, rate))
}

/// The mixer and its stereo buffer, inside the device callback.
struct Out {
    mixer: Mixer,
    stereo: Vec<f32>,
    channels: usize,
}

impl Out {
    /// Mixes one device buffer: stereo into the first two channels (mono
    /// gets the mean, extra channels silence), clipped at full scale.
    fn fill<T: Copy + Default>(&mut self, out: &mut [T], conv: impl Fn(f32) -> T) {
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
