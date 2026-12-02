//! Single-texture recompression policy and quality gate.

use rustbcx::image::Image;
use rustbcx::rdo_bc_encoder::{BlockFormat, RdoBcEncoder, RdoBcParams};
use sky_dds::{Dds, Format};

use crate::ddswrite::{DdsImage, OutFormat};

/// Tunables for the optimiser.
#[derive(Debug, Clone)]
pub struct Options {
    /// Minimum mip-0 PSNR (dB) for a BC1 result to be accepted.
    pub bc1_psnr: f64,
    /// Minimum mip-0 PSNR (dB) for a BC7 result to be accepted.
    pub bc7_psnr: f64,
    /// BC7 effort, 0 (fastest) to 6 (slowest).
    pub bc7_level: u32,
    /// BC1 quality level, 0 to 18.
    pub bc1_level: u32,
    /// Encode opaque colour maps as BC7 straight away instead of trying BC1 first.
    pub prefer_bc7: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            bc1_psnr: 36.0,
            bc7_psnr: 40.0,
            bc7_level: 1,
            bc1_level: 10,
            prefer_bc7: false,
        }
    }
}

/// Block-compressed target chosen by the policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Bc1,
    Bc7,
}

impl Target {
    fn out(self) -> OutFormat {
        match self {
            Target::Bc1 => OutFormat::Bc1,
            Target::Bc7 => OutFormat::Bc7,
        }
    }
    fn block(self) -> BlockFormat {
        match self {
            Target::Bc1 => BlockFormat::Bc1,
            Target::Bc7 => BlockFormat::Bc7,
        }
    }
}

/// Why a file was left alone.
#[derive(Debug, Clone, PartialEq)]
pub enum SkipReason {
    /// Already block compressed (or otherwise not a candidate format).
    NotUncompressedColour(Format),
    /// Volume, texture array or partial cubemap.
    UnsupportedLayout,
    /// The file could not be parsed or decoded.
    Unreadable(String),
    /// Best encoding fell below the quality threshold.
    BelowThreshold { target: Target, psnr: f64 },
    /// The result would not be smaller.
    NotSmaller,
    /// Encoder failure.
    EncodeFailed(String),
}

/// What happened to one texture.
#[derive(Debug, Clone, PartialEq)]
pub enum Decision {
    Converted {
        from: Format,
        to: Target,
        /// Worst mip-0 PSNR over all faces.
        psnr: f64,
        before: u64,
        after: u64,
    },
    Skipped(SkipReason),
}

/// Result of optimising one file; `data` is the replacement when converted.
#[derive(Debug, Clone)]
pub struct Outcome {
    pub decision: Decision,
    pub data: Option<Vec<u8>>,
}

fn skip(r: SkipReason) -> Outcome {
    Outcome {
        decision: Decision::Skipped(r),
        data: None,
    }
}

/// Peak signal-to-noise ratio over RGBA bytes; infinite when identical.
pub fn psnr(a: &[u8], b: &[u8]) -> f64 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let sum: u64 = a
        .iter()
        .zip(b)
        .map(|(&x, &y)| {
            let d = i64::from(x) - i64::from(y);
            (d * d) as u64
        })
        .sum();
    if sum == 0 {
        return f64::INFINITY;
    }
    let mse = sum as f64 / a.len() as f64;
    10.0 * (255.0f64 * 255.0 / mse).log10()
}

fn is_normal_map(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with("_n.dds")
}

fn encode_surface(
    rgba: &[u8],
    w: u32,
    h: u32,
    target: Target,
    opts: &Options,
) -> Result<Vec<u8>, String> {
    let img = Image::from_rgba8(w, h, rgba).ok_or("bad image dimensions")?;
    let mut p = RdoBcParams::new();
    p.format = target.block();
    p.threads = 1;
    p.rdo_lambda = 0.0;
    p.perceptual = false;
    p.use_bc7e = true;
    p.bc7_uber_level = opts.bc7_level;
    p.bc1_quality_level = opts.bc1_level;
    // Never emit 3-colour blocks: their transparent texel would change alpha.
    p.use_bc1_3color_mode = false;
    p.use_bc1_3color_mode_for_black = false;
    let mut enc = RdoBcEncoder::new();
    enc.init(&img, &p);
    enc.encode().map_err(|e| format!("{e:?}"))?;
    Ok(enc.into_blocks())
}

struct Encoded {
    bytes: Vec<u8>,
    psnr: f64,
}

/// Encode every surface, rebuild the DDS, and measure mip-0 PSNR per face.
fn try_target(
    src: &Dds<'_>,
    rgba: &[Vec<Vec<u8>>],
    target: Target,
    opts: &Options,
) -> Result<Encoded, String> {
    let mut surfaces = Vec::new();
    for face in rgba {
        for (m, px) in face.iter().enumerate() {
            let (w, h) = src.mip_dims(m as u32);
            surfaces.push(encode_surface(px, w, h, target, opts)?);
        }
    }
    let bytes = DdsImage {
        format: target.out(),
        srgb: src.is_srgb(),
        width: src.width(),
        height: src.height(),
        mips: src.mips(),
        cubemap: src.is_cubemap(),
        surfaces: &surfaces,
    }
    .to_bytes();
    let out = Dds::parse(&bytes).map_err(|e| e.to_string())?;
    if out.width() != src.width()
        || out.height() != src.height()
        || out.mips() != src.mips()
        || out.faces() != src.faces()
        || out.is_srgb() != src.is_srgb()
    {
        return Err("output layout differs from source".into());
    }
    let mut worst = f64::INFINITY;
    for (f, face) in rgba.iter().enumerate() {
        let dec = out.decode_rgba8(f as u32, 0).map_err(|e| e.to_string())?;
        worst = worst.min(psnr(&face[0], &dec));
    }
    Ok(Encoded { bytes, psnr: worst })
}

/// Apply the policy to one DDS file.
pub fn optimise_texture(data: &[u8], path: &str, opts: &Options) -> Outcome {
    let dds = match Dds::parse(data) {
        Ok(d) => d,
        Err(e) => return skip(SkipReason::Unreadable(e.to_string())),
    };
    let fmt = dds.format();
    let has_alpha_channel = match fmt {
        Format::Bgra8 | Format::Rgba8 => true,
        Format::Bgrx8 | Format::Rgbx8 | Format::Bgr8 | Format::Rgb8 => false,
        other => return skip(SkipReason::NotUncompressedColour(other)),
    };
    let layout_ok =
        dds.depth() == 1 && (dds.faces() == 1 || (dds.is_cubemap() && dds.faces() == 6));
    if !layout_ok {
        return skip(SkipReason::UnsupportedLayout);
    }

    let mut rgba: Vec<Vec<Vec<u8>>> = Vec::new();
    let mut any_alpha = false;
    for f in 0..dds.faces() {
        let mut mips = Vec::new();
        for m in 0..dds.mips() {
            match dds.decode_rgba8(f, m) {
                Ok(px) => {
                    if has_alpha_channel && !any_alpha {
                        any_alpha = px.as_chunks::<4>().0.iter().any(|p| p[3] != 255);
                    }
                    mips.push(px);
                }
                Err(e) => return skip(SkipReason::Unreadable(e.to_string())),
            }
        }
        rgba.push(mips);
    }

    // Policy: alpha or normal maps need BC7; opaque colour tries BC1 first.
    let mut plan = Vec::new();
    if any_alpha || is_normal_map(path) || opts.prefer_bc7 {
        plan.push(Target::Bc7);
    } else {
        plan.push(Target::Bc1);
        plan.push(Target::Bc7);
    }

    let before = data.len() as u64;
    let mut last_fail = None;
    for target in plan {
        let threshold = match target {
            Target::Bc1 => opts.bc1_psnr,
            Target::Bc7 => opts.bc7_psnr,
        };
        match try_target(&dds, &rgba, target, opts) {
            Err(e) => return skip(SkipReason::EncodeFailed(e)),
            Ok(enc) if enc.psnr >= threshold => {
                let after = enc.bytes.len() as u64;
                if after >= before {
                    return skip(SkipReason::NotSmaller);
                }
                return Outcome {
                    decision: Decision::Converted {
                        from: fmt,
                        to: target,
                        psnr: enc.psnr,
                        before,
                        after,
                    },
                    data: Some(enc.bytes),
                };
            }
            Ok(enc) => last_fail = Some((target, enc.psnr)),
        }
    }
    match last_fail {
        Some((target, psnr)) => skip(SkipReason::BelowThreshold { target, psnr }),
        None => skip(SkipReason::UnsupportedLayout),
    }
}
