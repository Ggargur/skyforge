//! Needs real game data:
//! `SKYRIM_DATA=... cargo test -p sky-dds --features decode --release -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::PathBuf;

use sky_dds::Dds;
use sky_vfs::Vfs;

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

    let mut hist: BTreeMap<String, (u64, u64, u64)> = BTreeMap::new(); // count, bytes, pixels
    let mut failures = Vec::new();
    let mut cubemaps = 0;
    #[allow(unused_mut)]
    let mut decoded = 0u64;
    for (idx, p) in paths.iter().enumerate() {
        #[allow(unused_variables)]
        let sample = idx % 50 == 0;
        let bytes = match vfs.read(p) {
            Ok(b) => b,
            Err(e) => {
                failures.push(format!("{p}: read: {e}"));
                continue;
            }
        };
        match Dds::parse(&bytes) {
            Ok(d) => {
                let e = hist
                    .entry(format!(
                        "{:?}{}",
                        d.format(),
                        if d.is_srgb() { "-srgb" } else { "" }
                    ))
                    .or_default();
                e.0 += 1;
                e.1 += bytes.len() as u64;
                e.2 += u64::from(d.width()) * u64::from(d.height());
                cubemaps += u64::from(d.is_cubemap());
                #[cfg(feature = "decode")]
                {
                    // decode the smallest mip of face 0 to exercise every codec
                    if sample {
                        // full-size mip 0 on a sample so edge clipping is exercised
                        match d.decode_rgba8(0, 0) {
                            Ok(px)
                                if px.len() as u64
                                    == u64::from(d.width()) * u64::from(d.height()) * 4 => {}
                            r => {
                                failures.push(format!("{p}: decode mip0: {:?}", r.map(|v| v.len())))
                            }
                        }
                    }
                    match d.decode_rgba8(0, d.mips() - 1) {
                        Ok(_) => decoded += 1,
                        Err(e) => failures.push(format!("{p}: decode: {e}")),
                    }
                }
            }
            Err(e) => failures.push(format!("{p}: {e}")),
        }
    }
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
