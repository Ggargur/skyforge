//! Objects one talks to over a synthetic plugin: a talking activator
//! (`TACT`) and a marker that speaks in a scene with an `NPC_`'s voice.
use crate::common;

use common::*;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::{Approach, DefaultAction, Runtime, ScriptedSay, form_handle};

const STONE_VOICE: u32 = 0x0100_0810;
const SPIRIT_VOICE: u32 = 0x0100_0811;
const STONE_BASE: u32 = 0x0100_0820;
const MARKER_STAT: u32 = 0x0100_0821;
const SPIRIT_NPC: u32 = 0x0100_0822;
const STONE: u32 = 0x0100_0A20;
const SPOT: u32 = 0x0100_0A21;
const QUEST: u32 = 0x0100_0D20;
const SCENE: u32 = 0x0100_0E00;
const T_HELLO: u32 = 0x0100_1100;
const T_STONE: u32 = 0x0100_1101;
const T_SPOT: u32 = 0x0100_1102;
const I_HELLO: u32 = 0x0100_1200;
const I_STONE: u32 = 0x0100_1201;
const I_SPOT: u32 = 0x0100_1202;

fn own(local: u32) -> GlobalFormId {
    GlobalFormId::new(1, local & 0xFF_FFFF)
}

/// A topic of the quest with one line.
fn topic(id: u32, subtype: &[u8; 4], info: u32, conds: &[Vec<u8>], said_as: u32) -> Vec<u8> {
    let b = [
        sub(b"EDID", &zstr(&format!("T{id:X}"))),
        sub(b"PNAM", &50.0f32.to_le_bytes()),
        sub(b"QNAM", &u32s(QUEST)),
        sub(b"DATA", &[0, 0, 0, 0]),
        sub(b"SNAM", subtype),
        sub(b"TIFC", &u32s(1)),
    ]
    .concat();
    let mut t = vec![0u8; 24];
    t[12] = 1;
    let mut i = sub(b"ENAM", &[0, 0, 0, 0]);
    i.extend(sub(b"TRDT", &t));
    i.extend(sub(b"NAM1", &zstr("Listen.")));
    i.extend(conds.concat());
    if said_as != 0 {
        i.extend(sub(b"ANAM", &u32s(said_as)));
    }
    let mut out = record(b"DIAL", 0, id, &b);
    out.extend(group(id.to_le_bytes(), 7, &record(b"INFO", 0, info, &i)));
    out
}

/// A scene: the stone speaks in phase 0, the marker in phase 1.
fn scene() -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr("Speaks"));
    b.extend(sub(b"FNAM", &u32s(0)));
    for _ in 0..2 {
        b.extend(sub(b"HNAM", &[]));
        b.extend(sub(b"NAM0", &zstr("")));
        b.extend(sub(b"NEXT", &[]));
        b.extend(sub(b"NEXT", &[]));
        b.extend(sub(b"HNAM", &[]));
    }
    for alias in [0, 1] {
        b.extend(sub(b"ALID", &u32s(alias)));
        b.extend(sub(b"LNAM", &u32s(0)));
        b.extend(sub(b"DNAM", &u32s(0)));
    }
    for (index, (alias, topic)) in [(0, T_STONE), (1, T_SPOT)].into_iter().enumerate() {
        let phase = index as u32;
        b.extend(sub(b"ANAM", &0u16.to_le_bytes()));
        b.extend(sub(b"NAM0", &zstr("")));
        b.extend(sub(b"ALID", &u32s(alias)));
        b.extend(sub(b"INAM", &u32s(phase + 1)));
        b.extend(sub(b"SNAM", &u32s(phase)));
        b.extend(sub(b"ENAM", &u32s(phase)));
        b.extend(sub(b"DATA", &u32s(topic)));
        b.extend(sub(b"HTID", &u32s(u32::MAX)));
        b.extend(sub(b"ANAM", &[]));
    }
    b.extend(sub(b"PNAM", &u32s(QUEST)));
    record(b"SCEN", 0, SCENE, &b)
}

fn plugin_bytes() -> Vec<u8> {
    let mut f = tes4(0, 0, &["Test.esm"], None);
    let voices = [(STONE_VOICE, "StoneVoice"), (SPIRIT_VOICE, "SpiritVoice")]
        .map(|(id, edid)| record(b"VTYP", 0, id, &sub(b"EDID", &zstr(edid))))
        .concat();
    f.extend(group(*b"VTYP", 0, &voices));
    let stone = [
        sub(b"EDID", &zstr("Stone")),
        sub(b"FULL", &zstr("Stone")),
        sub(b"VNAM", &u32s(STONE_VOICE)),
    ]
    .concat();
    f.extend(group(*b"TACT", 0, &record(b"TACT", 0, STONE_BASE, &stone)));
    let marker = sub(b"EDID", &zstr("Spot"));
    f.extend(group(
        *b"STAT",
        0,
        &record(b"STAT", 0, MARKER_STAT, &marker),
    ));
    let spirit = sub(b"VTCK", &u32s(SPIRIT_VOICE));
    f.extend(group(*b"NPC_", 0, &record(b"NPC_", 0, SPIRIT_NPC, &spirit)));
    let mut q = sub(b"EDID", &zstr("Speaking"));
    q.extend(sub(
        b"DNAM",
        &dnam(sky_records::quest::QUEST_START_GAME_ENABLED),
    ));
    q.extend(sub(b"NEXT", &[]));
    q.extend(alias(0, "Stone", b"ALFR", STONE));
    q.extend(alias(1, "Spot", b"ALFR", SPOT));
    f.extend(group(*b"QUST", 0, &record(b"QUST", 0, QUEST, &q)));
    let asks = [ctda(0, 1.0, 72, STONE_BASE, 0)];
    let topics = [
        topic(T_HELLO, b"HELO", I_HELLO, &asks, 0),
        topic(T_STONE, b"SCEN", I_STONE, &[], 0),
        topic(T_SPOT, b"SCEN", I_SPOT, &[], SPIRIT_NPC),
    ]
    .concat();
    f.extend(group(*b"DIAL", 0, &topics));
    f.extend(group(*b"SCEN", 0, &scene()));
    let refs = [
        placed(
            b"REFR",
            STONE,
            0x400,
            STONE_BASE,
            [1.0, 2.0, 3.0],
            None,
            None,
        ),
        placed(
            b"REFR",
            SPOT,
            0x400,
            MARKER_STAT,
            [4.0, 5.0, 6.0],
            None,
            None,
        ),
    ]
    .concat();
    f.extend(group(*b"CELL", 0, &refs));
    f
}

fn fresh() -> Runtime {
    let world = world_of(vec![("Test.esm", plugin()), ("Talk.esp", plugin_bytes())]);
    let (mut rt, _) = runtime_over(world);
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt
}

fn step(rt: &mut Runtime) -> Vec<ScriptedSay> {
    rt.advance_time(std::time::Duration::from_millis(100), false, 0.0);
    rt.run_ops(1_000_000);
    rt.take_say_requests()
}

fn voice_of(say: &ScriptedSay) -> &str {
    say.lines[0].responses[0].voice.as_deref().expect("a voice")
}

#[test]
fn a_talking_activator_is_talked_to_like_a_person() {
    let mut rt = fresh();
    let stone = own(STONE);
    assert_eq!(rt.approach(stone), Some(Approach::Talk));
    let player = rt.player();
    let a = rt.activate(stone, Some(player));
    assert_eq!(a.action, DefaultAction::Talk);
    let lines = rt.dialogue_start(stone);
    assert_eq!(lines.len(), 1, "GetIsID holds for it");
    let voice = lines[0].responses[0].voice.as_deref().expect("a voice");
    assert!(voice.contains("/stonevoice/"), "{voice}");
    assert_eq!(rt.voice_type(stone), Some(own(STONE_VOICE)));
}

#[test]
fn a_scripts_activate_by_the_player_starts_the_talk() {
    let mut rt = fresh();
    let stone = ObjRef::new(form_handle(own(STONE)), "ObjectReference");
    let me = Value::Object(ObjRef::new(form_handle(rt.player()), "Actor"));
    call(&mut rt, stone, "Activate", vec![me]);
    assert_eq!(rt.take_player_talk(), Some(own(STONE)));
    assert_eq!(rt.take_player_talk(), None);
}

#[test]
fn a_load_takes_a_scripts_talk_back() {
    let mut rt = fresh();
    let before = rt.snapshot();
    let stone = ObjRef::new(form_handle(own(STONE)), "ObjectReference");
    let me = Value::Object(ObjRef::new(form_handle(rt.player()), "Actor"));
    call(&mut rt, stone, "Activate", vec![me]);
    rt.restore(&before);
    assert_eq!(rt.take_player_talk(), None);
}

#[test]
fn objects_say_their_lines_of_a_scene() {
    let mut rt = fresh();
    assert!(rt.start_scene(own(SCENE), true));
    let said = step(&mut rt);
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].lines[0].speaker, own(STONE));
    assert!(voice_of(&said[0]).contains("/stonevoice/"));
    // The action ends when the line does.
    assert!(step(&mut rt).is_empty());
    assert_eq!(rt.scene_phase(own(SCENE)), Some(0));
    rt.say_finished(said[0].id);
    let said = step(&mut rt);
    assert_eq!(said[0].lines[0].speaker, own(SPOT));
    // The marker has no voice of its own: the `ANAM` one's.
    assert!(voice_of(&said[0]).contains("/spiritvoice/"));
}

#[test]
fn a_disabled_object_says_nothing_in_a_scene() {
    let mut rt = fresh();
    let stone = ObjRef::new(form_handle(own(STONE)), "ObjectReference");
    call(&mut rt, stone, "Disable", vec![]);
    assert_eq!(rt.object_gone(own(STONE)), Some(true));
    assert!(rt.start_scene(own(SCENE), true));
    let said: Vec<_> = (0..3).flat_map(|_| step(&mut rt)).collect();
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].lines[0].speaker, own(SPOT));
}
