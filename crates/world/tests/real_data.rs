//! Real game data. Run with:
//! `SKYRIM_DATA=/path/to/Data cargo test --release -p sky-world -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use sky_world::{SkipReason, World};

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

/// Meshes referenced by vanilla developer test cells (and one duplicated
/// navmesh-generation cell) that Bethesda did not ship in the BSAs. They are
/// the only expected misses.
const SHIPPED_BROKEN: [&str; 8] = [
    "meshes/architecture/farmhouse/farmwall01.nif",
    "meshes/architecture/farmhouse/farmwallentrance02.nif",
    "meshes/dlc01/architecture/snowelfruins/testbossroom01.nif",
    "meshes/effects/testlightingspheres.nif",
    "meshes/effects/testphosdrips01.nif",
    "meshes/effects/testpuddle01.nif",
    "meshes/effects/testteapot01.nif",
    "meshes/magic/fxfirepillar01.nif",
];

fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var("SKYRIM_DATA").expect("set SKYRIM_DATA to the Data directory"))
}

fn vanilla_vfs(dir: &std::path::Path) -> sky_vfs::Vfs {
    let mut bsas: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("read data dir")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            let n = p
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            n.ends_with(".bsa")
                && (n.starts_with("skyrim - ")
                    || ["update", "dawnguard", "hearthfires", "dragonborn"]
                        .iter()
                        .any(|m| n.starts_with(m)))
        })
        .collect();
    bsas.sort();
    sky_vfs::Vfs::builder()
        .archives(&bsas)
        .build()
        .expect("vfs")
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn assemble_vanilla_interiors() {
    let dir = data_dir();
    let t = Instant::now();
    let world = World::open(&dir, &MASTERS).expect("world");
    let build = t.elapsed();
    let st = world.stats();
    println!(
        "index build: {build:?} ({} plugins, {} records, {} interior cells)",
        st.plugins, st.records, st.interior_cells
    );

    let vfs = vanilla_vfs(&dir);

    for edid in [
        "WhiterunBanneredMare",
        "RiverwoodSleepingGiantInn",
        "WhiterunDragonsreachBasement",
    ] {
        let t = Instant::now();
        let scene = world.interior(edid).expect(edid);
        let dt = t.elapsed();
        let missing: Vec<_> = scene
            .instances
            .iter()
            .filter(|i| !vfs.exists(&i.model))
            .map(|i| i.model.to_string())
            .collect();
        println!(
            "{edid}: {} instances, {} lights, {} skipped ({} problems), lighting {}, {dt:?}",
            scene.instances.len(),
            scene.lights.len(),
            scene.skipped.len(),
            scene.problems().count(),
            scene.lighting.is_some(),
        );
        assert!(!scene.instances.is_empty(), "{edid}");
        assert!(!scene.lights.is_empty(), "{edid}");
        assert!(missing.is_empty(), "{edid}: missing models {missing:?}");
        assert_eq!(scene.problems().count(), 0, "{edid}");
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn assemble_every_vanilla_interior() {
    let dir = data_dir();
    let world = World::open(&dir, &MASTERS).expect("world");
    let vfs = vanilla_vfs(&dir);

    let mut edids: Vec<&str> = world.interior_edids().collect();
    edids.sort_unstable();
    let t = Instant::now();
    let (mut instances, mut lights, mut disabled) = (0usize, 0usize, 0usize);
    let mut no_model: BTreeMap<String, usize> = BTreeMap::new();
    let mut problems: Vec<String> = Vec::new();
    let mut missing: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut no_lighting = 0usize;
    for edid in &edids {
        let scene = match world.interior(edid) {
            Ok(s) => s,
            Err(e) => {
                problems.push(format!("{edid}: {e}"));
                continue;
            }
        };
        instances += scene.instances.len();
        lights += scene.lights.len();
        disabled += scene
            .instances
            .iter()
            .filter(|i| i.flags.initially_disabled)
            .count();
        no_lighting += usize::from(scene.lighting.is_none());
        for i in &scene.instances {
            if !vfs.exists(&i.model) {
                missing
                    .entry(i.model.to_string())
                    .or_default()
                    .push((*edid).to_owned());
            }
        }
        for s in &scene.skipped {
            match &s.reason {
                SkipReason::NoModel(sig) => *no_model.entry(sig.to_string()).or_default() += 1,
                other => problems.push(format!("{edid}: {:?} {:?} {other:?}", s.reference, s.base)),
            }
        }
    }
    println!(
        "{} cells assembled in {:?}: {instances} instances ({disabled} initially disabled), {lights} lights, {no_lighting} without XCLL",
        edids.len(),
        t.elapsed()
    );
    println!("base records without a model, by type: {no_model:?}");
    println!("problems: {}", problems.len());
    for p in problems.iter().take(30) {
        println!("  {p}");
    }
    println!("missing models: {}", missing.len());
    for (m, cells) in missing.iter().take(30) {
        println!("  {m} (e.g. {})", cells[0]);
    }
    assert!(problems.is_empty(), "unresolved/failed references");
    let unexpected: Vec<_> = missing
        .keys()
        .filter(|m| !SHIPPED_BROKEN.contains(&m.as_str()))
        .collect();
    assert!(
        unexpected.is_empty(),
        "models absent from the BSAs: {unexpected:?}"
    );
}
