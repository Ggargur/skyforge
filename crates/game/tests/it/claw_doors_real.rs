//! Every claw door of the masters (`HallofStoriesKeyholeScript`) on the
//! game data: with the claw, its rings turned as often as their scripts
//! ask and then the keyhole, all by call, its base goes down. The one with
//! no claw is opened by its back activator. No cell reset shuts one again.
//! Never runs in CI:
//!
//! ```text
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it claw_doors_real:: -- --ignored --nocapture
//! ```

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glam::Vec3;
use sky_game::boot::{GameLog, VfsScripts};
use sky_game::scripts::{CellKey, FrameInput, HostConfig, ScriptHost};
use sky_game::setup::load_cell;
use sky_game::sink::RecordingScene;
use sky_game::sky::SkyClock;
use sky_loadorder::GlobalFormId;
use sky_papyrus::Value;
use sky_records::vmad::{PropertyValue, vmad_of};
use sky_runtime::{Runtime, form_handle};
use sky_world::World;

/// What the door's scripts were given.
struct Door {
    keyhole: GlobalFormId,
    base: GlobalFormId,
    /// `None` for a door with no claw: its back activator opens it.
    claw: Option<GlobalFormId>,
    back: Option<GlobalFormId>,
    /// Each ring and how many turns it is from its solved state.
    rings: Vec<(GlobalFormId, i32)>,
}

/// The properties of the script `name` on `id`'s record.
fn properties(world: &World<'_>, id: GlobalFormId, name: &str) -> Option<Vec<(String, i64)>> {
    let plugin = world.winner(id)?;
    world
        .with_record(id, |_, body| {
            let vmad = vmad_of(body).ok()??;
            let script = vmad
                .scripts
                .iter()
                .find(|s| s.name.0.eq_ignore_ascii_case(name.as_bytes()))?;
            let value = |v: &PropertyValue<'_>| match v {
                PropertyValue::Int(n) => Some(i64::from(*n)),
                PropertyValue::Object(o) => world
                    .load_order()
                    .resolve(plugin, o.form.0)
                    .ok()
                    .and_then(|g| i64::try_from(g.0).ok()),
                _ => None,
            };
            Some(
                script
                    .properties
                    .iter()
                    .filter_map(|p| {
                        let key = String::from_utf8_lossy(p.name.0).to_ascii_lowercase();
                        Some((key, value(&p.value)?))
                    })
                    .collect(),
            )
        })?
        .ok()?
}

fn doors(world: &World<'_>) -> Vec<Door> {
    let mut out = Vec::new();
    for keyhole in world.ids_with_signature(*b"REFR") {
        let Some(props) = properties(world, keyhole, "HallofStoriesKeyholeScript") else {
            continue;
        };
        let id = |n: i64| GlobalFormId(n.unsigned_abs());
        let of = |key: &str| props.iter().find(|p| p.0 == key).map(|p| p.1);
        let rings = ["largering", "mediumring", "smallring"]
            .iter()
            .filter_map(|k| of(k))
            .map(|n| {
                let ring = properties(world, id(n), "HallofStoriesDiskScript").expect("a ring");
                let state = |key: &str| ring.iter().find(|p| p.0 == key).map_or(0, |p| p.1);
                let turns = (state("solvestate") - state("initialstate")).rem_euclid(3);
                (id(n), turns as i32)
            })
            .collect();
        let Some(base) = of("doorbase") else {
            println!("{keyhole:?}: no door");
            continue;
        };
        out.push(Door {
            keyhole,
            base: id(base),
            claw: of("mymiscobject").map(id),
            back: of("backdooractivator").map(id),
            rings,
        });
    }
    out
}

fn run(host: &mut ScriptHost, scene: &mut RecordingScene, seconds: f32) {
    let dt = 1.0 / 30.0;
    for i in 0..(seconds / dt) as u32 {
        host.frame(
            scene,
            &FrameInput {
                dt: Duration::from_secs_f32(dt),
                clock: SkyClock::new(12.0, i as f32 * dt),
                player: Vec3::ZERO,
                yaw: 0.0,
            },
        );
    }
}

/// Plays `door` in its cell; what did not happen.
fn play(host: &mut ScriptHost, door: &Door) -> Vec<String> {
    let mut scene = RecordingScene::default();
    let mut wrong = Vec::new();
    let activate = |host: &mut ScriptHost, scene: &mut RecordingScene, id| {
        let rt = host.runtime_mut().expect("runtime");
        let player = rt.player();
        rt.activate(id, Some(player));
        run(host, scene, 7.0);
    };
    run(host, &mut scene, 2.0);
    let rt = host.runtime_mut().expect("runtime");
    let player = rt.player();
    if let Some(claw) = door.claw {
        rt.add_item(player, claw, 1);
        for &(ring, turns) in &door.rings {
            for _ in 0..turns {
                let before = host.object_pose(ring);
                activate(host, &mut scene, ring);
                if host.object_pose(ring) == before {
                    wrong.push(format!("ring {ring:?} did not turn"));
                }
            }
        }
    }
    let shut = host.object_pose(door.base);
    let used = door.claw.map_or(door.back, |_| Some(door.keyhole));
    activate(host, &mut scene, used.expect("a claw or a back activator"));
    run(host, &mut scene, 20.0);
    if door.claw.is_some() {
        let vm = host.runtime().expect("runtime").vm();
        let solved = vm.get_variable_on(form_handle(door.keyhole), "::puzzleSolved_var");
        if !matches!(solved, Some(Value::Bool(true))) {
            wrong.push("not solved".into());
        }
    }
    if host.object_pose(door.base) == shut {
        wrong.push("the door did not move".into());
    }
    wrong
}

/// The player leaves `cell` for 40 days and it is assembled again; which
/// parts of the opened `door` lost the state they were left in. Its script
/// is not reset (issue #478) and would not open it a second time.
fn lost_to_a_reset(host: &mut ScriptHost, cell: GlobalFormId, door: &Door) -> Vec<String> {
    let rt = host.runtime_mut().expect("runtime");
    let parts = || [door.base, door.keyhole].into_iter();
    let parts = || parts().chain(door.rings.iter().map(|r| r.0));
    let left: Vec<_> = parts().map(|p| rt.object_state(p)).collect();
    rt.cell_hidden(cell, &[]);
    rt.advance_time(Duration::from_millis(16), false, 40.0 * 24.0);
    rt.world().cell_assembled(cell);
    parts()
        .zip(left)
        .filter(|(p, left)| left.is_none() || rt.object_state(*p) != *left)
        .map(|(p, left)| format!("{p:?} was left in {left:?}, not kept"))
        .collect()
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_claw_door_opens_to_its_combination() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let first = load_cell(&data, None, None, "BleakFallsBarrow02").expect("the barrow");
    let world = Arc::clone(&first.world);
    let mut cells: BTreeMap<String, Vec<Door>> = BTreeMap::new();
    for door in doors(&world) {
        let cell = world.reference_cell(door.keyhole);
        let name = cell.and_then(|c| {
            world
                .interior_edids()
                .find(|e| world.interior_id(e) == Some(c))
                .map(str::to_string)
        });
        match name {
            Some(name) => cells.entry(name).or_default().push(door),
            None => println!("{:?}: in no interior", door.keyhole),
        }
    }
    let mut failed = Vec::new();
    let mut played = 0;
    for (cell, doors) in &cells {
        let setup = load_cell(&data, None, None, cell).expect("a cell");
        let id = setup.world.interior_id(cell).expect("its id");
        // Each door in a new game: one opens others of its cell.
        for door in doors {
            let mut rt = Runtime::new(
                Arc::clone(&setup.world),
                VfsScripts(Arc::clone(&setup.vfs)),
                GameLog::new(None).expect("log"),
            );
            rt.start_new_game().expect("startup");
            rt.cell_shown(id);
            let mut host = ScriptHost::new(HostConfig::default());
            host.set_runtime(rt);
            host.cell_loaded(CellKey::Interior, setup.refs.clone());
            let mut wrong = play(&mut host, door);
            wrong.extend(lost_to_a_reset(&mut host, id, door));
            println!("{cell} {:?}: {wrong:?}", door.keyhole);
            played += 1;
            if !wrong.is_empty() {
                failed.push((cell.clone(), door.keyhole, wrong));
            }
        }
    }
    println!("{played} claw doors played");
    assert!(played >= 17, "{played}");
    assert!(failed.is_empty(), "{failed:#?}");
}

/// Bleak Falls Barrow's door, saved and loaded while a ring turns and again
/// after the claw is used: the ring ends its turn and the door goes down.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_save_amid_the_claw_doors_animations_loses_nothing() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let setup = load_cell(&data, None, None, "BleakFallsBarrow02").expect("the barrow");
    let door = doors(&setup.world)
        .into_iter()
        .find(|d| d.keyhole.local_id() == 0x4_e2b9)
        .expect("its door");
    let runtime = || {
        Runtime::new(
            Arc::clone(&setup.world),
            VfsScripts(Arc::clone(&setup.vfs)),
            GameLog::new(None).expect("log"),
        )
    };
    let host_of = |rt: Runtime| {
        let mut host = ScriptHost::new(HostConfig::default());
        host.set_runtime(rt);
        host.cell_loaded(CellKey::Interior, setup.refs.clone());
        host
    };
    let reload = |host: &mut ScriptHost| {
        let save = host.runtime_mut().expect("runtime").snapshot();
        let mut rt = runtime();
        rt.restore(&save);
        *host = host_of(rt);
    };
    let activate = |host: &mut ScriptHost, scene: &mut RecordingScene, id, seconds| {
        let rt = host.runtime_mut().expect("runtime");
        let player = rt.player();
        rt.activate(id, Some(player));
        run(host, scene, seconds);
    };
    let mut rt = runtime();
    rt.start_new_game().expect("startup");
    let mut host = host_of(rt);
    let mut scene = RecordingScene::default();
    run(&mut host, &mut scene, 2.0);
    let rt = host.runtime_mut().expect("runtime");
    let player = rt.player();
    rt.add_item(player, door.claw.expect("a claw"), 1);

    let shut = host.object_pose(door.base);
    let (first, _) = door.rings[0];
    activate(&mut host, &mut scene, first, 0.5);
    reload(&mut host);
    run(&mut host, &mut scene, 8.0);
    // Its first turn: from its third position to its first.
    let vm = host.runtime().expect("runtime").vm();
    let state = vm.state_of(form_handle(first), "HallofStoriesDiskScript");
    assert_eq!(state.as_deref(), Some("position01"));
    for (i, &(ring, turns)) in door.rings.iter().enumerate() {
        for _ in i32::from(i == 0)..turns {
            activate(&mut host, &mut scene, ring, 7.0);
        }
    }
    // Saved while the claw turns, before the script asks the rings.
    activate(&mut host, &mut scene, door.keyhole, 1.5);
    reload(&mut host);
    run(&mut host, &mut scene, 30.0);
    let vm = host.runtime().expect("runtime").vm();
    let state = vm.state_of(form_handle(door.keyhole), "HallofStoriesKeyholeScript");
    assert_eq!(state.as_deref(), Some("done"));
    assert!(host.object_pose(door.base) != shut, "the door stayed");
}
