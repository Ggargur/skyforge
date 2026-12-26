//! What scripts hear of a thing used (#514): a container opened and
//! closed, a spell cast, a shout or spell put in hand or away.

use sky_esp::testutil::{group, record, sub, zstr};
use sky_papyrus::testutil::{Func, Script};
use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::magic::{HAND_LEFT, HAND_RIGHT};
use sky_runtime::{Message, Runtime};

use crate::common::*;
use crate::whereabouts::{MAN, plugin};

const WATCH: u32 = 0xD30;
const PLAYER: u32 = 0x14;
const CHEST_BASE: u32 = 0xD31;
const CHEST: u32 = 0xD32;
const ROOM: u32 = 0xD33;
const FLAMES: u32 = 0xD34;
const FROST: u32 = 0xD35;
const FUS: u32 = 0xD36;
const YOL: u32 = 0xD37;

/// Handlers that trace their event and its first argument.
fn says(name: &str, events: &[(&str, &[(&str, &str)])]) -> Script {
    let mut script = Script::new(name).extends("ReferenceAlias");
    for &(event, params) in events {
        let code = format!(
            "Cast ::s a\nStrCat ::s \"{event} \" ::s\n\
             CallStatic Debug Trace ::NoneVar ::s 0"
        );
        let f = Func::new("None")
            .params(params)
            .locals(&[("::NoneVar", "None"), ("::s", "String")])
            .code(&code);
        script = script.func("", event, f);
    }
    script
}

fn booted() -> Runtime {
    let aliases = [(0, "Used"), (1, "Chest")];
    let quest = [
        sub(b"EDID", &zstr("Used")),
        sub(b"VMAD", &quest_vmad(&[], "QF_Used", &[], WATCH, &aliases)),
        sub(b"DNAM", &dnam(sky_records::quest::QUEST_START_GAME_ENABLED)),
        alias(0, "Player", b"ALFR", PLAYER),
        alias(1, "Chest", b"ALFR", CHEST),
    ]
    .concat();
    let named = |sig: &[u8; 4], id: u32| record(sig, 0, id, &sub(b"EDID", &zstr("X")));
    let mut file = plugin();
    file.extend(group(*b"QUST", 0, &record(b"QUST", 0, WATCH, &quest)));
    file.extend(group(*b"CONT", 0, &named(b"CONT", CHEST_BASE)));
    let spells = [named(b"SPEL", FLAMES), named(b"SPEL", FROST)].concat();
    file.extend(group(*b"SPEL", 0, &spells));
    let shouts = [named(b"SHOU", FUS), named(b"SHOU", YOL)].concat();
    file.extend(group(*b"SHOU", 0, &shouts));
    let chest = placed(b"REFR", CHEST, 0x400, CHEST_BASE, [0.0; 3], None, None);
    let cell = [
        record(b"CELL", 0, ROOM, &sub(b"DATA", &[1, 0])),
        group(ROOM.to_le_bytes(), 6, &group(ROOM.to_le_bytes(), 8, &chest)),
    ]
    .concat();
    file.extend(group(
        *b"CELL",
        0,
        &group([0; 4], 2, &group([0; 4], 3, &cell)),
    ));

    let mut src = MemorySource::default();
    let mut scripts = library();
    let equip: &[(&str, &str)] = &[("a", "Form"), ("b", "ObjectReference")];
    scripts.push(says(
        "Used",
        &[
            ("OnSpellCast", &[("a", "Form")]),
            ("OnObjectEquipped", equip),
            ("OnObjectUnequipped", equip),
            ("OnSit", &[("a", "ObjectReference")]),
            ("OnGetUp", &[("a", "ObjectReference")]),
            ("OnPlayerLoadGame", &[]),
        ],
    ));
    let by: &[(&str, &str)] = &[("a", "ObjectReference")];
    let removed: &[(&str, &str)] = &[
        ("a", "Form"),
        ("b", "Int"),
        ("c", "ObjectReference"),
        ("d", "ObjectReference"),
    ];
    scripts.push(says(
        "Chest",
        &[("OnOpen", by), ("OnClose", by), ("OnItemRemoved", removed)],
    ));
    for s in &scripts {
        src.insert(s.name(), s.build());
    }
    let world = world_of(vec![("Test.esm", file)]);
    let mut rt = Runtime::new(world, src, MemoryLog::default());
    rt.start_new_game().expect("startup");
    heard(&mut rt);
    rt
}

/// What the handlers traced since the last call: the event and the form.
fn heard(rt: &mut Runtime) -> Vec<String> {
    rt.run_ops(1_000_000);
    rt.take_messages()
        .into_iter()
        .filter_map(|m| match m {
            Message::Trace { mut text, .. } => {
                for (id, name) in [
                    (PLAYER, "player"),
                    (FLAMES, "flames"),
                    (FROST, "frost"),
                    (FUS, "fus"),
                    (YOL, "yol"),
                    (CHEST, "chest"),
                ] {
                    let shown = format!("({id:08X})>]");
                    if text.ends_with(&shown) {
                        let event = text.split_whitespace().next().unwrap_or_default();
                        text = format!("{event} {name}");
                    }
                }
                Some(text)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_chest_hears_who_opened_and_closed_it() {
    let mut rt = booted();
    let me = rt.player();
    rt.container_opened(gid(CHEST), me);
    assert_eq!(heard(&mut rt), ["OnOpen player"]);
    rt.container_closed(gid(CHEST), me);
    assert_eq!(heard(&mut rt), ["OnClose player"]);
    // Nobody's pockets are opened, and no such reference.
    assert_eq!(rt.container_opened(gid(MAN), me), 0);
    assert_eq!(rt.container_opened(gid(0xDEAD), me), 0);
}

#[test]
fn a_cast_is_heard_with_what_was_cast() {
    let mut rt = booted();
    let me = rt.player();
    rt.spell_was_cast(me, gid(FLAMES));
    assert_eq!(heard(&mut rt), ["OnSpellCast flames"]);
}

#[test]
fn a_shout_taken_up_or_put_away_is_told_once() {
    let mut rt = booted();
    let me = rt.player();
    assert!(rt.equip_shout(me, gid(FUS)));
    assert_eq!(heard(&mut rt), ["OnObjectEquipped fus"]);
    assert!(rt.equip_shout(me, gid(FUS)));
    assert!(heard(&mut rt).is_empty(), "it was there");
    // The old one first.
    assert!(rt.equip_shout(me, gid(YOL)));
    assert_eq!(
        heard(&mut rt),
        ["OnObjectUnequipped fus", "OnObjectEquipped yol"]
    );
    assert!(rt.unequip_shout(me, gid(YOL)));
    assert_eq!(heard(&mut rt), ["OnObjectUnequipped yol"]);
}

#[test]
fn a_spell_in_hand_is_told_and_a_save_load_is_not() {
    let mut rt = booted();
    let me = rt.player();
    // One spell, both hands at once: once.
    assert!(rt.equip_spell(me, HAND_LEFT, Some(gid(FLAMES))));
    assert!(rt.equip_spell(me, HAND_RIGHT, Some(gid(FLAMES))));
    assert_eq!(heard(&mut rt), ["OnObjectEquipped flames"]);
    assert!(rt.equip_spell(me, HAND_RIGHT, Some(gid(FROST))));
    assert_eq!(
        heard(&mut rt),
        ["OnObjectUnequipped flames", "OnObjectEquipped frost"]
    );
    rt.equip_shout(me, gid(FUS));
    heard(&mut rt);
    let save = rt.snapshot();
    rt.equip_spell(me, HAND_LEFT, None);
    heard(&mut rt);
    rt.restore(&save);
    assert_eq!(rt.equipped_spell(me, HAND_LEFT), Some(gid(FLAMES)));
    assert!(heard(&mut rt).is_empty(), "a load puts nothing in hand");
}

#[test]
fn a_load_drops_what_was_not_yet_told_and_each_change_is_told_in_order() {
    let mut rt = booted();
    let me = rt.player();
    let save = rt.snapshot();
    rt.equip_spell(me, HAND_LEFT, Some(gid(FLAMES)));
    rt.equip_shout(me, gid(FUS));
    rt.restore(&save);
    assert!(heard(&mut rt).is_empty());
    // Taken, put away and taken before the scripts run.
    rt.equip_shout(me, gid(FUS));
    rt.unequip_shout(me, gid(FUS));
    rt.equip_shout(me, gid(FUS));
    assert_eq!(
        heard(&mut rt),
        [
            "OnObjectEquipped fus",
            "OnObjectUnequipped fus",
            "OnObjectEquipped fus"
        ]
    );
}

#[test]
fn sitting_getting_up_and_a_load_are_heard() {
    let mut rt = booted();
    let me = rt.player();
    rt.actor_sat(me, gid(CHEST));
    assert_eq!(heard(&mut rt), ["OnSit chest"]);
    rt.actor_got_up(me, gid(CHEST));
    assert_eq!(heard(&mut rt), ["OnGetUp chest"]);
    let save = rt.snapshot();
    rt.restore(&save);
    assert!(
        heard(&mut rt).is_empty(),
        "the host says when a load is done"
    );
    rt.player_loaded_game();
    assert_eq!(heard(&mut rt).len(), 1);
}

#[test]
fn what_the_player_consumes_is_cast_and_equipped_each_time() {
    let mut rt = booted();
    rt.player_consumed(gid(FLAMES));
    assert_eq!(
        heard(&mut rt),
        ["OnSpellCast flames", "OnObjectEquipped flames"]
    );
    rt.player_consumed(gid(FLAMES));
    assert_eq!(heard(&mut rt).len(), 2, "each one is told");
}

#[test]
fn what_was_taken_is_told_before_the_menu_closes() {
    let mut rt = booted();
    let me = rt.player();
    rt.add_item(gid(CHEST), gid(FLAMES), 1);
    heard(&mut rt);
    rt.container_opened(gid(CHEST), me);
    rt.transfer(gid(CHEST), me, gid(FLAMES), 1);
    rt.container_closed(gid(CHEST), me);
    assert_eq!(
        heard(&mut rt),
        ["OnOpen player", "OnItemRemoved flames", "OnClose player"]
    );
}
