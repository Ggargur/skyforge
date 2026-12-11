//! Real-data check that every model the viewer can ask for around
//! Whiterun loads (#171): the references of the Tamriel cells around the
//! city, of every WhiterunWorld cell, of the Bannered Mare and of every
//! interior a load door of those cells leads to (the travel code prefetches
//! those). Each model key goes through the scene's own loader
//! ([`sky_render::ModelLoader`]) exactly as it would be drawn or
//! prefetched ([`sky_game::adapt::model_files`], then the viewer's
//! [`PhysicsSink`]). Needs the game data;
//! never runs in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --release --test models_real -- --ignored --nocapture`

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use sky_game::adapt::{self, CellRef};
use sky_game::exterior::{load_cell_with_refs, open_worldspace};
use sky_game::physics::PhysicsSink;
use sky_game::setup::assemble_interior;
use sky_game::sink::{RecordingScene, SceneSink};
use sky_game::water::WaterOptions;
use sky_loadorder::GlobalFormId;
use sky_render::{ModelLoader, ModelOptions};
use sky_world::{CellSpace, World, grid_of};

/// Tamriel cells around Whiterun: the city walls stand in (4..=7,
/// -4..=-1); four more cells on each side take in the farms, the stables,
/// the watchtower and the giant camps on the plains.
const TAMRIEL: (std::ops::RangeInclusive<i32>, std::ops::RangeInclusive<i32>) = (1..=10, -8..=2);

/// Model keys that fail to load in the vanilla data and that the original
/// game skips without a sign as well, with why. Empty: every model
/// referenced around Whiterun loads.
const EXPLAINED: &[(&str, &str)] = &[];

fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"))
}

/// The model keys of the references in `refs` (what the scene draws or
/// prefetches for them), each with the space it came from.
fn collect(refs: &[CellRef], space: &str, keys: &mut BTreeMap<String, String>) {
    for d in refs.iter().filter_map(|r| r.draw.as_ref()) {
        for k in adapt::model_files(&d.model, d.actor.as_deref()) {
            keys.entry(k).or_insert_with(|| space.to_owned());
        }
    }
}

/// The interiors the load doors of `refs` lead to.
fn door_interiors(world: &World<'_>, refs: &[CellRef], out: &mut BTreeSet<GlobalFormId>) {
    for t in refs.iter().filter_map(|r| r.teleport) {
        if let Some(cell) = world.reference_cell(t.door)
            && world.cell_space(cell) == Some(CellSpace::Interior)
        {
            out.insert(cell);
        }
    }
}

/// The references of every cell of worldspace `edid` in the grid ranges.
fn exterior_refs(
    world: &World<'_>,
    edid: &str,
    xs: std::ops::RangeInclusive<i32>,
    ys: std::ops::RangeInclusive<i32>,
    keys: &mut BTreeMap<String, String>,
    doors: &mut BTreeSet<GlobalFormId>,
) -> usize {
    let ws = world.worldspace_id(edid).expect("worldspace");
    let mut cells = 0;
    for x in xs {
        for y in ys.clone() {
            let cell = load_cell_with_refs(world, ws, x, y, true).expect("load cell");
            if cell.refs.is_empty() {
                continue;
            }
            cells += 1;
            collect(&cell.refs, &format!("{edid} ({x},{y})"), keys);
            door_interiors(world, &cell.refs, doors);
        }
    }
    cells
}

/// Loads every key on a few threads; returns the failures, by key.
fn load_all(loader: &ModelLoader, keys: &[String]) -> BTreeMap<String, String> {
    let threads = 4;
    let chunk = keys.len().div_ceil(threads).max(1);
    std::thread::scope(|s| {
        let jobs: Vec<_> = keys
            .chunks(chunk)
            .map(|part| {
                s.spawn(move || {
                    part.iter()
                        .filter_map(|k| loader.load(k).err().map(|e| (k.clone(), e)))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        jobs.into_iter()
            .flat_map(|j| j.join().expect("loader thread"))
            .collect()
    })
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_model_around_whiterun_loads() {
    let setup = open_worldspace(&data_dir(), None, None, "Tamriel", (5, -3)).expect("open");
    let world = &setup.world;
    let mut keys = BTreeMap::new();
    let mut doors = BTreeSet::new();
    let tamriel = exterior_refs(
        world, "Tamriel", TAMRIEL.0, TAMRIEL.1, &mut keys, &mut doors,
    );
    let ws = world.worldspace_id("WhiterunWorld").expect("WhiterunWorld");
    let ([x0, y0], [x1, y1]) = world
        .worldspace(ws)
        .expect("worldspace")
        .bounds
        .expect("WhiterunWorld bounds");
    let (lo, hi) = (grid_of(x0, y0), grid_of(x1, y1));
    let city = exterior_refs(
        world,
        "WhiterunWorld",
        lo.0.min(hi.0)..=lo.0.max(hi.0),
        lo.1.min(hi.1)..=lo.1.max(hi.1),
        &mut keys,
        &mut doors,
    );
    doors.insert(world.interior_id("WhiterunBanneredMare").expect("the Mare"));
    for &cell in &doors {
        let d = assemble_interior(world, cell, WaterOptions::default()).expect("interior");
        collect(&d.refs, &d.edid, &mut keys);
    }
    println!(
        "{tamriel} Tamriel cells, {city} WhiterunWorld cells, {} interiors: {} model keys",
        doors.len(),
        keys.len()
    );
    // What the scene is handed, through the sink the viewer uses (a load
    // door's destination is prefetched this way; drawn references go
    // through `add_references`, which drops the same keys): primitives
    // stay with the collision world.
    let mut scene = RecordingScene::default();
    PhysicsSink {
        scene: &mut scene,
        world: None,
    }
    .set_prefetch(keys.keys().cloned().collect(), Vec::new());
    let list = scene.prefetch.0;
    println!(
        "{} for the scene ({} primitives for the collision world only)",
        list.len(),
        keys.len() - list.len()
    );
    let t0 = std::time::Instant::now();
    let loader = ModelLoader::new(Arc::clone(&setup.vfs), ModelOptions::default());
    let failures = load_all(&loader, &list);
    println!("loaded in {:.2?}", t0.elapsed());
    // Grouped by the error with the path taken out of it.
    let mut by_cause: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for (k, e) in &failures {
        by_cause
            .entry(e.replace(k.as_str(), "<path>"))
            .or_default()
            .push(k);
    }
    for (cause, list) in &by_cause {
        println!("{cause}: {}", list.len());
        for k in list {
            println!("    {k} (from {})", keys[*k]);
        }
    }
    let unexplained: Vec<_> = failures
        .keys()
        .filter(|k| !EXPLAINED.iter().any(|(e, _)| e == k))
        .collect();
    assert!(
        unexplained.is_empty(),
        "{} of {} models fail to load: {unexplained:?}",
        unexplained.len(),
        list.len()
    );
}
