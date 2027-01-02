//! Character creation's race and sex: the race's gifts move to the player
//! and back ([`sky_runtime::character`]).

use crate::common::{alias, call, call_static, dnam, world_of};
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::testutil::{Func, Script};
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_records::actors::HeadPartType;
use sky_runtime::character::{Choices, Feature, Features, Look, MAX_NAME};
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
        let mut names = |form, _| {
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

const FEMALE_HAIR: u32 = 0x400;
const RACE_HAIR: u32 = 0x401;
const OTHER_HAIR: u32 = 0x402;
const ELF_HAIR: u32 = 0x403;
const NO_SCAR: u32 = 0x404;
const SCAR: u32 = 0x405;
const HAIRLINE: u32 = 0x406;
const NORDS: u32 = 0x410;
const ELVES: u32 = 0x411;
const BROWN: u32 = 0x420;
const BLOND: u32 = 0x421;
/// Listed twice: one place of the slider.
const PRESET: u32 = 0x430;
/// Listed, but of another race: no place of the slider.
const ELF_PRESET: u32 = 0x431;

fn form(tag: &[u8; 4], id: u32) -> Vec<u8> {
    sub(tag, &id.to_le_bytes())
}

/// A head part: type, `DATA` flags, race list and whether it has a model.
fn part(id: u32, kind: u32, flags: u8, races: u32, model: bool) -> Vec<u8> {
    let mut body = sub(b"EDID", &zstr(&format!("Part{id}")));
    if model {
        body.extend(sub(b"MODL", &zstr(&format!("head{id}.nif"))));
    }
    body.extend(sub(b"DATA", &[flags]));
    body.extend(form(b"PNAM", kind));
    if id == RACE_HAIR {
        body.extend(form(b"HNAM", HAIRLINE));
    }
    body.extend(form(b"RNAM", races));
    record(b"HDPT", 0, id, &body)
}

/// A game whose Nords and elves have hair, scars and colours to choose.
fn head_runtime() -> (Runtime, std::sync::Arc<sky_world::World<'static>>) {
    const HAIR: u32 = 3;
    const SCARS: u32 = 5;
    let mut f = tes4(1, 0, &[], None);
    let mut lists = record(b"FLST", 0, NORDS, &form(b"LNAM", NORD));
    lists.extend(record(b"FLST", 0, ELVES, &form(b"LNAM", ELF)));
    f.extend(group(*b"FLST", 0, &lists));
    // Playable male 0x03, playable female 0x05, an extra 0x0B.
    let mut parts = part(FEMALE_HAIR, HAIR, 0x05, NORDS, true);
    parts.extend(part(RACE_HAIR, HAIR, 0x03, NORDS, true));
    parts.extend(part(OTHER_HAIR, HAIR, 0x03, NORDS, true));
    parts.extend(part(ELF_HAIR, HAIR, 0x03, ELVES, true));
    parts.extend(part(NO_SCAR, SCARS, 0x03, NORDS, false));
    parts.extend(part(SCAR, SCARS, 0x03, NORDS, true));
    parts.extend(part(HAIRLINE, HAIR, 0x0B, NORDS, true));
    f.extend(group(*b"HDPT", 0, &parts));
    let color = |id| record(b"CLFM", 0, id, &form(b"CNAM", id));
    f.extend(group(*b"CLFM", 0, &[color(BROWN), color(BLOND)].concat()));
    let mut race = sub(b"DATA", &{
        let mut d = [0u8; 128];
        d[32] = 1;
        d
    });
    race.extend(sub(b"MNAM", &[]));
    race.extend(sub(b"ANAM", &zstr("skeleton.nif")));
    race.extend(sub(b"NAM0", &[]));
    race.extend(sub(b"MNAM", &[]));
    race.extend(form(b"HEAD", RACE_HAIR));
    race.extend(form(b"AHCM", BROWN));
    race.extend(form(b"AHCM", BLOND));
    race.extend(form(b"RPRM", PRESET));
    race.extend(form(b"RPRM", PRESET));
    race.extend(form(b"RPRM", ELF_PRESET));
    f.extend(group(*b"RACE", 0, &record(b"RACE", 0, NORD, &race)));
    let mut npc = sub(b"ACBS", &[0u8; 24]);
    npc.extend(form(b"RNAM", NORD));
    npc.extend(sub(b"NAM7", &100.0f32.to_le_bytes()));
    let mut preset = sub(b"ACBS", &[0u8; 24]);
    preset.extend(form(b"RNAM", NORD));
    preset.extend(form(b"PNAM", OTHER_HAIR));
    preset.extend(form(b"HCLF", BLOND));
    preset.extend(sub(b"NAM7", &33.3f32.to_le_bytes()));
    let morphs = [0.35f32; 19].map(f32::to_le_bytes).concat();
    preset.extend(sub(b"NAM9", &morphs));
    let mut elf = sub(b"ACBS", &[0u8; 24]);
    elf.extend(form(b"RNAM", ELF));
    let mut npcs = record(b"NPC_", 0, PLAYER, &npc);
    npcs.extend(record(b"NPC_", 0, PRESET, &preset));
    npcs.extend(record(b"NPC_", 0, ELF_PRESET, &elf));
    f.extend(group(*b"NPC_", 0, &npcs));
    let world = world_of(vec![("Test.esm", f)]);
    let rt = Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default());
    (rt, world)
}

/// The models of the player's head and the hair colour and weight.
fn drawn(rt: &Runtime, world: &sky_world::World<'_>) -> (Vec<String>, Option<[f32; 3]>, f32) {
    let opts = sky_world::actors::AppearanceOptions {
        features: rt.player_features(),
        ..Default::default()
    };
    let a = world
        .actor_appearance_with(g(PLAYER), g(PLAYER_REF), &opts)
        .expect("appearance");
    let parts = a.parts.iter().filter_map(|p| p.name.clone()).collect();
    (parts, a.hair_color, a.weight)
}

#[test]
fn a_race_and_sex_choose_among_their_parts_and_the_body_wears_them() {
    let (mut rt, world) = head_runtime();
    let hair = Feature::Part(HeadPartType::Hair);
    let scar = Feature::Part(HeadPartType::Scar);
    let list = |feature, forms: [u32; 2], at| Choices {
        feature,
        forms: forms.map(g).to_vec(),
        at,
    };
    // Not the other sex's, another race's or an extra; the worn hair is
    // the race's, and no scar is the part without a model.
    let offered = [
        list(hair, [RACE_HAIR, OTHER_HAIR], 0),
        list(Feature::HairColor, [BROWN, BLOND], 0),
        list(scar, [NO_SCAR, SCAR], 0),
    ];
    assert_eq!(rt.character_choices(), offered);
    assert_eq!(rt.player_weight(), 100);
    let (parts, _, weight) = drawn(&rt, &world);
    // Nothing chosen: the record's FaceGen head, which has no parts.
    assert_eq!((parts, weight), (Vec::new(), 1.0));

    rt.choose_feature(hair, g(OTHER_HAIR));
    rt.choose_feature(Feature::HairColor, g(BLOND));
    rt.set_player_weight(0);
    let (parts, color, weight) = drawn(&rt, &world);
    assert_eq!((parts, weight), (vec!["Part1026".into()], 0.0));
    assert_eq!(color.expect("colour")[0], f32::from(BLOND as u8) / 255.0);
    assert_eq!(rt.character_choices()[0].at, 1);

    // What the race does not offer, or is gone, leaves the race's own.
    for gone in [ELF_HAIR, FEMALE_HAIR, 0x999] {
        rt.choose_feature(hair, g(gone));
        assert_eq!(drawn(&rt, &world).0, ["Part1025", "Part1030"], "{gone:x}");
    }
}

/// The record's nose type 3 is not one the race lists: it is offered while
/// it is worn, and the caller hears when its place is gone. The settings are
/// read once, not at each step.
#[test]
fn a_type_the_race_does_not_list_leaves_the_slider_with_it() {
    let mut f = tes4(1, 0, &[], None);
    let mut race = sub(b"DATA", &{
        let mut d = [0u8; 128];
        d[32] = 1;
        d
    });
    race.extend(sub(b"NAM0", &[]));
    race.extend(sub(b"MNAM", &[]));
    race.extend(form(b"MPAI", 0));
    let mut listed = [0u8; 32];
    listed[0] = 0b10_0010;
    race.extend(sub(b"MPAV", &listed));
    f.extend(group(*b"RACE", 0, &record(b"RACE", 0, NORD, &race)));
    let mut npc = sub(b"ACBS", &[0u8; 24]);
    npc.extend(form(b"RNAM", NORD));
    let types = [3, u32::MAX, u32::MAX, u32::MAX].map(u32::to_le_bytes);
    npc.extend(sub(b"NAMA", &types.concat()));
    f.extend(group(*b"NPC_", 0, &record(b"NPC_", 0, PLAYER, &npc)));
    let world = world_of(vec![("Test.esm", f)]);
    let mut rt = Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default());
    let nose = |rt: &mut Runtime| rt.face_choices().into_iter().find(|c| c.0 == 18);
    let value = |rt: &Runtime| rt.player_features().face.last().map(|f| f.value);

    // The places are the types 0, 1, 3 and 5.
    assert_eq!(nose(&mut rt), Some((18, 4, 2)));
    let reads = world.settings_reads();
    assert!(rt.choose_face(18, 3), "3 is gone");
    assert_eq!(value(&rt), Some(5));
    assert_eq!(nose(&mut rt), Some((18, 3, 2)));
    assert!(!rt.choose_face(18, 1), "the same places");
    assert_eq!(value(&rt), Some(1));
    assert!(!rt.choose_face(0, 20) && !rt.choose_face(18, 3));
    assert_eq!(world.settings_reads(), reads);
}

/// A preset replaces what was chosen and every slider stands where it puts
/// it, with its own fine values; a slider moved after changes only itself.
#[test]
fn a_preset_replaces_the_choices_and_later_sliders_go_over_it() {
    let (mut rt, world) = head_runtime();
    let hair = Feature::Part(HeadPartType::Hair);
    rt.set_player_weight(70);
    rt.choose_feature(hair, g(RACE_HAIR));
    rt.choose_face(0, 0);
    assert_eq!(rt.preset_choice(), (2, 0), "the start and one preset");
    rt.choose_preset(1);
    assert_eq!(rt.preset_choice(), (2, 1));
    assert_eq!(rt.player_features().head_parts, []);
    assert_eq!(rt.player_weight(), 33);
    let (parts, color, weight) = drawn(&rt, &world);
    assert_eq!((parts, weight), (vec!["Part1026".into()], 0.333));
    assert_eq!(color.expect("colour")[0], f32::from(BLOND as u8) / 255.0);
    let choices = rt.character_choices();
    assert_eq!((choices[0].at, choices[1].at), (1, 1), "hair and colour");
    // 0.35 stands at the tenth 4: place 14 of -10..=10.
    let morph = rt.face_choices().into_iter().find(|c| c.0 == 0);
    assert_eq!(morph, Some((0, 21, 14)));

    rt.choose_feature(hair, g(RACE_HAIR));
    let (parts, color, weight) = drawn(&rt, &world);
    assert_eq!(
        (parts, weight),
        (vec!["Part1025".into(), "Part1030".into()], 0.333)
    );
    assert!(color.is_some(), "the preset's colour stays");

    let mut snap = rt.snapshot();
    let (mut loaded, _) = head_runtime();
    loaded.restore(&snap);
    assert_eq!(loaded.preset_choice(), (2, 1));
    // A save naming no preset of the race: the record's head stands.
    for hostile in [ELF_PRESET, BROWN, 0x999] {
        snap.character.features = Features {
            preset: Some(g(hostile)),
            ..Features::default()
        };
        loaded.restore(&snap);
        assert_eq!(loaded.preset_choice(), (2, 0), "{hostile:x}");
        assert_eq!(drawn(&loaded, &world).2, 1.0, "{hostile:x}");
    }

    // Another sex has its own presets; place 0 is the start again.
    rt.choose_preset(9);
    assert_eq!(rt.preset_choice(), (2, 1), "no such place");
    rt.set_player_look(Look {
        race: g(NORD),
        female: true,
    });
    assert_eq!(rt.player_features().preset, None);
    assert_eq!(rt.preset_choice(), (1, 0));
    rt.set_player_look(Look {
        race: g(NORD),
        female: false,
    });
    rt.choose_preset(1);
    rt.choose_preset(0);
    assert_eq!(rt.player_features(), Default::default());
    assert_eq!(rt.player_weight(), 100);
}
