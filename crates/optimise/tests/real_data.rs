//! Real-data sample run. `SKYRIM_DATA=... cargo test -p sky-optimise --release -- --ignored --nocapture`

use std::path::PathBuf;
use std::time::Instant;

use rayon::prelude::*;
use sky_dds::{Dds, Format};
use sky_optimise::{Decision, Options, SkipReason, optimise_texture};
use sky_vfs::Vfs;

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn sample_of_vanilla_uncompressed_textures() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set");
        return;
    };
    let archives: Vec<PathBuf> = (0..=8)
        .map(|i| data.join(format!("Skyrim - Textures{i}.bsa")))
        .filter(|p| p.exists())
        .collect();
    let vfs = Vfs::builder().archives(&archives).build().expect("vfs");
    let mut paths: Vec<&str> = vfs
        .list("textures/")
        .filter(|p| p.ends_with(".dds"))
        .collect();
    paths.sort_unstable();
    let mut sample = Vec::new();
    for p in paths {
        let Ok(bytes) = vfs.read(p) else { continue };
        let uncompressed = Dds::parse(&bytes).is_ok_and(|d| {
            matches!(
                d.format(),
                Format::Bgrx8 | Format::Bgra8 | Format::Rgba8 | Format::Bgr8
            )
        });
        if uncompressed {
            sample.push(p);
            if sample.len() == 200 {
                break;
            }
        }
    }
    assert!(!sample.is_empty());
    let opts = Options::default();
    let t = Instant::now();
    let results: Vec<_> = sample
        .par_iter()
        .map(|&p| {
            let bytes = vfs.read(p).expect("read");
            let o = optimise_texture(&bytes, p, &opts);
            if let Some(out) = &o.data {
                let a = Dds::parse(&bytes).expect("src");
                let b = Dds::parse(out).expect("out");
                assert_eq!(
                    (
                        a.width(),
                        a.height(),
                        a.mips(),
                        a.faces(),
                        a.is_srgb(),
                        a.is_cubemap()
                    ),
                    (
                        b.width(),
                        b.height(),
                        b.mips(),
                        b.faces(),
                        b.is_srgb(),
                        b.is_cubemap()
                    ),
                    "{p}"
                );
            }
            o.decision
        })
        .collect();
    let (mut before, mut after, mut skipped_q, mut skipped_o) = (0u64, 0u64, 0, 0);
    let mut psnrs = Vec::new();
    for r in &results {
        match r {
            Decision::Converted {
                psnr,
                before: b,
                after: a,
                ..
            } => {
                before += b;
                after += a;
                psnrs.push(psnr.min(99.0));
            }
            Decision::Skipped(SkipReason::BelowThreshold { .. }) => skipped_q += 1,
            Decision::Skipped(_) => skipped_o += 1,
        }
    }
    psnrs.sort_by(f64::total_cmp);
    let q = |f: f64| {
        psnrs
            .get(((psnrs.len() as f64 * f) as usize).min(psnrs.len().saturating_sub(1)))
            .copied()
            .unwrap_or(0.0)
    };
    eprintln!(
        "sample {} | converted {} | kept(quality) {skipped_q} | kept(other) {skipped_o}",
        sample.len(),
        psnrs.len()
    );
    eprintln!(
        "bytes {before} -> {after} ({:.1}% saved) in {:.1}s",
        100.0 * (before - after.min(before)) as f64 / before.max(1) as f64,
        t.elapsed().as_secs_f64()
    );
    eprintln!(
        "PSNR min {:.1} p10 {:.1} p50 {:.1} p90 {:.1} max {:.1}",
        q(0.0),
        q(0.1),
        q(0.5),
        q(0.9),
        q(1.0)
    );
    assert!(psnrs.iter().all(|&p| p >= 36.0));
    eprintln!(
        "{:?}",
        results
            .iter()
            .filter_map(|r| match r {
                Decision::Skipped(s) => Some(format!("{s:?}")),
                _ => None,
            })
            .take(10)
            .collect::<Vec<_>>()
    );
    assert!(after < before);
}
