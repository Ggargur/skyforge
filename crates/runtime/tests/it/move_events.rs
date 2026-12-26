//! `OnAttachedToCell` and `OnDetachedFromCell` (#514): a reference moved
//! between a shown cell and one that is not, and no other change.

use sky_esp::testutil::{group, record, sub, zstr};
use sky_papyrus::testutil::Script;
use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::{Message, Runtime};

use crate::common::*;
use crate::whereabouts::{FARM, HOUSE, MAN, plugin};

const WATCH: u32 = 0xD40;
const PLAYER: u32 = 0x14;

fn booted() -> Runtime {
    let aliases = [(0, "Player"), (1, "Man")];
    let quest = [
        sub(b"EDID", &zstr("Moves")),
        sub(b"VMAD", &quest_vmad(&[], "QF_Moves", &[], WATCH, &aliases)),
        sub(b"DNAM", &dnam(sky_records::quest::QUEST_START_GAME_ENABLED)),
        alias(0, "Player", b"ALFR", PLAYER),
        alias(1, "Man", b"ALFR", MAN),
    ]
    .concat();
    let mut file = plugin();
    file.extend(group(*b"QUST", 0, &record(b"QUST", 0, WATCH, &quest)));
    let mut src = MemorySource::default();
    let mut scripts = library();
    for who in ["Player", "Man"] {
        let s = Script::new(who)
            .extends("ReferenceAlias")
            .func("", "OnAttachedToCell", event(&trace(&format!("{who} in"))))
            .func(
                "",
                "OnDetachedFromCell",
                event(&trace(&format!("{who} out"))),
            );
        scripts.push(s);
    }
    for s in &scripts {
        src.insert(s.name(), s.build());
    }
    let world = world_of(vec![("Test.esm", file)]);
    let mut rt = Runtime::new(world, src, MemoryLog::default());
    rt.start_new_game().expect("startup");
    heard(&mut rt);
    rt
}

fn heard(rt: &mut Runtime) -> Vec<String> {
    rt.run_ops(1_000_000);
    rt.take_messages()
        .into_iter()
        .filter_map(|m| match m {
            Message::Trace { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

fn go(rt: &mut Runtime, x: f32) {
    assert!(rt.set_reference_placement(gid(MAN), [x, 100.0, 0.0], [0.0; 3]));
}

#[test]
fn a_move_out_of_a_shown_cell_and_back_is_heard() {
    let mut rt = booted();
    rt.cell_shown(gid(FARM));
    go(&mut rt, 200.0);
    assert!(heard(&mut rt).is_empty(), "within the farm");
    go(&mut rt, 4200.0);
    assert_eq!(heard(&mut rt), ["Man out"]);
    go(&mut rt, 100.0);
    assert_eq!(heard(&mut rt), ["Man in"]);
    // The cell detaching with him in it is not a move.
    rt.cell_hidden(gid(FARM), &[gid(MAN)]);
    go(&mut rt, 120.0);
    assert!(heard(&mut rt).is_empty());
    // Into the player's cell, which the host has yet to show.
    let me = rt.player();
    assert!(rt.set_reference_location(me, [0.0; 3], [0.0; 3], gid(HOUSE)));
    assert!(rt.set_reference_location(gid(MAN), [0.0; 3], [0.0; 3], gid(HOUSE)));
    assert_eq!(heard(&mut rt), ["Man in"]);
}

#[test]
fn a_placing_is_no_move_and_the_player_hears_none() {
    let mut rt = booted();
    rt.cell_shown(gid(FARM));
    let me = rt.player();
    assert!(rt.place_reference(gid(MAN), [4200.0, 0.0, 0.0], [0.0; 3], Some(gid(FARM))));
    assert!(heard(&mut rt).is_empty());
    assert!(rt.set_reference_location(me, [0.0; 3], [0.0; 3], gid(FARM)));
    assert!(rt.set_reference_location(me, [0.0; 3], [0.0; 3], gid(HOUSE)));
    assert!(heard(&mut rt).is_empty());
}
