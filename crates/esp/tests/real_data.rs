//! Integration tests against real game data. Run with:
//! `SKYRIM_DATA=/path/to/Data cargo test --release -p sky-esp -- --ignored --nocapture`

use std::path::PathBuf;
use std::time::Instant;

use sky_esp::{Entries, Entry, Plugin, Subrecords};

fn data_dir() -> PathBuf {
    PathBuf::from(
        std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA must point to the Data directory"),
    )
}

#[derive(Debug, Default)]
struct Stats {
    groups: u64,
    records: u64,
    compressed: u64,
    subrecords: u64,
    inflated_bytes: u64,
    max_depth: usize,
}

fn walk(entries: Entries<'_>, depth: usize, s: &mut Stats) {
    s.max_depth = s.max_depth.max(depth);
    for e in entries {
        match e.expect("entry") {
            Entry::Group(g) => {
                s.groups += 1;
                walk(g.entries(), depth + 1, s);
            }
            Entry::Record(r) => {
                s.records += 1;
                if r.is_compressed() {
                    s.compressed += 1;
                    let d = r.data().expect("decompress");
                    s.inflated_bytes += d.len() as u64;
                    for sub in Subrecords::new(&d) {
                        sub.expect("subrecord");
                        s.subrecords += 1;
                    }
                } else {
                    for sub in r.subrecords().expect("subrecords") {
                        sub.expect("subrecord");
                        s.subrecords += 1;
                    }
                }
            }
        }
    }
}

fn check(name: &str) -> (Plugin<'static>, Stats) {
    let path = data_dir().join(name);
    let t = Instant::now();
    let plugin = Plugin::open(&path).expect("open plugin");
    let mut s = Stats::default();
    walk(plugin.entries(), 0, &mut s);
    let elapsed = t.elapsed();
    let h = plugin.header();
    println!(
        "{name}: {:.1} MiB, HEDR v{} num_records={} masters={:?} flags={:#x}\n  walked {} groups + {} records ({} compressed, {:.1} MiB inflated), {} subrecords, max depth {} in {:.3?}",
        plugin.bytes().len() as f64 / 1048576.0,
        h.version,
        h.num_records,
        h.masters,
        h.flags,
        s.groups,
        s.records,
        s.compressed,
        s.inflated_bytes as f64 / 1048576.0,
        s.subrecords,
        s.max_depth,
        elapsed
    );
    // Fast path: plain record iterator without decoding anything.
    let t = Instant::now();
    let n = plugin
        .records()
        .inspect(|r| assert!(r.is_ok(), "{r:?}"))
        .count() as u64;
    println!("  records() walk only: {n} records in {:.3?}", t.elapsed());
    assert_eq!(n, s.records);
    // HEDR's count covers records *and* groups (excluding TES4 itself).
    assert_eq!(h.num_records as u64, s.records + s.groups);
    (plugin, s)
}

#[test]
#[ignore = "requires SKYRIM_DATA"]
fn skyrim_esm() {
    let (p, s) = check("Skyrim.esm");
    let h = p.header();
    assert!(h.masters.is_empty());
    assert!(h.is_master());
    assert!(h.is_localized());
    assert!(s.records > 100_000);
    assert!(s.compressed > 1_000);
    assert!(p.top_group(sky_esp::Signature(*b"WEAP")).unwrap().is_some());
}

#[test]
#[ignore = "requires SKYRIM_DATA"]
fn update_esm() {
    let (p, s) = check("Update.esm");
    assert!(p.header().is_master());
    assert!(
        p.header()
            .masters
            .iter()
            .any(|m| m.eq_ignore_ascii_case("Skyrim.esm"))
    );
    assert!(s.records > 0);
}

#[test]
#[ignore = "requires SKYRIM_DATA"]
fn dawnguard_esm() {
    let (p, s) = check("Dawnguard.esm");
    assert!(p.header().is_master());
    assert!(
        p.header()
            .masters
            .iter()
            .any(|m| m.eq_ignore_ascii_case("Skyrim.esm"))
    );
    assert!(s.records > 1_000);
}
