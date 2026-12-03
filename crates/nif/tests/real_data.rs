//! Needs real game data:
//! `SKYRIM_DATA=... cargo test -p sky-nif --release -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Instant;

use sky_nif::{BSTriShape, Block, Nif};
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
    /// `path#shape` of BSTriShapes holding a non-finite position.
    non_finite: Vec<String>,
    /// BSTriShapes with a vertex outside their bound sphere, by how much
    /// (fraction of the radius; infinite for an absurd coordinate).
    outside_bound: Vec<(String, f32)>,
    bound_checked: usize,
    skinned_unbounded: usize,
    facegen: usize,
}

/// Vanilla shapes whose packed positions really are NaN (the same
/// `lightRays:0` effect shape, copied into four files). The list must match
/// exactly, so any new non-finite position fails the test.
const KNOWN_NON_FINITE: [&str; 4] = [
    "meshes/effects/irkngthandpipeexplosion.nif#lightRays:0",
    "meshes/magic/explosionatronachstormattack.nif#lightRays:0",
    "meshes/magic/explosionilusiondark01.nif#lightRays:0",
    "meshes/magic/tg08irkngthandmercershockwave.nif#lightRays:0",
];

/// A vertex may sit this far outside the bound sphere: absolute units plus
/// a fraction of the radius. Vanilla static shapes never exceed it.
const BOUND_TOLERANCE_ABS: f32 = 0.01;
const BOUND_TOLERANCE_REL: f32 = 0.001;
/// FaceGen geometry is morphed per NPC but keeps the template's sphere
/// (vanilla overshoots by up to 75% of the radius, on eye shapes).
const FACEGEN_TOLERANCE_REL: f32 = 1.0;
/// Magnitude cap for skinned shapes, which have no sphere to check against
/// (actors are a few hundred units; a cell is 4096).
const MAX_COORD: f32 = 1.0e5;

/// Value sanity for every BSTriShape with positions: every coordinate is
/// finite and every vertex lies inside the shape's
/// bound sphere. Skinned shapes leave the sphere at zero (their bounds come
/// from the skeleton), so they only get the magnitude check. Counting
/// blocks alone let a wrong position decoding (half floats read instead of
/// floats) pass unnoticed.
fn check_values(path: &str, nif: &Nif, st: &mut Stats) {
    for m in nif.meshes().flatten() {
        let Some(shape) = nif.get::<BSTriShape>(m.block) else {
            continue;
        };
        if m.positions.is_empty() {
            continue;
        }
        let id = format!("{path}#{}", m.name.as_deref().unwrap_or("?"));
        if m.positions.iter().flatten().any(|x| !x.is_finite()) {
            st.non_finite.push(id);
            continue;
        }
        let [cx, cy, cz] = shape.bound.center;
        let r = shape.bound.radius;
        if r == 0.0 && m.skin.is_some() {
            st.skinned_unbounded += 1;
            if m.positions.iter().flatten().any(|x| x.abs() > MAX_COORD) {
                st.outside_bound.push((id, f32::INFINITY));
            }
            continue;
        }
        let worst = m
            .positions
            .iter()
            .map(|p| ((p[0] - cx).powi(2) + (p[1] - cy).powi(2) + (p[2] - cz).powi(2)).sqrt() - r)
            .fold(f32::MIN, f32::max);
        let rel = if path.contains("/facegendata/") {
            st.facegen += 1;
            FACEGEN_TOLERANCE_REL
        } else {
            BOUND_TOLERANCE_REL
        };
        st.bound_checked += 1;
        if worst > BOUND_TOLERANCE_ABS + rel * r {
            st.outside_bound.push((id, worst / r.max(1e-6)));
        }
    }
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
    check_values(path, &nif, st);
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
                t.non_finite.extend(st.non_finite);
                t.outside_bound.extend(st.outside_bound);
                t.bound_checked += st.bound_checked;
                t.skinned_unbounded += st.skinned_unbounded;
                t.facegen += st.facegen;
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

    let mut non_finite = st.non_finite.clone();
    non_finite.sort();
    let mut outside = st.outside_bound.clone();
    outside.sort_by(|a, b| b.1.total_cmp(&a.1));
    println!(
        "value check: {} shapes inside their bound sphere ({} FaceGen), {} skinned with no sphere, {} outside, non-finite: {non_finite:?}",
        st.bound_checked,
        st.facegen,
        st.skinned_unbounded,
        outside.len()
    );
    for (p, over) in outside.iter().take(20) {
        println!("  outside by {:.1}% of radius: {p}", over * 100.0);
    }
    assert_eq!(non_finite, KNOWN_NON_FINITE, "non-finite positions changed");
    assert!(
        outside.is_empty(),
        "{} shapes leave their bound sphere",
        outside.len()
    );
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
