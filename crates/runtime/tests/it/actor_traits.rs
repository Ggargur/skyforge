//! Who a templated actor is: the race and sex of the NPC its template
//! chain gives for "Use Traits", not the base's placeholders (#305).

use crate::common::{placed, world_of};
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::Runtime;

const PLACEHOLDER: u32 = 0x0100_0001;
const REAL: u32 = 0x0100_0002;
const LIST: u32 = 0x0100_0003;
const TEMPLATE: u32 = 0x0100_0004;
const LEVELED: u32 = 0x0100_0005;
const PLAIN: u32 = 0x0100_0006;
const LEVELED_REF: u32 = 0x0100_0007;
const PLAIN_REF: u32 = 0x0100_0008;
const CELL: u32 = 0x0100_0009;
const MAN: u32 = 0x0100_000A;
const EITHER: u32 = 0x0100_000B;
const ANYONE: u32 = 0x0100_000C;
const MALE_VOICE: u32 = 0x0100_000D;
const FEMALE_VOICE: u32 = 0x0100_000E;
const RANKED: u32 = 0x0100_000F;
const RANKS: u32 = 0x0100_0010;
const PRIVATE: u32 = 0x0100_0011;
const SERGEANT: u32 = 0x0100_0012;
const RANKED_REF: u32 = 0x0100_0013;
const LOST_REF: u32 = 0x0100_0014;
const PRIVATE_VOICE: u32 = 0x0100_0015;
const SERGEANT_VOICE: u32 = 0x0100_0016;
/// The first of the references of `ANYONE`, and how many there are.
const CROWD: u32 = 0x0100_0100;
const PEOPLE: u32 = 16;

fn npc(id: u32, female: bool, template: Option<u32>) -> Vec<u8> {
    // `ACBS`: the flags, then at 18 the template flags ("Use Traits").
    let mut acbs = [0u8; 24];
    acbs[0] = u8::from(female);
    acbs[18] = u8::from(template.is_some());
    let mut body = sub(b"ACBS", &acbs);
    body.extend(sub(b"RNAM", &PLACEHOLDER.to_le_bytes()));
    if id == TEMPLATE || id == MAN {
        body = sub(b"ACBS", &acbs);
        body.extend(sub(b"RNAM", &REAL.to_le_bytes()));
    }
    if let Some(t) = template {
        body.extend(sub(b"TPLT", &t.to_le_bytes()));
    }
    record(b"NPC_", 0, id, &body)
}

/// A man of rank: a voice of his own, and a level one and a half times the
/// player's.
fn ranked(id: u32, voice: u32) -> Vec<u8> {
    // `ACBS`: "PC Level Mult" (0x80), then at 8 the multiplier in
    // thousandths.
    let mut acbs = [0u8; 24];
    acbs[0] = 0x80;
    acbs[8..10].copy_from_slice(&1500u16.to_le_bytes());
    let mut body = sub(b"ACBS", &acbs);
    body.extend(sub(b"RNAM", &REAL.to_le_bytes()));
    body.extend(sub(b"VTCK", &voice.to_le_bytes()));
    record(b"NPC_", 0, id, &body)
}

fn plugin() -> Vec<u8> {
    let mut f = tes4(0, 0, &["Test.esm"], None);
    let mut races = record(b"RACE", 0, PLACEHOLDER, &sub(b"EDID", &zstr("FoxRace")));
    let mut troll = sub(b"EDID", &zstr("TrollRace"));
    let voices = [MALE_VOICE.to_le_bytes(), FEMALE_VOICE.to_le_bytes()].concat();
    troll.extend(sub(b"VTCK", &voices));
    races.extend(record(b"RACE", 0, REAL, &troll));
    f.extend(group(*b"RACE", 0, &races));
    let mut entry = [0u8; 12];
    entry[0] = 1;
    entry[4..8].copy_from_slice(&TEMPLATE.to_le_bytes());
    entry[8] = 1;
    let mut list = sub(b"LVLD", &[0]);
    list.extend(sub(b"LVLF", &[0]));
    list.extend(sub(b"LVLO", &entry));
    let mut lists = record(b"LVLN", 0, LIST, &list);
    let mut either = sub(b"LVLD", &[0]);
    either.extend(sub(b"LVLF", &[0]));
    for member in [TEMPLATE, MAN] {
        entry[4..8].copy_from_slice(&member.to_le_bytes());
        either.extend(sub(b"LVLO", &entry));
    }
    lists.extend(record(b"LVLN", 0, EITHER, &either));
    let mut ranks = sub(b"LVLD", &[0]);
    ranks.extend(sub(b"LVLF", &[0]));
    for (level, member) in [(1, PRIVATE), (20, SERGEANT)] {
        entry[0] = level;
        entry[4..8].copy_from_slice(&member.to_le_bytes());
        ranks.extend(sub(b"LVLO", &entry));
    }
    lists.extend(record(b"LVLN", 0, RANKS, &ranks));
    f.extend(group(*b"LVLN", 0, &lists));
    let mut npcs = npc(TEMPLATE, true, None);
    npcs.extend(npc(LEVELED, false, Some(LIST)));
    npcs.extend(npc(PLAIN, false, None));
    npcs.extend(npc(MAN, false, None));
    npcs.extend(npc(ANYONE, false, Some(EITHER)));
    npcs.extend(ranked(PRIVATE, PRIVATE_VOICE));
    npcs.extend(ranked(SERGEANT, SERGEANT_VOICE));
    // Its own record: the placeholder's race, a fixed level of 1, and a
    // voice that only a broken chain would give. "Use Traits" and "Use
    // Stats".
    let mut acbs = [0u8; 24];
    acbs[8] = 1;
    acbs[18] = 3;
    let mut body = sub(b"ACBS", &acbs);
    body.extend(sub(b"RNAM", &PLACEHOLDER.to_le_bytes()));
    body.extend(sub(b"VTCK", &FEMALE_VOICE.to_le_bytes()));
    body.extend(sub(b"TPLT", &RANKS.to_le_bytes()));
    npcs.extend(record(b"NPC_", 0, RANKED, &body));
    f.extend(group(*b"NPC_", 0, &npcs));
    let refs = [
        placed(b"ACHR", LEVELED_REF, 0x400, LEVELED, [0.0; 3], None, None),
        placed(
            b"ACHR",
            PLAIN_REF,
            0x400,
            PLAIN,
            [50.0, 0.0, 0.0],
            None,
            None,
        ),
        placed(b"ACHR", RANKED_REF, 0x400, RANKED, [0.0; 3], None, None),
        placed(b"ACHR", LOST_REF, 0x400, 0x0100_0FFF, [0.0; 3], None, None),
    ]
    .into_iter()
    .chain((0..PEOPLE).map(|i| placed(b"ACHR", CROWD + i, 0x400, ANYONE, [0.0; 3], None, None)))
    .collect::<Vec<_>>()
    .concat();
    let label = CELL.to_le_bytes();
    let mut contents = record(b"CELL", 0, CELL, &sub(b"EDID", &zstr("Den")));
    contents.extend(group(label, 6, &group(label, 8, &refs)));
    let subblock = group(0i32.to_le_bytes(), 3, &contents);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    f
}

#[test]
fn a_leveled_actor_has_the_race_of_its_template() {
    let world = world_of(vec![
        ("Test.esm", tes4(1, 0, &[], None)),
        ("Traits.esp", plugin()),
    ]);
    let rt = Runtime::new(world, MemorySource::default(), MemoryLog::default());
    let id = |f: u32| GlobalFormId::new(1, f & 0x00FF_FFFF);
    // Asked twice: the second answer is the kept one.
    for _ in 0..2 {
        assert_eq!(rt.actor_race(id(LEVELED_REF)), Some(id(REAL)));
        assert_eq!(rt.actor_race(id(PLAIN_REF)), Some(id(PLACEHOLDER)));
        assert_eq!(rt.actor_is_female(id(LEVELED_REF)), Some(true));
        assert_eq!(rt.actor_is_female(id(PLAIN_REF)), Some(false));
    }
}

/// References of one leveled base that came out male and female speak each
/// with their own race's voice for their sex.
#[test]
fn a_leveled_actor_speaks_with_the_voice_of_its_own_sex() {
    let world = world_of(vec![
        ("Test.esm", tes4(1, 0, &[], None)),
        ("Traits.esp", plugin()),
    ]);
    let rt = Runtime::new(world, MemorySource::default(), MemoryLog::default());
    let id = |f: u32| GlobalFormId::new(1, f & 0x00FF_FFFF);
    let mut sexes = [false; 2];
    for i in 0..PEOPLE {
        let actor = id(CROWD + i);
        let female = rt.actor_is_female(actor).expect("traits");
        sexes[usize::from(female)] = true;
        let voice = if female { FEMALE_VOICE } else { MALE_VOICE };
        assert_eq!(rt.voice_type(actor), Some(id(voice)), "{i}");
    }
    assert_eq!(sexes, [true; 2], "both came out");
}

fn own(f: u32) -> GlobalFormId {
    GlobalFormId::new(1, f & 0x00FF_FFFF)
}

fn booted() -> Runtime {
    let world = world_of(vec![
        ("Test.esm", tes4(1, 0, &[], None)),
        ("Traits.esp", plugin()),
    ]);
    Runtime::new(world, MemorySource::default(), MemoryLog::default())
}

/// Level and voice come from the records the template flags name, at the
/// pick of the level the actor is at, not from the base's placeholders.
#[test]
fn a_leveled_actor_has_the_level_and_the_voice_of_its_pick() {
    let mut rt = booted();
    let actor = own(RANKED_REF);
    for (player, voice) in [(10, PRIVATE_VOICE), (30, SERGEANT_VOICE)] {
        rt.set_player_level(player);
        let level = i32::from(player) * 3 / 2;
        assert_eq!(rt.actor_level(actor), Some(level), "at {player}");
        assert_eq!(rt.voice_type(actor), Some(own(voice)), "at {player}");
    }
    // A pick without a voice speaks with its race's.
    assert_eq!(rt.voice_type(own(LEVELED_REF)), Some(own(FEMALE_VOICE)));
}

#[test]
fn an_actor_whose_base_is_missing_is_plain() {
    let rt = booted();
    for _ in 0..2 {
        let lost = own(LOST_REF);
        assert_eq!(rt.actor_level(lost), Some(1));
        assert_eq!(rt.actor_race(lost), None);
        assert_eq!(rt.actor_is_female(lost), Some(false));
        assert_eq!(rt.voice_type(lost), None);
        assert!(rt.combat_style(lost).is_none());
    }
}

/// What is read is kept by the level only, never saved: a save loaded over
/// the running game answers for the level it holds.
#[test]
fn a_load_over_a_running_game_gives_the_pick_of_its_level() {
    let mut rt = booted();
    let actor = own(RANKED_REF);
    let asked = |rt: &Runtime| (rt.actor_level(actor), rt.voice_type(actor));
    rt.set_player_level(10);
    let private = asked(&rt);
    let snap = rt.snapshot();
    rt.set_player_level(30);
    assert_eq!(asked(&rt), (Some(45), Some(own(SERGEANT_VOICE))));
    rt.restore(&snap);
    assert_eq!(asked(&rt), private);
    assert_eq!(private, (Some(15), Some(own(PRIVATE_VOICE))));
}
