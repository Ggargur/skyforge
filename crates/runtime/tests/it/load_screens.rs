//! Which loading screen a wait shows: one whose conditions hold, else one
//! without conditions, by the game's generator.
use crate::common;

use std::collections::BTreeSet;
use std::sync::Arc;

use common::*;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::Runtime;
use sky_runtime::load_screens::{LoadScreen, load_screens};

/// `GetGlobalValue`.
const GET_GLOBAL_VALUE: u16 = 74;
const GLOBAL: u32 = 0x800;

fn screen(id: u32, needs: Option<f32>) -> Vec<u8> {
    let mut body = [sub(b"EDID", &zstr("S")), sub(b"DESC", &zstr("A tip."))].concat();
    if let Some(value) = needs {
        body.extend(ctda(0, value, GET_GLOBAL_VALUE, GLOBAL, 0));
    }
    record(b"LSCR", 0, id, &body)
}

fn plugin() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    let global = [
        sub(b"EDID", &zstr("G")),
        sub(b"FLTV", &2.0f32.to_le_bytes()),
    ]
    .concat();
    f.extend(group(*b"GLOB", 0, &record(b"GLOB", 0, GLOBAL, &global)));
    let screens = [
        screen(0x901, Some(1.0)),
        screen(0x902, Some(2.0)),
        screen(0x903, None),
        screen(0x905, Some(2.0)),
        screen(0x906, None),
        record(b"LSCR", 0, 0x904, &sub(b"EDID", &zstr("NoText"))),
    ];
    f.extend(group(*b"LSCR", 0, &screens.concat()));
    f
}

#[test]
fn a_screen_whose_conditions_hold_comes_before_those_without_any() {
    let world = world_of(vec![("Test.esm", plugin())]);
    let screens = load_screens(&world);
    let ids: Vec<_> = screens.iter().map(|s| s.id).collect();
    assert_eq!(
        ids,
        [0x901, 0x902, 0x903, 0x905, 0x906].map(gid),
        "texts only"
    );

    let rt = Runtime::new(
        Arc::clone(&world),
        MemorySource::default(),
        MemoryLog::default(),
    );
    let picked = |of: &[LoadScreen]| {
        let all: Vec<_> = (0..64).map(|_| rt.pick_load_screen(of)).collect();
        all.into_iter().collect::<BTreeSet<_>>()
    };
    let some = |ids: [u32; 2]| BTreeSet::from(ids.map(|i| Some(gid(i))));
    assert_eq!(picked(&screens), some([0x902, 0x905]));
    let mut others = screens.clone();
    others.retain(|s| s.id != gid(0x902) && s.id != gid(0x905));
    assert_eq!(picked(&others), some([0x903, 0x906]), "none holds");
    assert_eq!(rt.pick_load_screen(&screens[..1]), None);
}
