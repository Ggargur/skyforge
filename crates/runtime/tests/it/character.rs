//! Character creation's race and sex: the race's gifts move to the player
//! and back ([`sky_runtime::character`]).

use crate::common::{alias, call, call_static, dnam, world_of};
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::testutil::{Func, Script};
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_runtime::character::{Look, MAX_NAME};
use sky_runtime::{Runtime, form_handle};

const PLAYER: u32 = 0x7;
const NORD: u32 = 0x100;
const ELF: u32 = 0x101;
const BEAST: u32 = 0x102;
const FROST: u32 = 0x200;
const FURY: u32 = 0x201;
const QUEST: u32 = 0x300;
const PLAYER_REF: u32 = 0x14;
/// Actor value index 6: one-handed; 9: block.
const ONE_HANDED: u8 = 6;
const BLOCK: u8 = 9;

fn race(id: u32, flags: u32, boost: u8, health: f32, spell: u32) -> Vec<u8> {
    let mut data = [0u8; 128];
    data[0] = boost;
    data[1] = 10;
    data[32..36].copy_from_slice(&flags.to_le_bytes());
    for at in [36, 40, 44] {
        data[at..at + 4].copy_from_slice(&health.to_le_bytes());
    }
    let mut body = sub(b"EDID", &zstr(&format!("Race{id}")));
    body.extend(sub(b"SPLO", &spell.to_le_bytes()));
    body.extend(sub(b"DATA", &data));
    record(b"RACE", 0, id, &body)
}

fn plugin() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    let mut spells = record(b"SPEL", 0, FROST, &sub(b"EDID", &zstr("Frost")));
    spells.extend(record(b"SPEL", 0, FURY, &sub(b"EDID", &zstr("Fury"))));
    f.extend(group(*b"SPEL", 0, &spells));
    let mut races = race(NORD, 1, ONE_HANDED, 50.0, FROST);
    races.extend(race(ELF, 1, BLOCK, 70.0, FURY));
    races.extend(race(BEAST, 0, BLOCK, 90.0, FURY));
    f.extend(group(*b"RACE", 0, &races));
    let mut npc = sub(b"ACBS", &[0u8; 24]);
    npc.extend(sub(b"RNAM", &NORD.to_le_bytes()));
    f.extend(group(*b"NPC_", 0, &record(b"NPC_", 0, PLAYER, &npc)));
    let mut quest = sub(b"EDID", &zstr("Q"));
    quest.extend(sub(
        b"DNAM",
        &dnam(sky_records::quest::QUEST_START_GAME_ENABLED),
    ));
    quest.extend(alias(0, "Player", b"ALFR", PLAYER_REF));
    f.extend(group(*b"QUST", 0, &record(b"QUST", 0, QUEST, &quest)));
    f
}

fn runtime() -> Runtime {
    let world = world_of(vec![("Test.esm", plugin())]);
    Runtime::new(world, MemorySource::default(), MemoryLog::default())
}

fn g(id: u32) -> GlobalFormId {
    GlobalFormId::new(0, id)
}

/// Health, one-handed, block, and the spells.
fn gifts(rt: &mut Runtime) -> (f32, f32, f32, Vec<GlobalFormId>) {
    let me = rt.player();
    let v = rt.actor_values(me).expect("values");
    let base = |n: &str| v.state(n).base;
    (
        base("health"),
        base("onehanded"),
        base("block"),
        rt.actor_spells(me),
    )
}

#[test]
fn choosing_a_race_gives_its_gifts_and_takes_the_old_ones_back() {
    let mut rt = runtime();
    let before = gifts(&mut rt);
    assert_eq!(rt.playable_races(), [g(NORD), g(ELF)]);
    let elf = Look {
        race: g(ELF),
        female: true,
    };
    assert!(rt.set_player_look(elf));
    assert!(!rt.set_player_look(elf), "nothing changed");
    assert_eq!(rt.player_look(), Some(elf));
    let me = rt.player();
    assert_eq!(rt.actor_race(me), Some(g(ELF)));
    assert_eq!(rt.actor_is_female(me), Some(true));
    let after = gifts(&mut rt);
    assert_eq!(after.0, before.0 + 20.0);
    assert_eq!(after.1, before.1 - 10.0);
    assert_eq!(after.2, before.2 + 10.0);
    assert_eq!(after.3, [g(FURY)]);
    assert!(rt.set_player_look(Look {
        race: g(NORD),
        female: false,
    }));
    assert_eq!(gifts(&mut rt), before);
    assert!(!rt.set_player_look(Look {
        race: g(FROST),
        female: false,
    }));
}

#[test]
fn the_character_is_saved_and_an_older_save_has_the_records_player() {
    let mut rt = runtime();
    let older = rt.snapshot();
    rt.set_player_look(Look {
        race: g(ELF),
        female: true,
    });
    rt.set_player_name(&"a\n".repeat(40));
    assert_eq!(rt.character().name, "a".repeat(MAX_NAME));
    let chosen = gifts(&mut rt);
    let snap = rt.snapshot();

    let mut loaded = runtime();
    loaded.restore(&snap);
    assert_eq!(loaded.character(), rt.character());
    assert_eq!(gifts(&mut loaded), chosen);
    let me = loaded.player();
    assert_eq!(loaded.actor_race(me), Some(g(ELF)));

    let mut hostile = snap.clone();
    hostile.character.look = Some(Look {
        race: g(FROST),
        female: true,
    });
    loaded.restore(&hostile);
    assert_eq!(loaded.actor_race(me), Some(g(NORD)));
    loaded.restore(&older);
    assert_eq!(loaded.character(), Default::default());
    assert_eq!(loaded.actor_race(me), Some(g(NORD)));
}

/// What the vanilla scripts ask: the opening's `ShowRaceMenu` and the
/// `GetActorBase().GetRace()` its `AddRaceSpells` picks the spell by.
#[test]
fn scripts_ask_for_the_menu_and_read_the_choice() {
    let native = |ret: &str| Func::new(ret).native();
    let mut source = MemorySource::default();
    for script in [
        Script::new("Actor")
            .func("", "GetActorBase", native("ActorBase"))
            .func("", "GetRace", native("Race")),
        Script::new("ActorBase")
            .func("", "GetRace", native("Race"))
            .func("", "GetSex", native("Int")),
        Script::new("Game").func("", "ShowRaceMenu", native("None").global()),
    ] {
        source.insert(script.name(), script.build());
    }
    let world = world_of(vec![("Test.esm", plugin())]);
    let mut rt = Runtime::new(world, source, MemoryLog::default());
    assert!(!rt.take_race_menu_request());
    call_static(&mut rt, "Game", "ShowRaceMenu", vec![]);
    assert!(rt.take_race_menu_request());
    assert!(!rt.take_race_menu_request(), "taken once");
    rt.set_player_look(Look {
        race: g(ELF),
        female: true,
    });
    let player = ObjRef::new(form_handle(rt.player()), "Actor");
    let base = match call(&mut rt, player.clone(), "GetActorBase", vec![]) {
        Value::Object(o) => ObjRef::new(o.handle, "ActorBase"),
        other => panic!("{other:?}"),
    };
    for (object, race) in [(player, "GetRace"), (base.clone(), "GetRace")] {
        match call(&mut rt, object, race, vec![]) {
            Value::Object(o) => assert_eq!(o.handle, form_handle(g(ELF))),
            other => panic!("{other:?}"),
        }
    }
    assert!(matches!(
        call(&mut rt, base, "GetSex", vec![]),
        Value::Int(1)
    ));
}

#[test]
fn an_alias_of_the_player_is_named_as_the_character() {
    let mut rt = runtime();
    assert!(rt.start_quest(g(QUEST)));
    rt.run_ops(1_000_000);
    // The records' name of the player, as a host's string tables give it.
    let expand = |rt: &mut Runtime| {
        let mut names = |form| {
            (form == g(PLAYER)).then(|| sky_runtime::ObjectNames {
                full: "Prisoner".into(),
                short: None,
            })
        };
        rt.expand_text_in(
            "<Alias=Player>, <Alias.ShortName=Player>",
            Some(g(QUEST)),
            &mut names,
        )
    };
    assert_eq!(expand(&mut rt), "Prisoner, Prisoner");
    rt.set_player_name("Ashe");
    assert_eq!(expand(&mut rt), "Ashe, Ashe");
}
