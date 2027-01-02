//! `OnLocationChange` in the vanilla game (#514): MQ102's player alias
//! (`MQ102PlayerScript`) hangs stages 30 and 35 on it. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it location_events_real:: -- --ignored --nocapture`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, ObjRef, Value};
use sky_runtime::{Runtime, form_handle};
use sky_world::World;

use crate::common::call;
use crate::natives_census::{ARCHIVES, Archives, MASTERS};

/// Hadvar's side of MQ102: its player alias carries the script.
const MQ102A: GlobalFormId = GlobalFormId(0x0002_BF9C);
/// Tamriel, the village's middle.
const RIVERWOOD: GlobalFormId = GlobalFormId(0x0000_9732);
/// An interior of no part in it.
const HELGEN_KEEP: GlobalFormId = GlobalFormId(0x0005_DE24);

fn frames(rt: &mut Runtime, n: usize) {
    for _ in 0..n {
        rt.advance_time(Duration::from_millis(100), false, 0.0);
        rt.run_ops(200_000);
    }
}

#[test]
#[ignore]
fn arriving_in_riverwood_tells_mq102() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    let vfs = sky_vfs::Vfs::builder()
        .archives(ARCHIVES.iter().map(|n| dir.join(n)).filter(|p| p.exists()))
        .build()
        .expect("vfs");
    let mut rt = Runtime::new(world, Archives(vfs), MemoryLog::default());
    rt.start_new_game().expect("startup");
    frames(&mut rt, 10);
    assert!(rt.start_quest(MQ102A));
    frames(&mut rt, 10);
    rt.set_player_cell(Some(HELGEN_KEEP));
    frames(&mut rt, 10);
    let done = |rt: &mut Runtime| {
        [30, 35].map(|s| {
            let quest = ObjRef::new(form_handle(MQ102A), "Quest");
            matches!(
                call(rt, quest, "GetStageDone", vec![Value::Int(s)]),
                Value::Bool(true)
            )
        })
    };
    assert_eq!(done(&mut rt), [false, false], "nothing before he moves");
    rt.set_player_cell(Some(RIVERWOOD));
    frames(&mut rt, 20);
    assert_eq!(done(&mut rt), [true, true]);
}
