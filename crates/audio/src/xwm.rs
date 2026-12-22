//! xWMA (`RIFF`/`XWMA`): WMA v2 packets in a RIFF file, as documented for
//! XAudio2 ("XAUDIO2 xWMA format"): a `fmt ` chunk (`WAVEFORMATEX`, tag
//! `0x0161`), a `dpds` chunk listing, per packet, the cumulative number of
//! decoded PCM bytes (16-bit samples), and a `data` chunk of packets of
//! `nBlockAlign` bytes each.
//!
//! The WMA v2 bitstream is decoded by the `karbon-audio-lgpl` crate
//! (LGPL-2.1-or-later, a Rust port of FFmpeg's decoder). xWMA files carry
//! no codec extradata; like FFmpeg's xWMA reader we decode with
//! `flags2 = 0x1F` (exponent VLCs, bit reservoir, variable block length),
//! which reproduces FFmpeg's output on the vanilla files (see
//! `tests/it/real_data.rs`).

use karbon_audio_lgpl::audio::AudioPlanes;
use karbon_audio_lgpl::wma::{WmaPacketDecoder, WmaStream, make_wma_decoder};

use crate::error::{AudioError, Result};
use crate::riff::{WaveFormat, chunks, u32_at};

pub const TAG_WMAV1: u16 = 0x0160;
pub const TAG_WMAV2: u16 = 0x0161;

/// A parsed xWMA file.
#[derive(Debug, Clone)]
pub struct Xwm<'a> {
    pub format: WaveFormat,
    /// `dpds`: cumulative decoded bytes after each packet.
    pub decoded_bytes: Vec<u32>,
    pub data: &'a [u8],
}

impl<'a> Xwm<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Xwm<'a>> {
        let (form, list) = chunks(bytes)?;
        if &form != b"XWMA" {
            return Err(AudioError::Format("RIFF form is not XWMA"));
        }
        let find = |id: &[u8; 4]| list.iter().find(|c| &c.id == id).map(|c| c.data);
        let format =
            WaveFormat::parse(find(b"fmt ").ok_or(AudioError::Format("xWMA without fmt"))?)?;
        if format.tag != TAG_WMAV2 && format.tag != TAG_WMAV1 {
            return Err(AudioError::Unsupported(format!(
                "xWMA format tag {:#06x}",
                format.tag
            )));
        }
        if format.block_align == 0 || format.channels > 2 {
            return Err(AudioError::Format(
                "xWMA with zero block align or >2 channels",
            ));
        }
        let decoded_bytes = find(b"dpds")
            .map(|d| (0..d.len() / 4).map(|i| u32_at(d, 4 * i)).collect())
            .unwrap_or_default();
        let data = find(b"data").ok_or(AudioError::Format("xWMA without data"))?;
        Ok(Xwm {
            format,
            decoded_bytes,
            data,
        })
    }

    /// Frames as the `dpds` table gives them (the decoded length of 16-bit
    /// PCM), or an estimate from the byte rate without one.
    pub fn frames(&self) -> usize {
        let ch = usize::from(self.format.channels);
        match self.decoded_bytes.last() {
            Some(&b) => b as usize / (2 * ch),
            None => {
                let bps = self.format.bytes_per_second.max(1) as u64;
                (self.data.len() as u64 * u64::from(self.format.sample_rate) / bps) as usize
            }
        }
    }

    pub fn packets(&self) -> usize {
        self.data.len() / usize::from(self.format.block_align)
    }
}

/// Packet-by-packet decoder over owned (shared) file bytes.
pub struct XwmDecoder<B> {
    bytes: B,
    data: std::ops::Range<usize>,
    align: usize,
    next: usize,
    channels: usize,
    sample_rate: u32,
    /// Frames still to output (from `dpds`), so the flushed tail stops at
    /// the authored length.
    remaining: Option<usize>,
    dec: Box<dyn WmaPacketDecoder>,
    flushed: bool,
    /// Leading frames still to drop: the decoder's delay (two frames), as
    /// FFmpeg drops them.
    skip: usize,
}

impl<B: AsRef<[u8]>> XwmDecoder<B> {
    pub fn new(bytes: B) -> Result<XwmDecoder<B>> {
        let (format, data, frames) = {
            let x = Xwm::parse(bytes.as_ref())?;
            let start = x.data.as_ptr() as usize - bytes.as_ref().as_ptr() as usize;
            let frames = (!x.decoded_bytes.is_empty()).then(|| x.frames());
            (x.format, start..start + x.data.len(), frames)
        };
        let mut extra = format.extra.clone();
        if format.tag == TAG_WMAV2 && extra.len() < 6 {
            extra = vec![0, 0, 0, 0, 0x1F, 0];
        }
        let stream = WmaStream {
            format_tag: format.tag,
            channels: format.channels,
            sample_rate: format.sample_rate,
            bytes_per_second: format.bytes_per_second,
            block_align: format.block_align,
            bits_per_sample: 16,
            extra,
        };
        let dec = make_wma_decoder(&stream).map_err(|e| AudioError::Decode(e.to_string()))?;
        Ok(XwmDecoder {
            bytes,
            data,
            align: usize::from(format.block_align),
            next: 0,
            channels: usize::from(format.channels),
            sample_rate: format.sample_rate,
            remaining: frames,
            skip: dec.delay() as usize,
            dec,
            flushed: false,
        })
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Decodes the next packet, appending interleaved samples to `out`.
    /// Returns false once the stream is done (nothing appended).
    pub fn next_block(&mut self, out: &mut Vec<f32>) -> Result<bool> {
        loop {
            if self.flushed || self.remaining == Some(0) {
                return Ok(false);
            }
            let packet = {
                let d = &self.bytes.as_ref()[self.data.clone()];
                let at = self.next * self.align;
                if at + self.align <= d.len() {
                    self.next += 1;
                    Some(&d[at..at + self.align])
                } else {
                    None
                }
            };
            let block = match packet {
                Some(p) => self.dec.decode(p),
                None => {
                    self.flushed = true;
                    self.dec.decode(&[])
                }
            }
            .map_err(|e| AudioError::Decode(e.to_string()))?;
            let skip = self.skip.min(block.frames);
            self.skip -= skip;
            let mut frames = block.frames - skip;
            if let Some(r) = &mut self.remaining {
                frames = frames.min(*r);
                *r -= frames;
            }
            if frames == 0 {
                continue;
            }
            let AudioPlanes::Float(planes) = block.planes else {
                return Err(AudioError::Decode(
                    "WMA decoder gave integer samples".into(),
                ));
            };
            let base = out.len();
            out.resize(base + frames * self.channels, 0.0);
            for (c, plane) in planes.iter().enumerate().take(self.channels) {
                for (i, s) in plane[skip..skip + frames].iter().enumerate() {
                    out[base + i * self.channels + c] = *s;
                }
            }
            return Ok(true);
        }
    }

    /// Back to the first packet.
    pub fn restart(&mut self) {
        self.dec.restart();
        self.next = 0;
        self.flushed = false;
        self.skip = self.dec.delay() as usize;
        self.remaining = Xwm::parse(self.bytes.as_ref())
            .ok()
            .filter(|x| !x.decoded_bytes.is_empty())
            .map(|x| x.frames());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::riff::riff;

    fn fmt(tag: u16, align: u16) -> Vec<u8> {
        let mut d = Vec::new();
        d.extend(tag.to_le_bytes());
        d.extend(2u16.to_le_bytes());
        d.extend(44100u32.to_le_bytes());
        d.extend(24000u32.to_le_bytes());
        d.extend(align.to_le_bytes());
        d.extend(16u16.to_le_bytes());
        d.extend(0u16.to_le_bytes());
        d
    }

    #[test]
    fn parses_chunks_and_frames_from_dpds() {
        let dpds: Vec<u8> = [16384u32, 32768]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect();
        let b = riff(
            b"XWMA",
            &[
                (b"fmt ", &fmt(TAG_WMAV2, 4)),
                (b"dpds", &dpds),
                (b"data", &[0u8; 8]),
            ],
        );
        let x = Xwm::parse(&b).unwrap();
        assert_eq!(x.decoded_bytes, vec![16384, 32768]);
        assert_eq!(x.frames(), 32768 / 4);
        assert_eq!(x.packets(), 2);
    }

    #[test]
    fn rejects_other_codecs_and_forms() {
        let b = riff(b"XWMA", &[(b"fmt ", &fmt(0x0162, 4)), (b"data", &[])]);
        assert!(matches!(Xwm::parse(&b), Err(AudioError::Unsupported(_))));
        let b = riff(b"WAVE", &[(b"fmt ", &fmt(TAG_WMAV2, 4)), (b"data", &[])]);
        assert!(Xwm::parse(&b).is_err());
        let b = riff(b"XWMA", &[(b"fmt ", &fmt(TAG_WMAV2, 0)), (b"data", &[])]);
        assert!(Xwm::parse(&b).is_err());
    }

    #[test]
    fn garbage_packets_error_or_end_without_panicking() {
        let dpds: Vec<u8> = 8192u32.to_le_bytes().to_vec();
        let data: Vec<u8> = (0..2048u32).map(|i| (i * 7919 % 251) as u8).collect();
        let b = riff(
            b"XWMA",
            &[
                (b"fmt ", &fmt(TAG_WMAV2, 1024)),
                (b"dpds", &dpds),
                (b"data", &data),
            ],
        );
        let mut d = XwmDecoder::new(b).unwrap();
        let mut out = Vec::new();
        for _ in 0..8 {
            match d.next_block(&mut out) {
                Ok(true) => {}
                Ok(false) | Err(_) => break,
            }
        }
        assert!(out.len() <= 8192 / 2);
    }
}
