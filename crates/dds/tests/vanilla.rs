//! Needs real game data:
//! `SKYRIM_DATA=... cargo test -p sky-dds --features decode -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use sky_dds::Dds;
use sky_vfs::Vfs;

#[derive(Default)]
struct Tally {
    hist: BTreeMap<String, (u64, u64, u64)>, // count, bytes, pixels
    failures: Vec<String>,
    cubemaps: u64,
    decoded: u64,
}

/// Reads and parses one texture; `sample` also decodes its full size.
fn check(vfs: &Vfs, p: &str, sample: bool, tally: &Mutex<Tally>) {
    let fail = |e: String| tally.lock().expect("lock").failures.push(e);
    let bytes = match vfs.read(p) {
        Ok(b) => b,
        Err(e) => return fail(format!("{p}: read: {e}")),
    };
    let d = match Dds::parse(&bytes) {
        Ok(d) => d,
        Err(e) => return fail(format!("{p}: {e}")),
    };
    {
        let mut t = tally.lock().expect("lock");
        t.cubemaps += u64::from(d.is_cubemap());
        let e = t
            .hist
            .entry(format!(
                "{:?}{}",
                d.format(),
                if d.is_srgb() { "-srgb" } else { "" }
            ))
            .or_default();
        e.0 += 1;
        e.1 += bytes.len() as u64;
        e.2 += u64::from(d.width()) * u64::from(d.height());
    }
    #[cfg(feature = "decode")]
    {
        // decode the smallest mip of face 0 to exercise every codec
        if sample {
            // full-size mip 0 on a sample so edge clipping is exercised
            match d.decode_rgba8(0, 0) {
                Ok(px) if px.len() as u64 == u64::from(d.width()) * u64::from(d.height()) * 4 => {}
                r => fail(format!("{p}: decode mip0: {:?}", r.map(|v| v.len()))),
            }
        }
        match d.decode_rgba8(0, d.mips() - 1) {
            Ok(_) => tally.lock().expect("lock").decoded += 1,
            Err(e) => fail(format!("{p}: decode: {e}")),
        }
    }
    #[cfg(not(feature = "decode"))]
    let _ = sample;
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn parse_every_vanilla_dds() {
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let mut b = Vfs::builder();
    for i in 0..=8 {
        let p = data.join(format!("Skyrim - Textures{i}.bsa"));
        if p.exists() {
            b = b.archive(p);
        }
    }
    let vfs = b.build().expect("build vfs");
    let paths: Vec<String> = vfs
        .list("textures/")
        .filter(|p| p.ends_with(".dds"))
        .map(String::from)
        .collect();
    assert!(!paths.is_empty(), "no textures found");

    // One thread per core, each taking the next file.
    let next = AtomicUsize::new(0);
    let tally = Mutex::new(Tally::default());
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let idx = next.fetch_add(1, Ordering::Relaxed);
                    let Some(p) = paths.get(idx) else { break };
                    check(&vfs, p, idx.is_multiple_of(50), &tally);
                }
            });
        }
    });
    let Tally {
        hist,
        failures,
        cubemaps,
        decoded,
    } = tally.into_inner().expect("lock");
    println!(
        "textures: {}  cubemaps: {cubemaps}  decoded: {decoded}",
        paths.len()
    );
    for (f, (n, bytes, px)) in &hist {
        println!(
            "{f:>14}: {n:>7} files {:>10.1} MiB  {:>8.1} Mpx(top mip)",
            *bytes as f64 / 1048576.0,
            *px as f64 / 1e6
        );
    }
    println!("failures: {}", failures.len());
    for f in failures.iter().take(50) {
        println!("  {f}");
    }
    assert!(failures.is_empty(), "{} failures", failures.len());
}
