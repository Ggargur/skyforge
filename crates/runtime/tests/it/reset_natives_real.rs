//! `ObjectReference.Reset` as a shipped trap calls it: a swinging wall of
//! Alftand resets itself in `OnReset`. `Cell.Reset` as "Missing in Action"
//! calls it on Northwatch Keep. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it reset_natives_real:: -- --ignored --nocapture`.
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, ObjRef, Value};
use sky_runtime::{Runtime, form_handle};
use sky_world::World;

use crate::natives_census::{ARCHIVES, Archives, MASTERS};

/// `Alftand02`, and a `TrapSwingingWall` placed in it.
const CELL: GlobalFormId = GlobalFormId(0x0005_6C1B);
const WALL: GlobalFormId = GlobalFormId(0x0006_73C1);

fn frames(rt: &mut Runtime, hours: f64) {
    rt.advance_time(Duration::from_millis(16), false, hours);
    for _ in 0..30 {
        rt.advance_time(Duration::from_millis(16), false, 0.0);
        rt.run_ops(200_000);
    }
}

#[test]
#[ignore]
fn a_swinging_wall_puts_itself_back_when_its_cell_resets() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    let vfs = sky_vfs::Vfs::builder()
        .archives(ARCHIVES.iter().map(|n| dir.join(n)).filter(|p| p.exists()))
        .build()
        .expect("vfs");
    let log = MemoryLog::default();
    let mut rt = Runtime::new(world.clone(), Archives(vfs), log.clone());
    rt.start_new_game().expect("startup");
    frames(&mut rt, 0.0);

    rt.cell_shown(CELL);
    rt.reference_loaded(WALL);
    frames(&mut rt, 0.0);
    let home = rt.placement(WALL).expect("placed").position;
    let pushed = [home[0] + 300.0, home[1], home[2]];
    assert!(rt.set_reference_placement(WALL, pushed, [0.0; 3]));
    rt.reference_unloaded(WALL);
    rt.cell_hidden(CELL, &[WALL]);
    frames(&mut rt, 1000.0);

    world.cell_assembled(CELL);
    rt.cell_shown(CELL);
    let away = rt.placement(WALL).expect("placed").position;
    assert_eq!(away, pushed, "a cell's reset alone moves nothing");
    rt.reference_loaded(WALL);
    frames(&mut rt, 0.0);
    assert_eq!(rt.placement(WALL).expect("placed").position, home);
    let text = log.text();
    assert!(
        !text.contains("Unbound native function \"Reset\""),
        "{text}"
    );
}

/// `QF_MS09_0001CF26`'s second fragment flags the keep, so that its dead
/// are alive when the player gets there.
#[test]
#[ignore]
fn missing_in_action_resets_northwatch_keep_before_the_player_gets_there() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    let vfs = sky_vfs::Vfs::builder()
        .archives(ARCHIVES.iter().map(|n| dir.join(n)).filter(|p| p.exists()))
        .build()
        .expect("vfs");
    let log = MemoryLog::default();
    let mut rt = Runtime::new(world.clone(), Archives(vfs), log.clone());
    rt.start_new_game().expect("startup");
    frames(&mut rt, 0.0);

    // "Missing in Action", and the cell its property names.
    let quest_id = GlobalFormId(0x0001_CF26);
    let script = "QF_MS09_0001CF26";
    let property = "::NorthwatchKeepInterior_var";
    let cell = match rt
        .vm()
        .get_variable(form_handle(quest_id), script, property)
    {
        Some(Value::Object(o)) => GlobalFormId(o.handle.0),
        other => panic!("{other:?}"),
    };
    // Outdoors nothing is flagged: a cell of Tamriel.
    let outdoors = world.exterior_id(GlobalFormId(0x3C), 4, -3);
    let outdoors = outdoors.expect("a cell of Tamriel");
    world.flag_cell_reset(outdoors);
    assert!(world.leveling().flagged_cells().is_empty());
    let residents = world.cell_residents(cell);

    rt.cell_shown(cell);
    for &r in &residents {
        rt.reference_loaded(r);
    }
    frames(&mut rt, 0.0);
    let dead: Vec<GlobalFormId> = residents
        .iter()
        .copied()
        .filter(|&r| !rt.is_dead(r) && rt.kill(r, None))
        .collect();
    assert!(!dead.is_empty());
    for &r in &residents {
        rt.reference_unloaded(r);
    }
    rt.cell_hidden(cell, &residents);
    frames(&mut rt, 1.0);
    // Far from the respawn time.
    world.cell_assembled(cell);
    frames(&mut rt, 0.0);
    assert!(dead.iter().all(|&r| rt.is_dead(r)));

    let quest = ObjRef::new(form_handle(quest_id), script);
    rt.vm_mut().call_method(quest, "Fragment_2", Vec::new());
    frames(&mut rt, 0.0);
    world.cell_assembled(cell);
    rt.cell_shown(cell);
    frames(&mut rt, 0.0);
    let alive = dead.iter().filter(|&&r| !rt.is_dead(r)).count();
    println!("{alive} of {} are back", dead.len());
    assert!(alive > 0);
    assert!(!log.text().contains("Unbound native function \"Reset\""));
}
