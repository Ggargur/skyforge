use sky_dds::{Dds, Format};
use sky_optimise::ddswrite::{DdsImage, OutFormat};
use sky_optimise::{Decision, Options, SkipReason, Target, optimise_texture, psnr};

/// Smooth BGRA gradient, `seed` shifts the colours per face.
fn pixels(w: u32, h: u32, seed: u32, alpha: bool, noise: bool) -> Vec<u8> {
    let mut v = Vec::new();
    let mut s = 12345u32.wrapping_add(seed);
    for y in 0..h {
        for x in 0..w {
            s = s.wrapping_mul(1664525).wrapping_add(1013904223);
            let n = if noise { (s >> 24) as u8 } else { 0 };
            let r = (100 + x * 24 / w.max(1)) as u8;
            let g = (80 + y * 24 / h.max(1)) as u8;
            let b = (60 + (x + y) * 12 / (w + h) + seed * 10) as u8;
            let a = if alpha {
                (x * 255 / w.max(1)) as u8
            } else {
                255
            };
            if noise {
                v.extend_from_slice(&[n, n.wrapping_mul(7), n.wrapping_mul(13), a]);
            } else {
                v.extend_from_slice(&[b, g, r, a]);
            }
        }
    }
    v
}

fn box_down(src: &[u8], w: u32, h: u32) -> Vec<u8> {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut out = Vec::new();
    for y in 0..nh {
        for x in 0..nw {
            for c in 0..4 {
                let at = |xx: u32, yy: u32| {
                    u32::from(src[((yy.min(h - 1) * w + xx.min(w - 1)) * 4 + c) as usize])
                };
                let s = at(2 * x, 2 * y)
                    + at(2 * x + 1, 2 * y)
                    + at(2 * x, 2 * y + 1)
                    + at(2 * x + 1, 2 * y + 1);
                out.push((s / 4) as u8);
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn build(
    fmt: OutFormat,
    srgb: bool,
    w: u32,
    h: u32,
    mips: u32,
    faces: u32,
    alpha: bool,
    noise: bool,
) -> Vec<u8> {
    let mut surfaces = Vec::new();
    for f in 0..faces {
        let mut px = pixels(w, h, f, alpha, noise);
        let (mut cw, mut ch) = (w, h);
        for _ in 0..mips {
            surfaces.push(px.clone());
            px = box_down(&px, cw, ch);
            cw = (cw / 2).max(1);
            ch = (ch / 2).max(1);
        }
    }
    DdsImage {
        format: fmt,
        srgb,
        width: w,
        height: h,
        mips,
        cubemap: faces == 6,
        surfaces: &surfaces,
    }
    .to_bytes()
}

/// Synthetic mip chains have tiny, steep top mips; keep thresholds loose so these tests
/// exercise policy, not encoder quality.
fn lax() -> Options {
    Options {
        bc1_psnr: 30.0,
        bc7_psnr: 30.0,
        data_psnr: 30.0,
        alpha_psnr: 30.0,
        ..Options::default()
    }
}

fn converted(o: &sky_optimise::Outcome) -> (Target, f64, u64, u64) {
    match &o.decision {
        Decision::Converted {
            to,
            psnr,
            before,
            after,
            ..
        } => (*to, *psnr, *before, *after),
        d => panic!("expected conversion, got {d:?}"),
    }
}

#[test]
fn opaque_bgrx_goes_to_bc1_keeping_mips_and_size() {
    let src = build(OutFormat::Bgrx8, false, 64, 64, 7, 1, false, false);
    let o = optimise_texture(&src, "textures/a/b_d.dds", &lax());
    let (to, p, before, after) = converted(&o);
    assert_eq!(to, Target::Bc1);
    assert!(p >= 30.0);
    assert!(after * 6 < before);
    let data = o.data.expect("data");
    let d = Dds::parse(&data).expect("parse");
    assert_eq!(
        (d.format(), d.width(), d.height(), d.mips()),
        (Format::Bc1, 64, 64, 7)
    );
    assert!(!d.is_srgb());
}

#[test]
fn alpha_goes_to_bc7() {
    let src = build(OutFormat::Bgra8, false, 32, 32, 6, 1, true, false);
    let o = optimise_texture(&src, "textures/x_d.dds", &lax());
    let (to, p, ..) = converted(&o);
    assert_eq!(to, Target::Bc7);
    assert!(p >= 30.0);
    let data = o.data.expect("data");
    assert_eq!(Dds::parse(&data).expect("parse").format(), Format::Bc7);
}

#[test]
fn bgra_with_all_opaque_alpha_may_use_bc1() {
    let src = build(OutFormat::Bgra8, false, 32, 32, 1, 1, false, false);
    let o = optimise_texture(&src, "textures/x_d.dds", &lax());
    assert_eq!(converted(&o).0, Target::Bc1);
}

#[test]
fn normal_map_never_bc1() {
    let src = build(OutFormat::Bgrx8, false, 32, 32, 6, 1, false, false);
    let o = optimise_texture(&src, "textures/x_n.dds", &lax());
    assert_eq!(converted(&o).0, Target::Bc7);
}

#[test]
fn srgb_preserved() {
    let src = build(OutFormat::Bgra8, true, 32, 32, 3, 1, true, false);
    let o = optimise_texture(&src, "textures/x_d.dds", &lax());
    let data = o.data.expect("data");
    assert!(Dds::parse(&data).expect("parse").is_srgb());
}

#[test]
fn cubemap_keeps_all_faces_and_mips() {
    let src = build(OutFormat::Bgrx8, false, 16, 16, 5, 6, false, false);
    let o = optimise_texture(&src, "textures/cubemaps/c_e.dds", &lax());
    let data = o.data.expect("converted");
    let d = Dds::parse(&data).expect("parse");
    assert_eq!((d.faces(), d.mips(), d.is_cubemap()), (6, 5, true));
}

#[test]
fn non_multiple_of_four_dimensions_preserved() {
    let src = build(OutFormat::Bgrx8, false, 30, 18, 5, 1, false, false);
    let o = optimise_texture(&src, "textures/odd_d.dds", &lax());
    let data = o.data.expect("converted");
    let d = Dds::parse(&data).expect("parse");
    assert_eq!((d.width(), d.height(), d.mips()), (30, 18, 5));
}

#[test]
fn already_compressed_left_alone() {
    let src = build(OutFormat::Bgrx8, false, 32, 32, 1, 1, false, false);
    let packed = optimise_texture(&src, "textures/a_d.dds", &lax())
        .data
        .expect("data");
    let again = optimise_texture(&packed, "textures/a_d.dds", &lax());
    assert_eq!(
        again.decision,
        Decision::Skipped(SkipReason::NotUncompressedColour(Format::Bc1))
    );
    assert!(again.data.is_none());
}

#[test]
fn noisy_texture_fails_gate_and_is_kept() {
    let src = build(OutFormat::Bgrx8, false, 32, 32, 1, 1, false, true);
    let o = optimise_texture(&src, "textures/noise_d.dds", &lax());
    assert!(
        matches!(
            o.decision,
            Decision::Skipped(SkipReason::BelowThreshold { .. })
        ),
        "{:?}",
        o.decision
    );
    assert!(o.data.is_none());
}

#[test]
fn thresholds_are_configurable() {
    let src = build(OutFormat::Bgrx8, false, 32, 32, 1, 1, false, false);
    let strict = Options {
        bc1_psnr: 200.0,
        bc7_psnr: 200.0,
        ..lax()
    };
    let o = optimise_texture(&src, "textures/a_d.dds", &strict);
    assert!(matches!(
        o.decision,
        Decision::Skipped(SkipReason::BelowThreshold { .. })
    ));
}

#[test]
fn garbage_is_skipped_not_fatal() {
    let o = optimise_texture(b"nope", "textures/z.dds", &lax());
    assert!(matches!(
        o.decision,
        Decision::Skipped(SkipReason::Unreadable(_))
    ));
}

#[test]
fn psnr_identical_is_infinite_and_differs_otherwise() {
    assert!(psnr(&[1, 2, 3, 4], &[1, 2, 3, 4]).is_infinite());
    let p = psnr(&[0, 0, 0, 0], &[1, 1, 1, 1]);
    assert!((p - 48.13).abs() < 0.01, "{p}");
}
