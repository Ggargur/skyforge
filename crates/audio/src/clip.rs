//! One entry point over the three file kinds: probe, decode whole, or
//! decode packet by packet.

use std::sync::Arc;

use crate::error::{AudioError, Result};
use crate::fuz::Fuz;
use crate::wav::Wav;
use crate::xwm::{Xwm, XwmDecoder};

/// What a file holds, by its magic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Wav,
    Xwm,
    Fuz,
}

pub fn sniff(b: &[u8]) -> Option<Kind> {
    match (b.get(..4)?, b.get(8..12)) {
        (b"FUZE", _) => Some(Kind::Fuz),
        (b"RIFF", Some(b"WAVE")) => Some(Kind::Wav),
        (b"RIFF", Some(b"XWMA")) => Some(Kind::Xwm),
        _ => None,
    }
}

/// Facts about a file, without decoding it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Info {
    pub kind: Kind,
    /// For FUZ: the kind of the embedded audio.
    pub audio: Kind,
    pub sample_rate: u32,
    pub channels: u16,
    pub frames: usize,
}

impl Info {
    pub fn seconds(&self) -> f64 {
        self.frames as f64 / f64::from(self.sample_rate.max(1))
    }
}

pub fn probe(b: &[u8]) -> Result<Info> {
    let kind = sniff(b).ok_or(AudioError::Format("unknown audio file"))?;
    let inner = match kind {
        Kind::Fuz => Fuz::parse(b)?.audio,
        _ => b,
    };
    let audio = match sniff(inner) {
        Some(k @ (Kind::Wav | Kind::Xwm)) => k,
        _ => return Err(AudioError::Format("FUZ without RIFF audio")),
    };
    let (sample_rate, channels, frames) = match audio {
        Kind::Wav => {
            let w = Wav::parse(inner)?;
            (w.format.sample_rate, w.format.channels, w.frames())
        }
        _ => {
            let x = Xwm::parse(inner)?;
            (x.format.sample_rate, x.format.channels, x.frames())
        }
    };
    Ok(Info {
        kind,
        audio,
        sample_rate,
        channels,
        frames,
    })
}

/// Decoded audio: interleaved `f32` samples in `[-1, 1]`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Clip {
    pub sample_rate: u32,
    pub channels: u16,
    pub samples: Vec<f32>,
}

impl Clip {
    pub fn frames(&self) -> usize {
        self.samples.len() / usize::from(self.channels.max(1))
    }
    pub fn seconds(&self) -> f64 {
        self.frames() as f64 / f64::from(self.sample_rate.max(1))
    }
    pub fn bytes(&self) -> usize {
        self.samples.len() * 4
    }
}

/// Decodes a whole WAV, xWMA or FUZ file.
pub fn decode(b: &[u8]) -> Result<Clip> {
    let mut d = Decoder::open(Arc::from(b))?;
    let mut samples = Vec::new();
    while d.next_block(&mut samples)? {}
    Ok(Clip {
        sample_rate: d.sample_rate(),
        channels: d.channels() as u16,
        samples,
    })
}

/// `Arc` bytes from an offset (the audio inside a FUZ).
#[derive(Clone)]
struct Tail(Arc<[u8]>, usize);

impl AsRef<[u8]> for Tail {
    fn as_ref(&self) -> &[u8] {
        &self.0[self.1..]
    }
}

enum Inner {
    /// WAV decodes in one go; it is handed out in blocks.
    Pcm {
        samples: Vec<f32>,
        at: usize,
    },
    Xwm(Box<XwmDecoder<Tail>>),
}

/// Block-by-block decoder over shared file bytes, for streaming. Audio
/// with more than two channels comes out downmixed to stereo.
pub struct Decoder {
    inner: Inner,
    /// Channels handed out (1 or 2).
    channels: usize,
    /// Channels in the file.
    source_channels: usize,
    sample_rate: u32,
    /// Undownmixed samples of the last block (more than two channels).
    scratch: Vec<f32>,
}

const DOWNMIX: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// Weights of channel `k` of `ch` (WAVE order: FL, FR, FC, LFE, then
/// back and side pairs) into left and right.
fn downmix_weights(k: usize, ch: usize) -> (f32, f32) {
    match k {
        0 => (1.0, 0.0),
        1 => (0.0, 1.0),
        2 => (DOWNMIX, DOWNMIX),
        3 if ch >= 6 => (0.0, 0.0),
        k if k % 2 == 0 => (DOWNMIX, 0.0),
        _ => (0.0, DOWNMIX),
    }
}

/// Appends `samples` (interleaved, `ch` > 2 channels) to `out` as stereo,
/// each side scaled by the sum of its weights so it cannot clip.
pub fn downmix(samples: &[f32], ch: usize, out: &mut Vec<f32>) {
    let (wl, wr) = (0..ch).fold((0.0, 0.0), |(l, r), k| {
        let (a, b) = downmix_weights(k, ch);
        (l + a, r + b)
    });
    for frame in samples.chunks_exact(ch) {
        let (mut l, mut r) = (0.0, 0.0);
        for (k, s) in frame.iter().enumerate() {
            let (a, b) = downmix_weights(k, ch);
            l += s * a;
            r += s * b;
        }
        out.push(l / wl);
        out.push(r / wr);
    }
}

/// Frames per block handed out for PCM.
const PCM_BLOCK: usize = 4096;

impl Decoder {
    pub fn open(bytes: Arc<[u8]>) -> Result<Decoder> {
        let start = match sniff(&bytes) {
            Some(Kind::Fuz) => Fuz::parse(&bytes)?.audio_offset(),
            Some(_) => 0,
            None => return Err(AudioError::Format("unknown audio file")),
        };
        let tail = Tail(bytes, start);
        match sniff(tail.as_ref()) {
            Some(Kind::Wav) => {
                let w = Wav::parse(tail.as_ref())?;
                let ch = usize::from(w.format.channels).max(1);
                let mut samples = w.decode()?;
                if ch > 2 {
                    let mut stereo = Vec::with_capacity(samples.len() / ch * 2);
                    downmix(&samples, ch, &mut stereo);
                    samples = stereo;
                }
                Ok(Decoder {
                    channels: ch.min(2),
                    source_channels: ch.min(2),
                    sample_rate: w.format.sample_rate,
                    inner: Inner::Pcm { samples, at: 0 },
                    scratch: Vec::new(),
                })
            }
            Some(Kind::Xwm) => {
                let x = XwmDecoder::new(tail)?;
                let ch = x.channels().max(1);
                Ok(Decoder {
                    channels: ch.min(2),
                    source_channels: ch,
                    sample_rate: x.sample_rate(),
                    inner: Inner::Xwm(Box::new(x)),
                    scratch: Vec::new(),
                })
            }
            _ => Err(AudioError::Format("FUZ without RIFF audio")),
        }
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Appends the next block of interleaved samples; false at the end.
    pub fn next_block(&mut self, out: &mut Vec<f32>) -> Result<bool> {
        match &mut self.inner {
            Inner::Pcm { samples, at } => {
                let n = (PCM_BLOCK * self.channels).min(samples.len() - *at);
                out.extend_from_slice(&samples[*at..*at + n]);
                *at += n;
                Ok(n > 0)
            }
            Inner::Xwm(x) if self.source_channels > 2 => {
                self.scratch.clear();
                let more = x.next_block(&mut self.scratch)?;
                downmix(&self.scratch, self.source_channels, out);
                Ok(more)
            }
            Inner::Xwm(x) => x.next_block(out),
        }
    }

    /// Back to the start (for loops).
    pub fn restart(&mut self) {
        match &mut self.inner {
            Inner::Pcm { at, .. } => *at = 0,
            Inner::Xwm(x) => x.restart(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::riff::riff;

    #[test]
    fn surround_wavs_downmix_to_stereo() {
        // 5.1, one frame: FL 0.5, FR -0.5, C 0.25, LFE 1, BL 0.5, BR -0.5.
        let mut f = Vec::new();
        f.extend(1u16.to_le_bytes());
        f.extend(6u16.to_le_bytes());
        f.extend(8000u32.to_le_bytes());
        f.extend((8000u32 * 12).to_le_bytes());
        f.extend(12u16.to_le_bytes());
        f.extend(16u16.to_le_bytes());
        let frame = [16384i16, -16384, 8192, 32767, 16384, -16384];
        let d: Vec<u8> = frame
            .iter()
            .chain(&frame)
            .flat_map(|s| s.to_le_bytes())
            .collect();
        let c = decode(&riff(b"WAVE", &[(b"fmt ", &f), (b"data", &d)])).unwrap();
        assert_eq!((c.channels, c.frames()), (2, 2));
        let w = 1.0 + 2.0 * DOWNMIX;
        let l = (0.5 + 0.25 * DOWNMIX + 0.5 * DOWNMIX) / w;
        assert!((c.samples[0] - l).abs() < 1e-3, "{:?}", c.samples);
        assert!((c.samples[1] + (0.5 - 0.25 * DOWNMIX + 0.5 * DOWNMIX) / w).abs() < 1e-3);
        // Three channels (L, R, C): no LFE.
        let mut out = Vec::new();
        downmix(&[1.0, 0.0, 1.0], 3, &mut out);
        assert!((out[0] - 1.0).abs() < 1e-6);
        assert!((out[1] - DOWNMIX / (1.0 + DOWNMIX)).abs() < 1e-6);
    }

    fn wav(samples: &[i16]) -> Vec<u8> {
        let mut f = Vec::new();
        f.extend(1u16.to_le_bytes());
        f.extend(1u16.to_le_bytes());
        f.extend(8000u32.to_le_bytes());
        f.extend(16000u32.to_le_bytes());
        f.extend(2u16.to_le_bytes());
        f.extend(16u16.to_le_bytes());
        let d: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        riff(b"WAVE", &[(b"fmt ", &f), (b"data", &d)])
    }

    fn fuz(audio: &[u8]) -> Vec<u8> {
        let mut b = b"FUZE".to_vec();
        b.extend(1u32.to_le_bytes());
        b.extend(2u32.to_le_bytes());
        b.extend([1, 2]);
        b.extend_from_slice(audio);
        b
    }

    #[test]
    fn sniffs_the_three_kinds() {
        assert_eq!(sniff(&wav(&[0])), Some(Kind::Wav));
        assert_eq!(sniff(&fuz(&wav(&[0]))), Some(Kind::Fuz));
        assert_eq!(sniff(&riff(b"XWMA", &[])), Some(Kind::Xwm));
        assert_eq!(sniff(b"OggS0000WAVE"), None);
        assert_eq!(sniff(b"RI"), None);
    }

    #[test]
    fn probes_and_decodes_wav_inside_fuz() {
        let b = fuz(&wav(&[16384; 10000]));
        let i = probe(&b).unwrap();
        assert_eq!(
            (i.kind, i.audio, i.frames, i.channels),
            (Kind::Fuz, Kind::Wav, 10000, 1)
        );
        assert!((i.seconds() - 1.25).abs() < 1e-9);
        let c = decode(&b).unwrap();
        assert_eq!(c.frames(), 10000);
        assert_eq!(c.samples[9999], 0.5);
    }

    #[test]
    fn decoder_streams_in_blocks_and_restarts() {
        let mut d = Decoder::open(Arc::from(wav(&[1; 5000]).as_slice())).unwrap();
        let mut out = Vec::new();
        assert!(d.next_block(&mut out).unwrap());
        assert_eq!(out.len(), PCM_BLOCK);
        assert!(d.next_block(&mut out).unwrap());
        assert!(!d.next_block(&mut out).unwrap());
        assert_eq!(out.len(), 5000);
        d.restart();
        assert!(d.next_block(&mut out).unwrap());
    }

    #[test]
    fn unknown_input_is_an_error() {
        assert!(decode(b"hello world!").is_err());
        assert!(probe(&fuz(b"nope")).is_err());
    }
}
