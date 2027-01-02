//! What the player may do with a living actor (#374): talk, pick its
//! pocket, or neither, by its race's `DATA` flags and whether it fights.

use crate::common::{placed, world_of};
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::{Approach, Runtime};

const PERSON_RACE: u32 = 0x0100_0001;
const FOX_RACE: u32 = 0x0100_0002;
const BARE_RACE: u32 = 0x0100_0003;
const CELL: u32 = 0x0100_0009;
/// Bases, and their references right after them.
const PERSON: u32 = 0x0100_0010;
const FOX: u32 = 0x0100_0011;
const BARE: u32 = 0x0100_0012;
const REF: u32 = 0x10;

/// A race whose `DATA` has `flags` at its offset 32.
fn race(id: u32, edid: &str, flags: u32) -> Vec<u8> {
    let mut data = [0u8; 128];
    data[32..36].copy_from_slice(&flags.to_le_bytes());
    let mut body = sub(b"EDID", &zstr(edid));
    body.extend(sub(b"DATA", &data));
    record(b"RACE", 0, id, &body)
}

fn plugin() -> Vec<u8> {
    let mut f = tes4(0, 0, &["Test.esm"], None);
    // "Allow PC Dialogue" and "Allow Pickpocket" (xEdit).
    let mut races = race(PERSON_RACE, "Person", 0x00A0_0000);
    races.extend(race(FOX_RACE, "Fox", 0));
    races.extend(record(b"RACE", 0, BARE_RACE, &sub(b"EDID", &zstr("Bare"))));
    f.extend(group(*b"RACE", 0, &races));
    let mut npcs = Vec::new();
    let mut refs = Vec::new();
    for (base, race) in [(PERSON, PERSON_RACE), (FOX, FOX_RACE), (BARE, BARE_RACE)] {
        let mut body = sub(b"ACBS", &[0u8; 24]);
        body.extend(sub(b"RNAM", &race.to_le_bytes()));
        npcs.extend(record(b"NPC_", 0, base, &body));
        refs.extend(placed(
            b"ACHR",
            base + REF,
            0x400,
            base,
            [0.0; 3],
            None,
            None,
        ));
    }
    f.extend(group(*b"NPC_", 0, &npcs));
    let label = CELL.to_le_bytes();
    let mut contents = record(b"CELL", 0, CELL, &sub(b"EDID", &zstr("Den")));
    contents.extend(group(label, 6, &group(label, 8, &refs)));
    let subblock = group(0i32.to_le_bytes(), 3, &contents);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    f
}

#[test]
fn people_are_talked_to_or_pickpocketed_and_fighters_and_beasts_are_not() {
    let world = world_of(vec![
        ("Test.esm", tes4(1, 0, &[], None)),
        ("Approach.esp", plugin()),
    ]);
    let mut rt = Runtime::new(world, MemorySource::default(), MemoryLog::default());
    let id = |base: u32| GlobalFormId::new(1, (base + REF) & 0x00FF_FFFF);
    let (person, fox, bare) = (id(PERSON), id(FOX), id(BARE));
    let me = rt.player();
    assert_eq!(rt.approach(person), Some(Approach::Talk));
    assert_eq!(rt.approach(fox), None, "no talking to it");
    assert_eq!(rt.approach(bare), Some(Approach::Talk), "nothing to go by");
    rt.set_sneaking(me, true);
    assert_eq!(rt.approach(person), Some(Approach::Pickpocket));
    assert_eq!(rt.approach(fox), None, "no pockets");
    // Fighting the player: neither.
    rt.set_combat_target(person, Some(me));
    assert_eq!(rt.approach(person), None);
    // Fighting another: still picked, not talked to.
    rt.set_combat_target(person, Some(fox));
    assert_eq!(rt.approach(person), Some(Approach::Pickpocket));
    rt.set_sneaking(me, false);
    assert_eq!(rt.approach(person), None);
    rt.set_combat_target(person, None);
    assert_eq!(rt.approach(person), Some(Approach::Talk));
}

/// `AllowPCDialogue` overrides the race, both ways, and is saved.
#[test]
fn a_script_switches_dialogue_off_and_on_and_it_is_saved() {
    let files = || {
        vec![
            ("Test.esm", tes4(1, 0, &[], None)),
            ("Approach.esp", plugin()),
        ]
    };
    let boot = || {
        let src = MemorySource::default();
        Runtime::new(world_of(files()), src, MemoryLog::default())
    };
    let mut rt = boot();
    let id = |base: u32| GlobalFormId::new(1, (base + REF) & 0x00FF_FFFF);
    let (person, fox) = (id(PERSON), id(FOX));
    rt.allow_pc_dialogue(person, false);
    rt.allow_pc_dialogue(fox, true);
    let mut copy = boot();
    copy.restore(&rt.snapshot());
    assert_eq!(copy.approach(person), None);
    assert_eq!(copy.approach(fox), Some(Approach::Talk));
    // Sneaking still picks the pocket.
    let me = copy.player();
    copy.set_sneaking(me, true);
    assert_eq!(copy.approach(person), Some(Approach::Pickpocket));
}
