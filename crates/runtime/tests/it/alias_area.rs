//! "Find matching reference in loaded area" (`ALFA`-less aliases with that
//! flag): the references the host has loaded are offered.

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_records::quest::*;
use sky_runtime::Runtime;

use crate::common::{ctda, dnam, gid, runtime_over, world_of};

const NPC: u32 = 0x801;
const FACT: u32 = 0x810;
const FIRE: u32 = 0x870;
const STONE: u32 = 0x871;
const LIST: u32 = 0x880;
const QUEST: u32 = 0xD00;
/// A closest alias the player would pass, and one that takes any fire.
const ANY: u32 = 0xD01;
/// Fires, 300, 100 and 200 units from the player.
const FAR: u32 = 0xA01;
const NEAR: u32 = 0xA02;
const MID: u32 = 0xA03;
const OFF: u32 = 0xA04;
const ROCK: u32 = 0xA05;
const GUARD: u32 = 0xA06;
const EQ: u8 = 0x00;
const DISABLED: u32 = 0x800;
const LOADED: u32 = ALIAS_MATCHING_IN_LOADED_AREA | ALIAS_OPTIONAL;

fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn edid(name: &str) -> Vec<u8> {
    sub(b"EDID", &zstr(name))
}

fn placed(sig: &[u8; 4], id: u32, flags: u32, base: u32, x: f32) -> Vec<u8> {
    let data: Vec<u8> = [x, 0.0, 0.0, 0.0, 0.0, 0.0]
        .iter()
        .flat_map(|v: &f32| v.to_le_bytes())
        .collect();
    let body = [sub(b"NAME", &base.to_le_bytes()), sub(b"DATA", &data)].concat();
    record(sig, flags, id, &body)
}

fn alias(id: u32, flags: u32, conditions: &[Vec<u8>]) -> Vec<u8> {
    [
        sub(b"ALST", &u32s(&[id])),
        sub(b"ALID", &zstr("A")),
        sub(b"FNAM", &u32s(&[flags])),
        conditions.concat(),
        sub(b"ALED", &[]),
    ]
    .concat()
}

fn plugin() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    f.extend(group(*b"FACT", 0, &record(b"FACT", 0, FACT, &edid("F"))));
    let mut snam = u32s(&[FACT]);
    snam.extend([0u8; 4]);
    f.extend(group(
        *b"NPC_",
        0,
        &record(b"NPC_", 0, NPC, &[edid("N"), sub(b"SNAM", &snam)].concat()),
    ));
    let bases = [
        record(b"STAT", 0, FIRE, &edid("Fire")),
        record(b"STAT", 0, STONE, &edid("Stone")),
    ];
    f.extend(group(*b"STAT", 0, &bases.concat()));
    let list = [edid("Fires"), sub(b"LNAM", &u32s(&[FIRE]))].concat();
    f.extend(group(*b"FLST", 0, &record(b"FLST", 0, LIST, &list)));
    let fire = [ctda(EQ, 1.0, 372, LIST, 0)];
    let closest = LOADED | ALIAS_MATCHING_CLOSEST;
    let quest = [
        edid("Area"),
        sub(b"DNAM", &dnam(0)),
        alias(0, closest, &fire),
        alias(1, closest, &fire),
        alias(2, closest, &fire),
        alias(3, closest, &fire),
        alias(4, closest, &[ctda(EQ, 1.0, 71, FACT, 0)]),
    ]
    .concat();
    // `GetDisabled == 0`: true of the player too.
    let any = [
        edid("Any"),
        sub(b"DNAM", &dnam(0)),
        alias(0, closest, &[ctda(EQ, 0.0, 35, 0, 0)]),
        alias(1, LOADED, &fire),
    ]
    .concat();
    let quests = [
        record(b"QUST", 0, QUEST, &quest),
        record(b"QUST", 0, ANY, &any),
    ];
    f.extend(group(*b"QUST", 0, &quests.concat()));
    let refs = [
        placed(b"REFR", FAR, 0, FIRE, 300.0),
        placed(b"REFR", NEAR, 0, FIRE, 100.0),
        placed(b"REFR", MID, 0, FIRE, 200.0),
        placed(b"REFR", OFF, DISABLED, FIRE, 50.0),
        placed(b"REFR", ROCK, 0, STONE, 10.0),
        placed(b"ACHR", GUARD, 0, NPC, 400.0),
    ]
    .concat();
    let label = 0x900u32.to_le_bytes();
    let mut cell = record(b"CELL", 0, 0x900, &edid("C"));
    cell.extend(group(label, 6, &group(label, 9, &refs)));
    let block = group(0i32.to_le_bytes(), 3, &cell);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &block)));
    f
}

fn run(loaded: &[u32]) -> (Runtime, [Option<u32>; 5]) {
    let (mut rt, _) = runtime_over(world_of(vec![("Area.esm", plugin())]));
    for &r in loaded {
        rt.reference_loaded(gid(r));
    }
    assert!(rt.start_quest(gid(QUEST)));
    let filled = std::array::from_fn(|i| {
        let r = rt.alias_ref(gid(QUEST), i as u32);
        r.map(|r| r.local_id())
    });
    (rt, filled)
}

const ALL: [u32; 6] = [FAR, NEAR, MID, OFF, ROCK, GUARD];

#[test]
fn a_loaded_area_alias_takes_the_loaded_references_nearest_first() {
    let (_, filled) = run(&ALL);
    // The disabled fire and the rock are passed over, and there is no
    // fourth fire.
    assert_eq!(
        filled,
        [Some(NEAR), Some(MID), Some(FAR), None, Some(GUARD)]
    );
}

#[test]
fn only_what_is_loaded_is_offered() {
    let (_, filled) = run(&[FAR]);
    assert_eq!(filled, [Some(FAR), None, None, None, None]);
    let (mut rt, _) = run(&ALL);
    rt.reference_unloaded(gid(NEAR));
    rt.stop_quest(gid(QUEST));
    assert!(rt.start_quest(gid(QUEST)));
    assert_eq!(rt.alias_ref(gid(QUEST), 0), Some(gid(MID)));
}

#[test]
fn a_reference_nowhere_is_not_the_nearest() {
    let (mut rt, _) = run(&ALL);
    for bad in [-f32::NAN, f32::INFINITY] {
        assert!(rt.set_reference_placement(gid(NEAR), [bad, 0.0, 0.0], [0.0; 3]));
        rt.stop_quest(gid(QUEST));
        assert!(rt.start_quest(gid(QUEST)));
        assert_eq!(rt.alias_ref(gid(QUEST), 0), Some(gid(MID)), "{bad}");
    }
}

/// The player is no bystander: he is not offered to the loaded area.
#[test]
fn the_player_does_not_fill_a_loaded_area_alias() {
    let (mut rt, _) = run(&ALL);
    assert!(rt.start_quest(gid(ANY)));
    assert_eq!(rt.alias_ref(gid(ANY), 0), Some(gid(ROCK)));
    let (mut rt, _) = run(&[]);
    assert!(rt.start_quest(gid(ANY)));
    assert_eq!(rt.alias_ref(gid(ANY), 0), None);
}

/// Without "Closest" it is any of the matches, not always the same one.
#[test]
fn without_closest_any_match_is_taken() {
    let (mut rt, _) = run(&ALL);
    let mut taken = std::collections::BTreeSet::new();
    for _ in 0..60 {
        assert!(rt.start_quest(gid(ANY)));
        taken.extend(rt.alias_ref(gid(ANY), 1).map(|r| r.local_id()));
        rt.stop_quest(gid(ANY));
    }
    assert_eq!(taken.into_iter().collect::<Vec<_>>(), [FAR, NEAR, MID]);
}
