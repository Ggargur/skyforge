//! WAV (`RIFF`/`WAVE`) decoding: integer PCM (8, 16, 24, 32 bit), IEEE
//! float, IMA ADPCM (`0x11`) and Microsoft ADPCM (`0x02`).
//!
//! Layouts and algorithms from the public Microsoft multimedia
//! documentation (`WAVEFORMATEX`, `ADPCMWAVEFORMAT`) and the IMA Digital
//! Audio Focus and Technical Working Groups' "Recommended Practices for
//! Enhancing Digital Audio Compatibility in Multimedia Systems" (IMA ADPCM).
//! Every vanilla Skyrim SE WAV is 16-bit PCM (5929 files); the ADPCM paths
//! are for mods.

use crate::error::{AudioError, Result};
use crate::riff::{WaveFormat, chunks, u16_at};

pub const TAG_PCM: u16 = 0x0001;
pub const TAG_MS_ADPCM: u16 = 0x0002;
pub const TAG_FLOAT: u16 = 0x0003;
pub const TAG_IMA_ADPCM: u16 = 0x0011;
pub const TAG_EXTENSIBLE: u16 = 0xFFFE;

/// A parsed WAV file: its format and the `data` chunk.
#[derive(Debug, Clone)]
pub struct Wav<'a> {
    pub format: WaveFormat,
    pub data: &'a [u8],
}

impl<'a> Wav<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Wav<'a>> {
        let (form, list) = chunks(bytes)?;
        if &form != b"WAVE" {
            return Err(AudioError::Format("RIFF form is not WAVE"));
        }
        let fmt = list
            .iter()
            .find(|c| &c.id == b"fmt ")
            .ok_or(AudioError::Format("WAV without fmt chunk"))?;
        let data = list
            .iter()
            .find(|c| &c.id == b"data")
            .ok_or(AudioError::Format("WAV without data chunk"))?;
        let mut format = WaveFormat::parse(fmt.data)?;
        // WAVE_FORMAT_EXTENSIBLE: the real tag is the first two bytes of
        // the sub-format GUID (at offset 6 of the extension).
        if format.tag == TAG_EXTENSIBLE && format.extra.len() >= 8 {
            format.tag = u16_at(&format.extra, 6);
        }
        Ok(Wav {
            format,
            data: data.data,
        })
    }

    /// Frames (samples per channel) in the file.
    pub fn frames(&self) -> usize {
        let f = &self.format;
        let ch = usize::from(f.channels);
        match f.tag {
            TAG_PCM | TAG_FLOAT => {
                let width = usize::from(f.bits_per_sample.div_ceil(8)).max(1);
                self.data.len() / (width * ch)
            }
            TAG_IMA_ADPCM | TAG_MS_ADPCM => {
                let align = usize::from(f.block_align);
                if align == 0 {
                    return 0;
                }
                let per_block = adpcm_frames_per_block(f);
                let full = self.data.len() / align;
                let tail = self.data.len() % align;
                full * per_block + adpcm_frames_in(f, tail)
            }
            _ => 0,
        }
    }

    /// Decodes the whole file as interleaved samples in `[-1, 1]`.
    pub fn decode(&self) -> Result<Vec<f32>> {
        let f = &self.format;
        let ch = usize::from(f.channels);
        match (f.tag, f.bits_per_sample) {
            (TAG_PCM, 8) => Ok(self
                .data
                .iter()
                .map(|&b| (f32::from(b) - 128.0) / 128.0)
                .collect()),
            (TAG_PCM, 16) => Ok(self
                .data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| f32::from(i16::from_le_bytes([b[0], b[1]])) / 32768.0)
                .collect()),
            (TAG_PCM, 24) => Ok(self
                .data
                .as_chunks::<3>()
                .0
                .iter()
                .map(|b| (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8_388_608.0)
                .collect()),
            (TAG_PCM, 32) => Ok(self
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0)
                .collect()),
            (TAG_FLOAT, 32) => Ok(self
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .collect()),
            (TAG_IMA_ADPCM, 4) => self.adpcm(ch, ima_block),
            (TAG_MS_ADPCM, 4) => {
                let coefs = ms_coefficients(f)?;
                self.adpcm(ch, |b, ch, out| ms_block(b, ch, &coefs, out))
            }
            (tag, bits) => Err(AudioError::Unsupported(format!(
                "WAV format tag {tag:#06x} with {bits} bits per sample"
            ))),
        }
    }

    fn adpcm(
        &self,
        ch: usize,
        mut block: impl FnMut(&[u8], usize, &mut Vec<i16>) -> Result<()>,
    ) -> Result<Vec<f32>> {
        let align = usize::from(self.format.block_align);
        if align == 0 || ch == 0 || ch > 2 {
            return Err(AudioError::Format(
                "ADPCM with zero block align or >2 channels",
            ));
        }
        let mut pcm = Vec::with_capacity(self.frames() * ch);
        for b in self.data.chunks(align) {
            block(b, ch, &mut pcm)?;
        }
        Ok(pcm.into_iter().map(|s| f32::from(s) / 32768.0).collect())
    }
}

fn adpcm_frames_per_block(f: &WaveFormat) -> usize {
    adpcm_frames_in(f, usize::from(f.block_align))
}

/// Frames a (possibly short, final) ADPCM block of `len` bytes holds.
fn adpcm_frames_in(f: &WaveFormat, len: usize) -> usize {
    let ch = usize::from(f.channels).max(1);
    match f.tag {
        // 4-byte header per channel holding one sample, then 2 per byte.
        TAG_IMA_ADPCM if len >= 4 * ch => (len - 4 * ch) * 2 / ch + 1,
        // 7-byte header per channel holding two samples, then 2 per byte.
        TAG_MS_ADPCM if len >= 7 * ch => (len - 7 * ch) * 2 / ch + 2,
        _ => 0,
    }
}

// ----------------------------------------------------------- IMA ADPCM

const IMA_STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
const IMA_INDEX: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

#[derive(Clone, Copy)]
struct Ima {
    predictor: i32,
    index: i32,
}

impl Ima {
    fn nibble(&mut self, n: u8) -> i16 {
        let step = IMA_STEPS[self.index as usize];
        let mut diff = step >> 3;
        if n & 4 != 0 {
            diff += step;
        }
        if n & 2 != 0 {
            diff += step >> 1;
        }
        if n & 1 != 0 {
            diff += step >> 2;
        }
        self.predictor = if n & 8 != 0 {
            self.predictor - diff
        } else {
            self.predictor + diff
        }
        .clamp(-32768, 32767);
        self.index = (self.index + IMA_INDEX[usize::from(n & 7)]).clamp(0, 88);
        self.predictor as i16
    }
}

/// One IMA block: per channel `i16` predictor, `u8` step index, a
/// reserved byte; then 4-byte groups (8 samples, low nibble first) per
/// channel in turn.
fn ima_block(b: &[u8], ch: usize, out: &mut Vec<i16>) -> Result<()> {
    if b.len() < 4 * ch {
        return Ok(()); // A truncated trailing block holds no samples.
    }
    let mut st = [Ima {
        predictor: 0,
        index: 0,
    }; 2];
    for (c, s) in st.iter_mut().enumerate().take(ch) {
        s.predictor = i32::from(i16::from_le_bytes([b[4 * c], b[4 * c + 1]]));
        s.index = i32::from(b[4 * c + 2]).min(88);
    }
    let base = out.len();
    for s in st.iter().take(ch) {
        out.push(s.predictor as i16);
    }
    let body = &b[4 * ch..];
    let groups = body.len() / (4 * ch);
    out.resize(base + ch * (1 + groups * 8), 0);
    for g in 0..groups {
        for (c, s) in st.iter_mut().enumerate().take(ch) {
            let word = &body[(g * ch + c) * 4..(g * ch + c) * 4 + 4];
            for (k, &byte) in word.iter().enumerate() {
                for (h, n) in [byte & 0x0F, byte >> 4].into_iter().enumerate() {
                    let frame = 1 + g * 8 + k * 2 + h;
                    out[base + frame * ch + c] = s.nibble(n);
                }
            }
        }
    }
    Ok(())
}

// ----------------------------------------------------- Microsoft ADPCM

const MS_ADAPT: [i32; 16] = [
    230, 230, 230, 230, 307, 409, 512, 614, 768, 614, 512, 409, 307, 230, 230, 230,
];
const MS_DEFAULT_COEFS: [(i32, i32); 7] = [
    (256, 0),
    (512, -256),
    (0, 0),
    (192, 64),
    (240, 0),
    (460, -208),
    (392, -232),
];

/// The predictor coefficient pairs of `ADPCMWAVEFORMAT` (after
/// `wSamplesPerBlock` and `wNumCoef`), or the seven standard ones.
fn ms_coefficients(f: &WaveFormat) -> Result<Vec<(i32, i32)>> {
    let e = &f.extra;
    if e.len() < 4 {
        return Ok(MS_DEFAULT_COEFS.to_vec());
    }
    let n = usize::from(u16_at(e, 2));
    let coefs: Vec<(i32, i32)> = (0..n)
        .take_while(|i| 4 + 4 * i + 4 <= e.len())
        .map(|i| {
            let at = 4 + 4 * i;
            (
                i32::from(u16_at(e, at) as i16),
                i32::from(u16_at(e, at + 2) as i16),
            )
        })
        .collect();
    Ok(if coefs.is_empty() {
        MS_DEFAULT_COEFS.to_vec()
    } else {
        coefs
    })
}

/// The largest MS ADPCM step (FFmpeg's `INT_MAX / 768`).
const MS_DELTA_MAX: i32 = i32::MAX / 768;

/// One MS ADPCM block: predictor indices for every channel, then the
/// deltas, then sample 1s, then sample 2s (all `i16`); sample 2 is output
/// first. Nibbles are high first, channels alternating per nibble.
fn ms_block(b: &[u8], ch: usize, coefs: &[(i32, i32)], out: &mut Vec<i16>) -> Result<()> {
    if b.len() < 7 * ch {
        return Ok(());
    }
    let i16_at = |at: usize| i32::from(i16::from_le_bytes([b[at], b[at + 1]]));
    let mut coef = [(0i32, 0i32); 2];
    let mut delta = [0i32; 2];
    let mut s1 = [0i32; 2];
    let mut s2 = [0i32; 2];
    for c in 0..ch {
        coef[c] = *coefs
            .get(usize::from(b[c]))
            .ok_or(AudioError::Format("MS ADPCM predictor index out of range"))?;
        delta[c] = i16_at(ch + 2 * c);
        s1[c] = i16_at(3 * ch + 2 * c);
        s2[c] = i16_at(5 * ch + 2 * c);
    }
    for v in s2.iter().take(ch) {
        out.push(*v as i16);
    }
    for v in s1.iter().take(ch) {
        out.push(*v as i16);
    }
    let mut c = 0;
    for &byte in &b[7 * ch..] {
        for n in [byte >> 4, byte & 0x0F] {
            let signed = if n & 8 != 0 {
                i32::from(n) - 16
            } else {
                i32::from(n)
            };
            // In i64: file coefficients reach -32768, and the sum of two
            // such products does not fit an i32.
            let pred = (i64::from(s1[c]) * i64::from(coef[c].0)
                + i64::from(s2[c]) * i64::from(coef[c].1))
                >> 8;
            let new = (pred + i64::from(signed) * i64::from(delta[c])).clamp(-32768, 32767) as i32;
            s2[c] = s1[c];
            s1[c] = new;
            // FFmpeg's bounds: at least 16, at most `i32::MAX / 768` so
            // the next adaptation cannot overflow.
            delta[c] = ((MS_ADAPT[usize::from(n)] * delta[c]) >> 8).clamp(16, MS_DELTA_MAX);
            out.push(new as i16);
            c = (c + 1) % ch;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::riff::riff;

    #[test]
    fn ms_adpcm_steps_stay_bounded_on_hostile_blocks() {
        // Mono block: predictor 0, the largest delta, then nibbles that
        // grow the step every time (adaptation 768/256).
        let mut b = vec![0u8, 0xFF, 0x7F, 0, 0, 0, 0];
        b.extend([0x77u8; 57]);
        let mut out = Vec::new();
        ms_block(&b, 1, &MS_DEFAULT_COEFS, &mut out).expect("decodes");
        assert_eq!(out.len(), 2 + 57 * 2);
        // Negative and stereo too.
        let mut b = vec![0u8, 1, 0x00, 0x80, 0xFF, 0x7F, 0, 0, 0, 0, 0, 0, 0, 0];
        b.extend([0x88u8; 50]);
        let mut out = Vec::new();
        ms_block(&b, 2, &MS_DEFAULT_COEFS, &mut out).expect("decodes");
        assert_eq!(out.len(), 4 + 100);
    }

    #[test]
    fn ms_adpcm_file_coefficients_cannot_overflow_the_predictor() {
        // Both samples at -32768 with coefficients of -32768 from the file:
        // the products alone add up past `i32`.
        let coefs = [(-32768, -32768)];
        let mut b = vec![0u8, 0xFF, 0x7F, 0x00, 0x80, 0x00, 0x80];
        b.extend([0x77u8; 8]);
        let mut out = Vec::new();
        ms_block(&b, 1, &coefs, &mut out).expect("decodes");
        assert_eq!(out.len(), 2 + 16);
        assert_eq!(out[2], i16::MAX, "the prediction saturates");
    }

    fn fmt(tag: u16, ch: u16, rate: u32, align: u16, bits: u16, extra: &[u8]) -> Vec<u8> {
        let mut d = Vec::new();
        d.extend(tag.to_le_bytes());
        d.extend(ch.to_le_bytes());
        d.extend(rate.to_le_bytes());
        d.extend((rate * u32::from(align)).to_le_bytes());
        d.extend(align.to_le_bytes());
        d.extend(bits.to_le_bytes());
        d.extend((extra.len() as u16).to_le_bytes());
        d.extend_from_slice(extra);
        d
    }

    #[test]
    fn pcm16_stereo_decodes_and_counts_frames() {
        let samples: [i16; 4] = [0, -32768, 16384, 32767];
        let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let b = riff(
            b"WAVE",
            &[(b"fmt ", &fmt(1, 2, 22050, 4, 16, &[])), (b"data", &data)],
        );
        let w = Wav::parse(&b).unwrap();
        assert_eq!(w.frames(), 2);
        assert_eq!(w.decode().unwrap(), vec![0.0, -1.0, 0.5, 32767.0 / 32768.0]);
    }

    #[test]
    fn pcm8_24_32_and_float() {
        let cases: [(u16, u16, Vec<u8>, f32); 4] = [
            (1, 8, vec![0], -1.0),
            (1, 24, vec![0, 0, 0x40], 0.5),
            (1, 32, (-(1i32 << 30)).to_le_bytes().to_vec(), -0.5),
            (3, 32, 0.25f32.to_le_bytes().to_vec(), 0.25),
        ];
        for (tag, bits, data, want) in cases {
            let align = bits / 8;
            let b = riff(
                b"WAVE",
                &[
                    (b"fmt ", &fmt(tag, 1, 8000, align, bits, &[])),
                    (b"data", &data),
                ],
            );
            let w = Wav::parse(&b).unwrap();
            assert_eq!(w.frames(), 1, "{tag} {bits}");
            assert_eq!(w.decode().unwrap(), vec![want], "{tag} {bits}");
        }
    }

    #[test]
    fn extensible_uses_the_subformat_tag() {
        let mut ext = vec![16, 0, 3, 0, 0, 0];
        ext.extend([1, 0]); // KSDATAFORMAT_SUBTYPE_PCM begins 0x0001
        ext.extend([0u8; 14]);
        let b = riff(
            b"WAVE",
            &[
                (b"fmt ", &fmt(0xFFFE, 1, 8000, 2, 16, &ext)),
                (b"data", &[0, 0x40]),
            ],
        );
        assert_eq!(Wav::parse(&b).unwrap().decode().unwrap(), vec![0.5]);
    }

    #[test]
    fn unsupported_and_missing_chunks_are_errors() {
        let b = riff(
            b"WAVE",
            &[(b"fmt ", &fmt(0x55, 1, 8000, 1, 0, &[])), (b"data", &[0])],
        );
        assert!(matches!(
            Wav::parse(&b).unwrap().decode(),
            Err(AudioError::Unsupported(_))
        ));
        let b = riff(b"WAVE", &[(b"data", &[0])]);
        assert!(Wav::parse(&b).is_err());
        let b = riff(b"XWMA", &[]);
        assert!(Wav::parse(&b).is_err());
    }

    #[test]
    fn ima_block_follows_the_reference_algorithm() {
        // Mono block: predictor 100, index 0, then nibbles 0x7 and 0x8+0x7.
        let block = [100, 0, 0, 0, 0x07 | (0x0F << 4), 0, 0, 0];
        let mut out = Vec::new();
        ima_block(&block, 1, &mut out).unwrap();
        // step 7: n=7 -> diff = 0 + 7 + 3 + 1 = 11 -> 111, index 8 (step 16).
        // n=15 -> diff = 2 + 16 + 8 + 4 = 30 -> 81.
        assert_eq!(&out[..3], &[100, 111, 81]);
        assert_eq!(out.len(), 1 + 8);
    }

    #[test]
    fn truncated_adpcm_blocks_never_panic() {
        let mut out = Vec::new();
        ima_block(&[1, 2], 2, &mut out).unwrap();
        ms_block(&[1, 2, 3], 1, &MS_DEFAULT_COEFS, &mut out).unwrap();
        assert!(out.is_empty());
        assert!(ms_block(&[9, 0, 0, 0, 0, 0, 0], 1, &MS_DEFAULT_COEFS, &mut out).is_err());
    }
}
