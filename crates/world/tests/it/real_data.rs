//! Real game data. Run with:
//! `SKYRIM_DATA=/path/to/Data cargo test -p sky-world -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Instant;

use sky_loadorder::GlobalFormId;
use sky_records::RecordView;
use sky_world::base_facts::base_facts;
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
            .filter(|i| !i.is_primitive() && !vfs.exists(&i.model))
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
    // `XPRM` boxes and spheres: trigger and collision volumes, no file.
    let mut primitives = 0usize;
    // Placed leveled items whose list gave nothing: a chance none, or a
    // sublist the masters leave empty (`LItemPoisonDrainBlock`).
    let mut nothing_rolled = 0usize;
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
            if i.is_primitive() {
                primitives += 1;
            } else if !vfs.exists(&i.model) {
                missing
                    .entry(i.model.to_string())
                    .or_default()
                    .push((*edid).to_owned());
            }
        }
        for s in &scene.skipped {
            match &s.reason {
                SkipReason::NoModel(sig) => *no_model.entry(sig.to_string()).or_default() += 1,
                SkipReason::NothingRolled => nothing_rolled += 1,
                other => problems.push(format!("{edid}: {:?} {:?} {other:?}", s.reference, s.base)),
            }
        }
    }
    println!(
        "{} cells assembled in {:?}: {instances} instances ({disabled} initially disabled), {lights} lights, {no_lighting} without XCLL",
        edids.len(),
        t.elapsed()
    );
    println!("base records without a model, by type: {no_model:?}; {primitives} primitive volumes");
    println!("leveled items that gave nothing: {nothing_rolled}");
    // 45 in these interiors when this was written.
    assert!(nothing_rolled < 300, "{nothing_rolled} gave nothing");
    assert!(
        primitives > 1000,
        "vanilla interiors have trigger boxes: {primitives}"
    );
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

/// Checks the rotation sign on vanilla data. A door's `XTEL` spawn point is in
/// front of the destination door, and the player spawns facing away from it,
/// so the spawn offset from that door must lie along the heading. With
/// clockwise-positive angles the heading is `(sin z, cos z)`.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn door_teleport_headings_are_clockwise_positive() {
    use sky_records::{RecordBody, RecordView, Refr};
    let world = World::open(data_dir(), &MASTERS).expect("world");
    let (mut n, mut cw, mut ccw) = (0u32, 0u32, 0u32);
    for edid in world.interior_edids() {
        let scene = world.interior(edid).expect("scene");
        for i in scene.instances.iter().filter(|i| &i.base_type.0 == b"DOOR") {
            let Some(Ok(rec)) = world.record(i.reference) else {
                continue;
            };
            let Ok(body) = RecordBody::new(&rec) else {
                continue;
            };
            let Ok(Refr(r)) = Refr::decode(&body, false) else {
                continue;
            };
            let (Some(t), Some(plugin)) = (r.teleport, world.winner(i.reference)) else {
                continue;
            };
            let Ok(dest) = world.load_order().resolve(plugin, t.destination.raw()) else {
                continue;
            };
            let Some(Ok(drec)) = world.record(dest) else {
                continue;
            };
            let Ok(dbody) = RecordBody::new(&drec) else {
                continue;
            };
            let Some(dp) = Refr::decode(&dbody, false).ok().and_then(|d| d.0.placement) else {
                continue;
            };
            let (vx, vy) = (
                t.position[0] - dp.position[0],
                t.position[1] - dp.position[1],
            );
            let len = vx.hypot(vy);
            if len < 20.0 {
                continue;
            }
            let (vx, vy) = (vx / len, vy / len);
            let (s, c) = t.rotation[2].sin_cos();
            n += 1;
            cw += u32::from(vx * s + vy * c > 0.9);
            ccw += u32::from(-vx * s + vy * c > 0.9);
        }
    }
    println!("{n} door teleports: clockwise match {cw}, counter-clockwise match {ccw}");
    assert!(n > 500);
    assert!(cw * 10 > n * 9, "clockwise heading should match >90%");
    assert!(ccw * 2 < cw);
}

/// Exterior cells of Tamriel around Whiterun and Riverwood: grid lookup,
/// persistent references assigned by position, landscape with textures
/// that exist in the archives, and seamless heights between neighbours.
#[test]
#[ignore]
fn assemble_tamriel_around_whiterun_and_riverwood() {
    let dir = data_dir();
    let t0 = Instant::now();
    let world = World::open(&dir, &MASTERS).expect("world");
    println!("indexed in {:.2?}: {:?}", t0.elapsed(), world.stats());
    let tam = world.worldspace_id("Tamriel").expect("Tamriel");
    let ws = world.worldspace(tam).expect("wrld");
    println!("{ws:?}");
    let vfs = vanilla_vfs(&dir);
    assert!(
        vfs.exists(sky_world::DEFAULT_LAND_DIFFUSE),
        "default land texture"
    );

    // (name, centre, a model path fragment expected nearby)
    for (name, (cx, cy), fragment) in [
        ("Whiterun", (4, -3), "whiterun"),
        ("Riverwood", (5, -11), "riverwood"),
    ] {
        let t = Instant::now();
        let mut found = 0;
        let mut cells = 0;
        for y in cy - 1..=cy + 1 {
            for x in cx - 1..=cx + 1 {
                let c = world.exterior(tam, x, y).expect("assemble").expect("cell");
                cells += 1;
                if (x, y) == (cx, cy) {
                    assert!(c.scene.edid.starts_with(name), "{}", c.scene.edid);
                }
                let land = c.land.as_ref().expect("land");
                let h = land.heights.as_ref().expect("heights");
                for q in &land.quadrants {
                    assert!(vfs.exists(&q.base.diffuse), "{}", q.base.diffuse);
                    for l in &q.layers {
                        assert!(vfs.exists(&l.texture.diffuse), "{}", l.texture.diffuse);
                    }
                }
                // VNML agrees with the slope of the heights (x east, y north).
                let n = land.normals.as_ref().expect("normals");
                let mut agree = 0.0;
                for r in 1..32 {
                    for c in 1..32 {
                        let dx = (h[r * 33 + c + 1] - h[r * 33 + c - 1]) / 256.0;
                        let dy = (h[(r + 1) * 33 + c] - h[(r - 1) * 33 + c]) / 256.0;
                        let s = [-dx, -dy, 1.0];
                        let v = n[r * 33 + c].map(f32::from);
                        let dot: f32 = (0..3).map(|i| s[i] * v[i]).sum();
                        let len = |a: [f32; 3]| a.iter().map(|x| x * x).sum::<f32>().sqrt();
                        agree += dot / (len(s) * len(v));
                    }
                }
                let agree = agree / (31.0 * 31.0);
                assert!(agree > 0.95, "VNML vs heights {agree}");
                // The east neighbour's west column equals our east column.
                if let Some(e) = world.exterior(tam, x + 1, y).expect("east") {
                    let eh = e.land.and_then(|l| l.heights).expect("east heights");
                    for r in 0..33 {
                        assert_eq!(h[r * 33 + 32], eh[r * 33], "seam {x},{y} row {r}");
                    }
                }
                found += c
                    .scene
                    .instances
                    .iter()
                    .filter(|i| i.model.contains(fragment))
                    .count();
                let p = c
                    .scene
                    .instances
                    .iter()
                    .filter(|i| i.flags.persistent)
                    .count();
                println!(
                    "{name} ({x},{y}) {:?}: {} instances ({p} persistent), {} lights, height {:.0}..{:.0}",
                    c.scene.edid,
                    c.scene.instances.len(),
                    c.scene.lights.len(),
                    h.iter().copied().fold(f32::MAX, f32::min),
                    h.iter().copied().fold(f32::MIN, f32::max),
                );
                for i in c.scene.instances.iter().filter(|i| i.flags.persistent) {
                    let p = i.transform.position;
                    assert_eq!(sky_world::grid_of(p[0], p[1]), (x, y));
                }
            }
        }
        println!(
            "{name}: {cells} cells in {:.2?}, {found} '{fragment}' meshes",
            t.elapsed()
        );
        assert!(found > 0, "no {fragment} meshes around {name}");
    }
}

/// Every `ACHR` of every vanilla interior gets an appearance whose
/// skeleton and models exist; prints the Bannered Mare's actors.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn actor_appearances_of_vanilla_interiors() {
    let dir = data_dir();
    let world = World::open(&dir, &MASTERS).expect("world");
    let vfs = vanilla_vfs(&dir);
    let mare = world.interior("WhiterunBanneredMare").expect("mare");
    for a in &mare.actors {
        let ap = &a.appearance;
        println!(
            "{:?} base {:?} traits {:?} female {} weight {:.2} height {:.3} {}",
            a.reference, a.base, ap.traits, ap.female, ap.weight, ap.height, ap.skeleton
        );
        for p in &ap.parts {
            println!(
                "    {:?} {} hide {:#x} w {}",
                p.kind, p.model, p.hidden_slots, p.weighted
            );
        }
    }
    assert!(mare.actors.len() >= 5, "{} actors", mare.actors.len());

    let mut edids: Vec<&str> = world.interior_edids().collect();
    edids.sort_unstable();
    let t = Instant::now();
    let (mut actors, mut parts) = (0usize, 0usize);
    let mut errors: BTreeMap<String, usize> = BTreeMap::new();
    let mut missing: BTreeMap<String, usize> = BTreeMap::new();
    for edid in &edids {
        let Ok(scene) = world.interior(edid) else {
            continue;
        };
        for s in &scene.skipped {
            if let SkipReason::Actor(e) = &s.reason {
                let kind = format!("{e:?}");
                let kind = kind.split('(').next().unwrap_or_default().to_owned();
                *errors.entry(kind).or_default() += 1;
            }
        }
        for a in &scene.actors {
            actors += 1;
            let ap = &a.appearance;
            let paths = std::iter::once(ap.skeleton.as_str())
                .chain(ap.parts.iter().map(|p| p.model.as_str()));
            for m in paths {
                parts += 1;
                if !vfs.exists(m) {
                    *missing.entry(m.to_owned()).or_default() += 1;
                }
            }
        }
    }
    println!(
        "{} cells: {actors} actors, {parts} models in {:?}; errors {errors:?}",
        edids.len(),
        t.elapsed()
    );
    println!("missing models: {}", missing.len());
    for (m, n) in missing.iter().take(20) {
        println!("  {m} x{n}");
    }
    assert!(actors > 1000);
    let (heads, other): (Vec<_>, Vec<_>) =
        missing.iter().partition(|(m, _)| m.contains("/facegeom/"));
    let count = |v: &[(&String, &usize)]| v.iter().map(|(_, n)| **n).sum::<usize>();
    println!(
        "missing FaceGen heads: {} refs, other models: {} refs {other:?}",
        count(&heads),
        count(&other)
    );
    assert!(
        count(&other) * 1000 < parts,
        "actor models missing: {other:?}"
    );
}

/// Every human actor of the vanilla interiors has a FaceGen head (the 3236
/// actors without one are creatures, undead and automata whose head is part
/// of their body). With the FaceGen files hidden, every human actor gets a
/// head from head parts whose models and textures exist.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn actors_without_facegen_get_head_parts() {
    const HUMAN: &str = "meshes/actors/character/";
    let dir = data_dir();
    let vfs = std::sync::Arc::new(vanilla_vfs(&dir));
    for hide_facegen in [false, true] {
        let probe = std::sync::Arc::clone(&vfs);
        let world = World::open(&dir, &MASTERS)
            .expect("world")
            .with_asset_probe(std::sync::Arc::new(move |p: &str| {
                probe.exists(p) && !(hide_facegen && p.contains("/facegeom/"))
            }));
        let mut edids: Vec<&str> = world.interior_edids().collect();
        edids.sort_unstable();
        let t = Instant::now();
        let (mut actors, mut human, mut facegen, mut built) = (0usize, 0usize, 0usize, 0usize);
        let (mut headless_human, mut headless_other, mut hair, mut morphs) = (0usize, 0, 0, 0);
        let mut missing: BTreeMap<String, usize> = BTreeMap::new();
        let mut tex_missing: BTreeMap<String, usize> = BTreeMap::new();
        for edid in &edids {
            let Ok(scene) = world.interior(edid) else {
                continue;
            };
            for a in &scene.actors {
                actors += 1;
                let ap = &a.appearance;
                let is_human = ap.skeleton.starts_with(HUMAN);
                human += usize::from(is_human);
                let heads: Vec<_> = ap
                    .parts
                    .iter()
                    .filter(|p| p.kind == sky_world::actors::PartKind::Head)
                    .collect();
                if heads.iter().any(|p| p.model.contains("/facegeom/")) {
                    facegen += 1;
                } else if !heads.is_empty() {
                    built += 1;
                } else if is_human {
                    headless_human += 1;
                } else {
                    headless_other += 1;
                }
                hair += usize::from(ap.hair_color.is_some());
                morphs += usize::from(ap.face_morphs.is_some());
                for p in &heads {
                    if !p.model.contains("/facegeom/") && !vfs.exists(&p.model) {
                        *missing.entry(p.model.clone()).or_default() += 1;
                    }
                    // A few texture sets name files that were never shipped
                    // (the renderer falls back to its neutral textures).
                    for (_, t) in &p.textures {
                        if !vfs.exists(t) {
                            *tex_missing.entry(t.clone()).or_default() += 1;
                        }
                    }
                }
            }
        }
        println!(
            "FaceGen files {}: {actors} actors ({human} human) in {:?}: {facegen} FaceGen heads, \
             {built} built from head parts, {headless_human} human and {headless_other} other \
             without a head; {hair} with a hair colour, {morphs} with face morphs",
            if hide_facegen { "hidden" } else { "present" },
            t.elapsed()
        );
        println!("missing models: {missing:?}; missing textures: {tex_missing:?}");
        assert!(missing.is_empty(), "{missing:?}");
        assert_eq!(headless_human, 0);
        if hide_facegen {
            // Every human actor gets a built head; no other actor does.
            assert_eq!(built, human);
            assert_eq!(facegen, 0);
        } else {
            assert_eq!(facegen + built, human);
        }
    }
}

/// Vanilla places corpses as `ACHR`s flagged "starts dead"; most carry
/// their ragdoll's pose (`XRGD`).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn some_vanilla_actors_start_dead() {
    let dir = data_dir();
    let world = World::open(&dir, &MASTERS).expect("world");
    let mut edids: Vec<&str> = world.interior_edids().collect();
    edids.sort_unstable();
    let (mut dead, mut with_pose) = (0usize, 0usize);
    let mut sizes: BTreeMap<usize, usize> = BTreeMap::new();
    for edid in &edids {
        let Ok(scene) = world.interior(edid) else {
            continue;
        };
        for a in scene.actors.iter().filter(|a| a.flags.starts_dead) {
            dead += 1;
            let Some(Ok(rec)) = world.record(a.reference) else {
                continue;
            };
            let xrgd = rec
                .subrecords()
                .into_iter()
                .flatten()
                .flatten()
                .find(|s| &s.signature.0 == b"XRGD")
                .map(|s| s.data.len());
            if let Some(n) = xrgd {
                with_pose += 1;
                *sizes.entry(n).or_default() += 1;
            }
            if dead <= 10 {
                println!("{edid}: {:?} base {:?} XRGD {xrgd:?}", a.reference, a.base);
            }
        }
    }
    println!("{dead} dead actors, {with_pose} with XRGD; sizes {sizes:?}");
    assert!(dead > 50, "{dead}");
}

/// The merged `INFO` order of every topic agrees with the winning
/// records' `PNAM` (the `INFO` before), and the per-signature lists are
/// quick.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn topic_infos_follow_pnam_over_the_official_masters() {
    let world = World::open(data_dir(), &MASTERS).expect("world");
    let t = cpu_time::ThreadTime::now();
    let topics = world.ids_with_signature(*b"DIAL");
    let first = t.elapsed();
    let t = cpu_time::ThreadTime::now();
    let globals = world.ids_with_signature(*b"GLOB");
    let later = t.elapsed();
    eprintln!(
        "{} topics in {first:?} (builds the lists), {} globals in {later:?}",
        topics.len(),
        globals.len()
    );
    assert!(later < std::time::Duration::from_millis(5), "{later:?}");
    let (mut infos, mut chained, mut wrong) = (0, 0, Vec::new());
    for topic in world.topics_with_infos() {
        let list = world.topic_infos(topic);
        for (i, &info) in list.iter().enumerate() {
            infos += 1;
            let previous = world
                .with_record(info, |r, body| {
                    sky_esp::Subrecords::new(body.data())
                        .filter_map(Result::ok)
                        .find(|s| s.signature.0 == *b"PNAM")
                        .and_then(|s| <[u8; 4]>::try_from(s.data).ok())
                        .map(u32::from_le_bytes)
                        .filter(|raw| *raw != 0)
                        .and_then(|raw| {
                            sky_records::FormRef(raw)
                                .resolve(world.load_order(), r.plugin)
                                .ok()
                        })
                })
                .and_then(Result::ok)
                .flatten();
            let Some(p) = previous.filter(|p| list.contains(p)) else {
                continue;
            };
            chained += 1;
            // Right after its `PNAM`, or behind the responses later
            // plugins put after the same one (two DLC do that twice).
            let at = list.iter().position(|x| *x == p).expect("listed");
            let between = list.get(at + 1..i).unwrap_or(&[]);
            if at >= i || between.iter().any(|x| x.0 >> 32 <= info.0 >> 32) {
                wrong.push((topic, info, p));
            }
        }
    }
    eprintln!(
        "{infos} INFOs, {chained} with a PNAM in their topic, {} out of place",
        wrong.len()
    );
    for &(topic, info, p) in &wrong {
        eprintln!(
            "  {topic:x?}: {info:x?} should follow {p:x?} in {:x?}",
            world.topic_infos(topic)
        );
    }
    assert!(infos > 40_000 && chained > 5_000);
    assert!(wrong.is_empty());
}

/// The blood caps of every vanilla race with a decapitation armor
/// (`RACE` `DNAM`) ship; the ten playable races have both the neck's and
/// the head's for both sexes. Races whose armor has no addon for them
/// (the vampire variants, the Dremora, ...) get none: listed.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_race_decapitation_resolves() {
    use sky_world::actors::{ActorRecords, Form, decapitation};
    let dir = data_dir();
    let world = World::open(&dir, &MASTERS).expect("world");
    let vfs = vanilla_vfs(&dir);
    let mut with = 0;
    let mut missing = Vec::new();
    let mut none = Vec::new();
    let mut whole = Vec::new();
    for id in world.ids_with_signature(*b"RACE") {
        let Some(Form::Race(r)) = world.form(id) else {
            continue;
        };
        if r.decapitate_armor.iter().all(Option::is_none) {
            continue;
        }
        with += 1;
        let edid = world.edid_of(id).unwrap_or_default();
        for female in [false, true] {
            let Some(d) = decapitation(&world, id, female) else {
                none.push(format!("{edid} female={female}"));
                continue;
            };
            if d.neck.is_some() && d.head.is_some() {
                whole.push(edid.clone());
            }
            for (model, _) in d.neck.iter().chain(&d.head) {
                if !vfs.exists(model) {
                    missing.push(format!("{edid}: {model} not shipped"));
                }
            }
        }
    }
    println!("{with} races with a decapitation armor; without caps: {none:?}");
    assert!(with >= 10, "{with}");
    assert!(missing.is_empty(), "{missing:#?}");
    for race in [
        "NordRace",
        "ImperialRace",
        "BretonRace",
        "RedguardRace",
        "HighElfRace",
        "WoodElfRace",
        "DarkElfRace",
        "OrcRace",
        "ArgonianRace",
        "KhajiitRace",
    ] {
        let n = whole.iter().filter(|e| *e == race).count();
        assert_eq!(n, 2, "{race}: both caps for both sexes");
    }
}

/// What lights the side of Sinmir away from the fire (#376): the Bannered
/// Mare inherits its ambient, and with it the directional ambient, from
/// `WhiteRunIntLightingTemplate`; its own are a quarter as bright.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_bannered_mare_is_lit_by_its_lighting_template() {
    let dir = data_dir();
    let world = World::open(&dir, &MASTERS).expect("world");
    let l = world
        .interior("WhiterunBanneredMare")
        .expect("mare")
        .lighting
        .expect("XCLL");
    let rgb = |c: u32| {
        let [r, g, b, _] = c.to_le_bytes();
        (r, g, b)
    };
    assert_eq!(rgb(l.ambient), (57, 53, 49));
    assert_eq!(
        l.ambient_cube.expect("cube").map(rgb),
        [
            (62, 53, 51),
            (51, 53, 46),
            (57, 55, 49),
            (57, 50, 49),
            (27, 25, 22),
            (86, 80, 75),
        ]
    );
    assert_eq!((l.fog_near, l.fog_far), (128.0, 2000.0));
}

/// The interiors' `XCIM` and the weathers' `IMSP` reach the scene and the
/// weather.
#[test]
#[ignore = "needs the game data (SKYRIM_DATA)"]
fn cells_and_weathers_carry_their_image_spaces() {
    let w = World::open(data_dir(), &MASTERS).expect("world");
    // `WhiteRunIntIS`.
    let inn = w.interior("WhiterunBanneredMare").expect("cell");
    let g = inn.image_space.expect("an image space");
    assert_eq!((g.saturation, g.brightness, g.contrast), (0.95, 0.95, 1.22));
    // `ISSkyrimClear*`.
    let id = w.weather_id("SkyrimClear").expect("weather");
    let got = w.weather(id).expect("decodes").image_spaces;
    assert_eq!(got.map(|g| g.tint_amount), [0.42, 0.42, 0.45, 0.8]);
    assert_eq!(got[1].brightness, 1.135);
}

#[test]
#[ignore]
fn every_actor_with_an_activate_parent_is_its_child() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let world = World::open(&dir, &MASTERS).expect("world");
    let t = Instant::now();
    let _ = world.activate_children(sky_loadorder::GlobalFormId::NULL);
    eprintln!("activate parents indexed in {:?}", t.elapsed());
    let (mut actors, mut found) = (0, 0);
    for id in world.ids_with_signature(*b"ACHR") {
        let parents = world.with_record(id, |info, body| {
            let r = sky_records::Achr::decode(body, false).ok()?.0;
            Some(
                (r.activate_parents.iter())
                    .filter_map(|p| p.0.resolve(world.load_order(), info.plugin).ok())
                    .collect::<Vec<_>>(),
            )
        });
        let parents = parents.and_then(Result::ok).flatten().unwrap_or_default();
        if parents.is_empty() {
            continue;
        }
        actors += 1;
        let child = |p: &_| world.activate_children(*p).iter().any(|c| c.0 == id);
        found += u32::from(parents.iter().all(child));
    }
    assert_eq!((actors, found), (1372, 1372));
}

/// A placed Stormcloak of the forts, whose base takes its level and voice
/// from a leveled list: it answered level 1 and an even-toned voice.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_fort_soldier_has_the_level_and_the_voice_of_its_pick() {
    let world = World::open(data_dir(), &MASTERS).expect("world");
    world.leveling().set_player_level(10);
    // 0001B695, a `CWFortSoldierSons` (00037B67) at Fort Greymoor.
    let reference = GlobalFormId::new(0, 0x01_B695);
    let base = GlobalFormId::new(0, 0x03_7B67);
    let facts = base_facts(&world, base, reference.0).expect("facts");
    assert!(facts.level > 1, "level {}", facts.level);
    let voice = facts.voice.expect("a voice of its own");
    // 00013AE6 MaleNord, 00013AE7 FemaleNord.
    assert!(
        [0x01_3AE6, 0x01_3AE7].contains(&voice.local_id()),
        "{voice:?}"
    );
}

/// `MQ206Alduin` uses the base data of `AlduinBase`, which is not
/// invulnerable; its own record is.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn alduin_in_the_past_is_invulnerable_by_his_own_record() {
    let world = World::open(data_dir(), &MASTERS).expect("world");
    let base = GlobalFormId::new(0, 0x00_04424A);
    let facts = base_facts(&world, base, 1).expect("facts");
    assert!(facts.invulnerable);
    assert_ne!(facts.data_from, base);
}
