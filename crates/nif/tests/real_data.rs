//! Needs real game data:
//! `SKYRIM_DATA=... cargo test -p sky-nif --release -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

use sky_nif::{Block, Nif};
use sky_vfs::Vfs;

#[derive(Default)]
struct Stats {
    files: usize,
    blocks: usize,
    meshes: usize,
    vertices: usize,
    triangles: usize,
    unknown: BTreeMap<String, usize>,
    decoded: BTreeMap<String, usize>,
    failures: Vec<(String, String)>,
    partition_mismatches: usize,
}

fn check(path: &str, data: &[u8], st: &mut Stats) {
    st.files += 1;
    let nif = match Nif::parse(data) {
        Ok(n) => n,
        Err(e) => {
            st.failures.push((path.to_owned(), e.to_string()));
            return;
        }
    };
    st.blocks += nif.blocks().len();
    // Vanilla files must decode cleanly: a degraded block counts as a failure.
    for w in nif.warnings() {
        st.failures.push((path.to_owned(), w.error.to_string()));
    }
    for (i, b) in nif.blocks().iter().enumerate() {
        let type_name = nif.type_name(i as u32).unwrap_or("?").to_owned();
        if b.is_unknown() {
            *st.unknown.entry(type_name).or_default() += 1;
        } else {
            *st.decoded.entry(type_name).or_default() += 1;
        }
        if let Block::SkinPartition(p) = b {
            for part in &p.partitions {
                // Pins SSE indexing: both triangle lists are identical and
                // index the shared buffer, so every corner is a vertex the
                // partition maps (i.e. appears in its vertex map).
                let global = part
                    .triangles_copy
                    .iter()
                    .flatten()
                    .all(|i| part.vertex_map.contains(i));
                if part.triangles != part.triangles_copy || !global {
                    st.partition_mismatches += 1;
                }
            }
        }
    }
    for m in nif.meshes() {
        match m {
            Ok(m) => {
                st.meshes += 1;
                st.vertices += m.positions.len();
                st.triangles += m.indices.len() / 3;
            }
            Err(e) => st
                .failures
                .push((path.to_owned(), format!("meshes(): {e}"))),
        }
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn parse_every_vanilla_nif() {
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let vfs = Vfs::builder()
        .archive(data.join("Skyrim - Meshes0.bsa"))
        .archive(data.join("Skyrim - Meshes1.bsa"))
        .build()
        .expect("mount mesh archives");
    let mut paths: Vec<&str> = vfs
        .list("meshes/")
        .filter(|p| p.ends_with(".nif"))
        .collect();
    paths.sort_unstable();
    assert!(!paths.is_empty(), "no .nif files found");

    let t = Instant::now();
    let total = Mutex::new(Stats::default());
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    let chunk = paths.len().div_ceil(threads);
    std::thread::scope(|s| {
        for part in paths.chunks(chunk) {
            let vfs = &vfs;
            let total = &total;
            s.spawn(move || {
                let mut st = Stats::default();
                for p in part {
                    match vfs.read(p) {
                        Ok(bytes) => check(p, &bytes, &mut st),
                        Err(e) => st.failures.push((p.to_string(), format!("read: {e}"))),
                    }
                }
                let mut t = total.lock().expect("stats lock");
                t.files += st.files;
                t.blocks += st.blocks;
                t.meshes += st.meshes;
                t.vertices += st.vertices;
                t.triangles += st.triangles;
                t.partition_mismatches += st.partition_mismatches;
                t.failures.extend(st.failures);
                for (k, v) in st.unknown {
                    *t.unknown.entry(k).or_default() += v;
                }
                for (k, v) in st.decoded {
                    *t.decoded.entry(k).or_default() += v;
                }
            });
        }
    });
    let dt = t.elapsed();
    let st = total.into_inner().expect("stats lock");

    println!(
        "files: {}, blocks: {}, meshes: {}, vertices: {}, triangles: {}, time: {dt:?} ({threads} threads)",
        st.files, st.blocks, st.meshes, st.vertices, st.triangles
    );
    println!(
        "skin partitions whose triangles differ from the SSE copy or leave the vertex map: {}",
        st.partition_mismatches
    );
    println!("decoded block types ({}):", st.decoded.len());
    for (k, v) in &st.decoded {
        println!("  {v:>7}  {k}");
    }
    println!("unknown block types ({}):", st.unknown.len());
    let mut unknown: Vec<_> = st.unknown.iter().collect();
    unknown.sort_by(|a, b| b.1.cmp(a.1));
    for (k, v) in &unknown {
        println!("  {v:>7}  {k}");
    }
    println!("failures: {}", st.failures.len());
    let mut kinds: BTreeMap<String, (usize, &str)> = BTreeMap::new();
    for (p, e) in &st.failures {
        // Group by message with digits stripped, keep one example path.
        let key: String = e
            .split_whitespace()
            .filter(|w| !w.starts_with("0x") && !w.starts_with(|c: char| c.is_ascii_digit()))
            .collect::<Vec<_>>()
            .join(" ");
        kinds.entry(key).or_insert((0, p)).0 += 1;
    }
    for (k, (n, p)) in &kinds {
        println!("  {n:>6} x {k}  (e.g. {p})");
    }
    assert!(st.failures.is_empty(), "{} files failed", st.failures.len());
    assert_eq!(st.partition_mismatches, 0);
}

/// Truncates and corrupts a sample of real files: parsing must fail or
/// succeed, never panic.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn corrupted_real_files_never_panic() {
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let vfs = Vfs::builder()
        .archive(data.join("Skyrim - Meshes0.bsa"))
        .archive(data.join("Skyrim - Meshes1.bsa"))
        .build()
        .expect("mount mesh archives");
    let mut paths: Vec<&str> = vfs
        .list("meshes/")
        .filter(|p| p.ends_with(".nif"))
        .collect();
    paths.sort_unstable();
    let mut s: u64 = 0x2545_F491_4F6C_DD1D;
    let mut next = move || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    let mut cases = 0;
    for p in paths.iter().step_by(25) {
        let bytes = vfs.read(p).expect("read").into_owned();
        if bytes.is_empty() {
            continue;
        }
        for _ in 0..8 {
            let cut = (next() % bytes.len() as u64) as usize;
            assert!(
                Nif::parse(&bytes[..cut]).is_err(),
                "{p}: truncation at {cut} parsed"
            );
            let mut d = bytes.clone();
            for _ in 0..4 {
                let i = (next() % d.len() as u64) as usize;
                d[i] = (next() & 0xff) as u8;
            }
            if let Ok(nif) = Nif::parse(&d) {
                let _ = nif.meshes().count();
            }
            cases += 2;
        }
    }
    println!("{cases} corrupted inputs handled");
}
