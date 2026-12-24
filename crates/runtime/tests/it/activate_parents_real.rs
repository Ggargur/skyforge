//! Activate parents on the game data. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it activate_parents_real:: -- --ignored --nocapture`.

use std::path::PathBuf;
use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_papyrus::MemoryLog;
use sky_runtime::{AnimationGraph, AnimationRequest, DefaultAction, Runtime};
use sky_vfs::Vfs;
use sky_world::World;

use crate::natives_census::{ARCHIVES, Archives, MASTERS};

/// `DLC2Book07Dungeon`: a slot that blocks its activation when it loads
/// (`DLC2defaultSlottedItemActivatorScript`, asking for no item here), and
/// its activate child, a gate (`default2StateActivator`).
const SLOT: u32 = 0x02_9C15;
const CHILD: u32 = 0x03_373D;

fn run(rt: &mut Runtime) -> Vec<(GlobalFormId, String)> {
    let mut sent = Vec::new();
    for _ in 0..90 {
        rt.advance_time(std::time::Duration::from_millis(33), false, 0.0);
        rt.run_ops(100_000);
        for AnimationRequest::Event { reference, event } in rt.take_animation_requests() {
            sent.push((reference, event));
        }
    }
    sent
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_blocked_slot_moves_its_child_only_when_its_script_does() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let world = Arc::new(World::open(&data, &MASTERS).expect("world"));
    let vfs = Vfs::builder()
        .archives(
            ARCHIVES
                .map(|n| data.join(n))
                .into_iter()
                .filter(|p| p.exists()),
        )
        .build()
        .expect("vfs");
    let dlc = world.load_order().index_of("Dragonborn.esm").expect("esm");
    let id = |local| GlobalFormId::new(u32::try_from(dlc).expect("index"), local);
    let (slot, child) = (id(SLOT), id(CHILD));
    let mut rt = Runtime::new(Arc::clone(&world), Archives(vfs), MemoryLog::default());
    rt.start_new_game().expect("startup");
    let cell = world.reference_cell(slot).expect("placed");
    assert_eq!(world.reference_cell(child), Some(cell));
    let events = ["on", "off", "done", "startOn", "Trigger01", "Trigger02"];
    for r in [slot, child] {
        rt.set_animation_graph(r, Some(AnimationGraph::new(events).into()));
        rt.reference_loaded(r);
        rt.reference_cell_loaded(r);
    }
    run(&mut rt);
    assert!(rt.reference_info(slot).expect("slot").activation_blocked);

    let player = rt.player();
    let action = rt.activate(slot, Some(player)).action;
    assert_eq!(action, DefaultAction::Blocked);
    let sent = run(&mut rt);
    println!("activated: {sent:?}");
    // The slot's own animation is on its way; the gate waits for it.
    assert!(sent.iter().any(|(r, _)| *r == slot), "{sent:?}");
    assert!(sent.iter().all(|(r, _)| *r != child), "{sent:?}");
    rt.animation_events(slot, ["done"]);
    let sent = run(&mut rt);
    println!("its animation done: {sent:?}");
    assert!(sent.iter().any(|(r, _)| *r == child), "{sent:?}");
}
