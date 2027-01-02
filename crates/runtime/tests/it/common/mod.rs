//! A synthetic plugin and script set for runtime tests: an engine script
//! library declaring the natives, quests with VMAD fragments and aliases,
//! and persistent references with scripts.
#![allow(dead_code)]

use std::sync::Arc;

use sky_esp::Plugin;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::{GlobalFormId, LoadOrder, PluginInfo};
use sky_papyrus::testutil::{Func, Script};
use sky_papyrus::{MemoryLog, MemorySource, Value};
use sky_runtime::Runtime;
use sky_world::World;

pub mod fills;
pub mod social;

pub const GLOB: u32 = 0x800;
pub const BOSS_NPC: u32 = 0x801;
pub const MARKER_BASE: u32 = 0x802;
pub const LEVER_BASE: u32 = 0x803;
pub const KEYWORD: u32 = 0x804;
pub const MARKER: u32 = 0xA01;
pub const LEVER: u32 = 0xA02;
pub const CHILD: u32 = 0xA03;
pub const BOSS: u32 = 0xA04;
pub const OPPOSITE_CHILD: u32 = 0xA05;
pub const START_QUEST: u32 = 0xD00;
pub const LATER_QUEST: u32 = 0xD01;
pub const ONCE_QUEST: u32 = 0xD02;
pub const BARE_LEVER: u32 = 0xA06;
pub const LIST: u32 = 0x805;
/// A weapon of damage 3 and one of none, and ammo of damage 2 and of none.
pub const DART_GUN: u32 = 0x806;
pub const DUST_GUN: u32 = 0x807;
pub const DART: u32 = 0x808;
pub const DUST: u32 = 0x809;
/// An ammo whose projectile has the explosion flag, as the catapults'.
pub const FIREBALL: u32 = 0x80a;
const FIREBALL_PROJ: u32 = 0x80b;
const DART_PROJ: u32 = 0x80c;
pub const TEST_CELL: u32 = 0x900;

const PERSISTENT: u32 = 0x400;
const DISABLED: u32 = 0x800;

pub fn gid(local: u32) -> GlobalFormId {
    GlobalFormId::new(0, local)
}

// ------------------------------------------------------------------ VMAD

pub enum P {
    Obj(u32, i16),
    Int(i32),
}

fn w(s: &str) -> Vec<u8> {
    let mut v = (s.len() as u16).to_le_bytes().to_vec();
    v.extend(s.as_bytes());
    v
}

fn obj(form: u32, alias: i16) -> Vec<u8> {
    let mut v = 0u16.to_le_bytes().to_vec();
    v.extend(alias.to_le_bytes());
    v.extend(form.to_le_bytes());
    v
}

fn scripts(list: &[(&str, Vec<(&str, P)>)]) -> Vec<u8> {
    let mut d = (list.len() as u16).to_le_bytes().to_vec();
    for (name, props) in list {
        // A leading '-' marks the script "inherited and removed" (status 3).
        match name.strip_prefix('-') {
            Some(n) => {
                d.extend(w(n));
                d.push(3);
            }
            None => {
                d.extend(w(name));
                d.push(0);
            }
        }
        d.extend((props.len() as u16).to_le_bytes());
        for (p, v) in props {
            d.extend(w(p));
            match v {
                P::Obj(f, a) => {
                    d.extend([1, 1]);
                    d.extend(obj(*f, *a));
                }
                P::Int(i) => {
                    d.extend([3, 1]);
                    d.extend(i.to_le_bytes());
                }
            }
        }
    }
    d
}

pub fn vmad(list: &[(&str, Vec<(&str, P)>)]) -> Vec<u8> {
    let mut d = 5i16.to_le_bytes().to_vec();
    d.extend(2i16.to_le_bytes());
    d.extend(scripts(list));
    d
}

/// A quest VMAD: scripts, stage fragments (stage, log entry, fragment) on `file`, and
/// alias scripts.
pub fn quest_vmad(
    list: &[(&str, Vec<(&str, P)>)],
    file: &str,
    stages: &[(u16, i32, &str)],
    quest: u32,
    aliases: &[(i16, &str)],
) -> Vec<u8> {
    let mut d = vmad(list);
    d.push(2);
    d.extend((stages.len() as u16).to_le_bytes());
    d.extend(w(file));
    for (stage, entry, frag) in stages {
        d.extend(stage.to_le_bytes());
        d.extend(0i16.to_le_bytes());
        d.extend(entry.to_le_bytes());
        d.push(1);
        d.extend(w(file));
        d.extend(w(frag));
    }
    d.extend((aliases.len() as u16).to_le_bytes());
    for (id, script) in aliases {
        d.extend(obj(quest, *id));
        d.extend(5i16.to_le_bytes());
        d.extend(2i16.to_le_bytes());
        d.extend(scripts(&[(script, vec![])]));
    }
    d
}

// --------------------------------------------------------------- records

fn f32s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

pub fn placed(
    sig: &[u8; 4],
    id: u32,
    flags: u32,
    base: u32,
    pos: [f32; 3],
    xesp: Option<(u32, u8)>,
    vm: Option<Vec<u8>>,
) -> Vec<u8> {
    let mut b = Vec::new();
    if let Some(v) = vm {
        b.extend(sub(b"VMAD", &v));
    }
    b.extend(sub(b"NAME", &base.to_le_bytes()));
    if let Some((p, f)) = xesp {
        let mut d = p.to_le_bytes().to_vec();
        d.extend([f, 0, 0, 0]);
        b.extend(sub(b"XESP", &d));
    }
    let rot = [0.0, 0.0, std::f32::consts::FRAC_PI_2];
    b.extend(sub(b"DATA", &f32s(&[pos, rot].concat())));
    record(sig, flags, id, &b)
}

/// A `CTDA` subrecord: `function(p1, p2) <op> value` run on the subject;
/// `kind` is the type byte (operator and flags).
pub fn ctda(kind: u8, value: f32, function: u16, p1: u32, p2: u32) -> Vec<u8> {
    ctda_on(kind, value, function, p1, p2, 0, 0, -1)
}

/// A `CTDA` with a run-on type, reference and parameter 3.
#[allow(clippy::too_many_arguments)]
pub fn ctda_on(
    kind: u8,
    value: f32,
    function: u16,
    p1: u32,
    p2: u32,
    run_on: u32,
    reference: u32,
    p3: i32,
) -> Vec<u8> {
    let mut d = vec![kind, 0, 0, 0];
    d.extend(value.to_le_bytes());
    d.extend(function.to_le_bytes());
    d.extend([0, 0]);
    for v in [p1, p2, run_on, reference] {
        d.extend(v.to_le_bytes());
    }
    d.extend(p3.to_le_bytes());
    sub(b"CTDA", &d)
}

pub fn u32s(x: u32) -> Vec<u8> {
    x.to_le_bytes().to_vec()
}

pub fn indx(stage: u16, flags: u8) -> Vec<u8> {
    let mut v = stage.to_le_bytes().to_vec();
    v.extend([flags, 0]);
    v
}

pub fn dnam(flags: u16) -> Vec<u8> {
    let mut d = flags.to_le_bytes().to_vec();
    d.extend([50, 0]);
    d.extend(0u32.to_le_bytes());
    d.extend(0u32.to_le_bytes());
    d
}

pub fn alias(id: u32, name: &str, fill: &[u8; 4], target: u32) -> Vec<u8> {
    alias_with(id, name, 0, fill, target)
}

/// [`alias`] with `FNAM` flags.
pub fn alias_with(id: u32, name: &str, flags: u32, fill: &[u8; 4], target: u32) -> Vec<u8> {
    [
        sub(b"ALST", &u32s(id)),
        sub(b"ALID", &zstr(name)),
        sub(b"FNAM", &u32s(flags)),
        sub(fill, &u32s(target)),
        sub(b"ALED", &[]),
    ]
    .concat()
}

pub fn plugin() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    let mut glob = sub(b"EDID", &zstr("TestGlobal"));
    glob.extend(sub(b"FNAM", b"f"));
    glob.extend(sub(b"FLTV", &1.5f32.to_le_bytes()));
    f.extend(group(*b"GLOB", 0, &record(b"GLOB", 0, GLOB, &glob)));
    f.extend(group(
        *b"NPC_",
        0,
        &record(b"NPC_", 0, BOSS_NPC, &sub(b"EDID", &zstr("Boss"))),
    ));
    f.extend(group(
        *b"STAT",
        0,
        &record(
            b"STAT",
            0,
            MARKER_BASE,
            &[sub(b"EDID", &zstr("Marker")), sub(b"KWDA", &u32s(KEYWORD))].concat(),
        ),
    ));
    f.extend(group(
        *b"KYWD",
        0,
        &record(b"KYWD", 0, KEYWORD, &sub(b"EDID", &zstr("IsMarker"))),
    ));
    let mut list = sub(b"EDID", &zstr("List"));
    list.extend(sub(b"LNAM", &u32s(MARKER_BASE)));
    list.extend(sub(b"LNAM", &u32s(KEYWORD)));
    f.extend(group(*b"FLST", 0, &record(b"FLST", 0, LIST, &list)));
    let mut acti = sub(b"EDID", &zstr("Lever"));
    acti.extend(sub(
        b"VMAD",
        &vmad(&[("LeverScript", vec![("Power", P::Int(5))])]),
    ));
    f.extend(group(*b"ACTI", 0, &record(b"ACTI", 0, LEVER_BASE, &acti)));

    let weapon = |id: u32, damage: u16| {
        let data = [&[0u8; 8][..], &damage.to_le_bytes()].concat();
        record(b"WEAP", 0, id, &sub(b"DATA", &data))
    };
    let ammo = |id: u32, projectile: u32, damage: f32| {
        let data = [
            &u32s(projectile)[..],
            &[0u8; 4],
            &damage.to_le_bytes(),
            &[0u8; 4],
        ]
        .concat();
        record(b"AMMO", 0, id, &sub(b"DATA", &data))
    };
    let guns = [weapon(DART_GUN, 3), weapon(DUST_GUN, 0)].concat();
    f.extend(group(*b"WEAP", 0, &guns));
    let darts = [
        ammo(DART, DART_PROJ, 2.0),
        ammo(DUST, 0, 0.0),
        ammo(FIREBALL, FIREBALL_PROJ, 2.0),
    ]
    .concat();
    f.extend(group(*b"AMMO", 0, &darts));
    // The dart's names an explosion too, but has no flag for it.
    let projectile = |id: u32, flags: u16| {
        let mut data = vec![0u8; 92];
        data[..2].copy_from_slice(&flags.to_le_bytes());
        data[36..40].copy_from_slice(&u32s(MARKER_BASE));
        record(b"PROJ", 0, id, &sub(b"DATA", &data))
    };
    let projectiles = [projectile(DART_PROJ, 0x208), projectile(FIREBALL_PROJ, 0x2)].concat();
    f.extend(group(*b"PROJ", 0, &projectiles));

    // Quests.
    let start = [
        sub(b"EDID", &zstr("StartQuest")),
        sub(b"FULL", &zstr("The Start")),
        sub(
            b"VMAD",
            &quest_vmad(
                &[(
                    "QF_StartQuest",
                    vec![
                        ("Marker", P::Obj(MARKER, -1)),
                        ("Glob", P::Obj(GLOB, -1)),
                        ("Lever", P::Obj(LEVER, -1)),
                    ],
                )],
                "QF_StartQuest",
                &[
                    (0, 0, "Fragment_0"),
                    (10, 0, "Fragment_10"),
                    (20, 0, "Fragment_20"),
                ],
                START_QUEST,
                &[(0, "MarkerAlias")],
            ),
        ),
        sub(b"DNAM", &dnam(sky_records::quest::QUEST_START_GAME_ENABLED)),
        sub(b"INDX", &indx(0, sky_records::quest::STAGE_START_UP)),
        sub(b"QSDT", &[0]),
        sub(b"CNAM", b"It begins.\0"),
        sub(b"INDX", &indx(10, 0)),
        sub(b"QSDT", &[sky_records::quest::LOG_COMPLETE_QUEST]),
        sub(b"CNAM", b"It is done.\0"),
        sub(b"INDX", &indx(20, sky_records::quest::STAGE_SHUT_DOWN)),
        sub(b"QSDT", &[0]),
        sub(b"QOBJ", &10u16.to_le_bytes()),
        sub(b"FNAM", &u32s(0)),
        // Marker: while GetStage < 10. Boss: if GetIsID, and of the
        // target (the player) too, ignoring locks.
        sub(b"QSTA", &[0, 0, 0, 0, 0, 0, 0, 0]),
        ctda(0x80, 10.0, 58, START_QUEST, 0),
        sub(b"QSTA", &[1, 0, 0, 0, 1, 0, 0, 0]),
        ctda(0, 1.0, 72, BOSS_NPC, 0),
        ctda_on(0, 1.0, 72, 0x7, 0, 1, 0, -1),
        alias(0, "Marker", b"ALFR", MARKER),
        // Essential while the quest holds it.
        alias_with(
            1,
            "Boss",
            sky_records::quest::ALIAS_ESSENTIAL,
            b"ALUA",
            BOSS_NPC,
        ),
        alias(2, "Hero", b"ALUA", 0x7),
    ]
    .concat();
    let later = [
        sub(b"EDID", &zstr("LaterQuest")),
        // The stage 5 fragment belongs to log entry 2 only.
        sub(
            b"VMAD",
            &quest_vmad(
                &[("LaterScript", vec![])],
                "LaterScript",
                &[(5, 2, "Fragment_5")],
                LATER_QUEST,
                &[],
            ),
        ),
        sub(b"DNAM", &dnam(0)),
        sub(b"INDX", &indx(5, 0)),
        // Entries 0 and 1 fail (stage 99 is never done), so entry 2 is
        // chosen: its flags apply and its fragment runs.
        sub(b"QSDT", &[0]),
        ctda(0, 1.0, 59, LATER_QUEST, 99),
        sub(b"QSDT", &[sky_records::quest::LOG_FAIL_QUEST]),
        ctda(0, 1.0, 59, LATER_QUEST, 99),
        sub(b"QSDT", &[sky_records::quest::LOG_COMPLETE_QUEST]),
    ]
    .concat();
    let once = [
        sub(b"EDID", &zstr("OnceQuest")),
        sub(
            b"DNAM",
            &dnam(
                sky_records::quest::QUEST_RUN_ONCE
                    | sky_records::quest::QUEST_ALLOW_REPEATED_STAGES,
            ),
        ),
        sub(b"INDX", &indx(10, 0)),
        sub(b"QSDT", &[0]),
        // As "Before the Storm" lays its texts out: a bare entry, then
        // conditional ones, of which the second passes.
        sub(b"INDX", &indx(20, 0)),
        sub(b"QSDT", &[0]),
        sub(b"QSDT", &[0]),
        ctda(0, 1.0, 59, LATER_QUEST, 99),
        sub(b"CNAM", b"Not this.\0"),
        sub(b"QSDT", &[0]),
        ctda(0, 0.0, 59, LATER_QUEST, 99),
        sub(b"CNAM", b"This.\0"),
    ]
    .concat();
    let mut quests = record(b"QUST", 0, START_QUEST, &start);
    quests.extend(record(b"QUST", 0, LATER_QUEST, &later));
    quests.extend(record(b"QUST", 0, ONCE_QUEST, &once));
    f.extend(group(*b"QUST", 0, &quests));

    // One interior cell with persistent references.
    let p = PERSISTENT;
    let refs = [
        placed(
            b"REFR",
            MARKER,
            p,
            MARKER_BASE,
            [10.0, 20.0, 30.0],
            None,
            None,
        ),
        placed(
            b"REFR",
            LEVER,
            p | DISABLED,
            LEVER_BASE,
            [0.0; 3],
            None,
            Some(vmad(&[
                ("LeverScript", vec![("Power", P::Int(9))]),
                ("RefExtra", vec![]),
            ])),
        ),
        placed(
            b"REFR",
            CHILD,
            p,
            MARKER_BASE,
            [0.0; 3],
            Some((LEVER, 0)),
            None,
        ),
        placed(
            b"REFR",
            OPPOSITE_CHILD,
            p,
            MARKER_BASE,
            [0.0; 3],
            Some((LEVER, 1)),
            None,
        ),
        placed(b"ACHR", BOSS, p, BOSS_NPC, [100.0, 0.0, 0.0], None, None),
        // Removes the script its base object carries.
        placed(
            b"REFR",
            BARE_LEVER,
            p,
            LEVER_BASE,
            [0.0; 3],
            None,
            Some(vmad(&[("-LeverScript", vec![])])),
        ),
    ]
    .concat();
    let label = 0x900u32.to_le_bytes();
    let mut contents = record(b"CELL", 0, 0x900, &sub(b"EDID", &zstr("TestCell")));
    contents.extend(group(label, 6, &group(label, 8, &refs)));
    let subblock = group(0i32.to_le_bytes(), 3, &contents);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    f
}

pub fn world() -> Arc<World<'static>> {
    world_of(vec![("Test.esm", plugin())])
}

/// A world over several plugins, in this load order.
pub fn world_of(files: Vec<(&str, Vec<u8>)>) -> Arc<World<'static>> {
    let mut infos = Vec::new();
    let mut plugins = Vec::new();
    let names: Vec<String> = files.iter().map(|(n, _)| (*n).to_owned()).collect();
    for (name, data) in files {
        let bytes: &'static [u8] = Vec::leak(data);
        infos.push(PluginInfo::from_bytes(name, bytes).expect("info"));
        plugins.push(Plugin::from_bytes(bytes).expect("plugin"));
    }
    let (order, report) = LoadOrder::build(infos, &names);
    assert!(report.is_clean(), "{report:?}");
    Arc::new(World::build(order, plugins).expect("world"))
}

/// A light plugin (ESL flag) mastered on Test.esm: QUST `FE000800`
/// (raw `01000800`) whose script points at Test.esm's marker and at its
/// own alias 0.
pub fn light_plugin() -> Vec<u8> {
    let mut f = tes4(0x200, 0, &["Test.esm"], None);
    let q = [
        sub(b"EDID", &zstr("LightQuest")),
        sub(
            b"VMAD",
            &vmad(&[(
                "LightScript",
                vec![
                    ("Marker", P::Obj(MARKER, -1)),
                    ("Own", P::Obj(0x0100_0800, 0)),
                ],
            )]),
        ),
        sub(b"DNAM", &dnam(0)),
        alias(0, "Thing", b"ALFR", MARKER),
    ]
    .concat();
    f.extend(group(*b"QUST", 0, &record(b"QUST", 0, 0x0100_0800, &q)));
    f
}

// --------------------------------------------------------------- scripts

pub fn nat(ret: &str, params: &[(&str, &str)]) -> Func {
    Func::new(ret).params(params).native()
}

/// The nine parameters of `DisablePlayerControls` and its pair.
fn controls_call() -> Func {
    nat(
        "None",
        &[
            ("abMovement", "Bool"),
            ("abFighting", "Bool"),
            ("abCamSwitch", "Bool"),
            ("abLooking", "Bool"),
            ("abSneaking", "Bool"),
            ("abMenu", "Bool"),
            ("abActivate", "Bool"),
            ("abJournalTabs", "Bool"),
            ("aiDisablePOVType", "Int"),
        ],
    )
    .global()
}

fn story_event_native() -> Func {
    nat(
        "Bool",
        &[
            ("l", "Location"),
            ("a", "ObjectReference"),
            ("c", "ObjectReference"),
            ("i", "Int"),
            ("j", "Int"),
        ],
    )
}

pub fn trace(text: &str) -> String {
    format!("CallStatic Debug Trace ::NoneVar \"{text}\" 0")
}

pub fn event(code: &str) -> Func {
    Func::new("None")
        .locals(&[("::NoneVar", "None")])
        .code(code)
}

/// The engine scripts: declarations of the natives the runtime binds.
pub fn library() -> Vec<Script> {
    let b = ("b", "Bool");
    let i = ("i", "Int");
    let f = ("f", "Float");
    vec![
        Script::new("Form")
            .func("", "GetFormID", nat("Int", &[]))
            .func("", "GetGoldValue", nat("Int", &[]))
            .func("", "HasKeyword", nat("Bool", &[("k", "Keyword")]))
            .func("", "RegisterForUpdate", nat("None", &[f]))
            .func("", "RegisterForSingleUpdate", nat("None", &[f]))
            .func("", "UnregisterForUpdate", nat("None", &[]))
            .func("", "RegisterForUpdateGameTime", nat("None", &[f]))
            .func("", "RegisterForSingleUpdateGameTime", nat("None", &[f]))
            .func("", "UnregisterForUpdateGameTime", nat("None", &[]))
            .func("", "RegisterForSleep", nat("None", &[]))
            .func("", "UnregisterForSleep", nat("None", &[]))
            .func(
                "",
                "RegisterForAnimationEvent",
                nat("Bool", &[("r", "ObjectReference"), ("e", "String")]),
            )
            .func(
                "",
                "UnregisterForAnimationEvent",
                nat("None", &[("r", "ObjectReference"), ("e", "String")]),
            )
            .func(
                "",
                "RegisterForLOS",
                nat("None", &[("v", "Actor"), ("t", "ObjectReference")]),
            )
            .func(
                "",
                "RegisterForSingleLOSGain",
                nat("None", &[("v", "Actor"), ("t", "ObjectReference")]),
            )
            .func(
                "",
                "RegisterForSingleLOSLost",
                nat("None", &[("v", "Actor"), ("t", "ObjectReference")]),
            )
            .func(
                "",
                "UnregisterForLOS",
                nat("None", &[("v", "Actor"), ("t", "ObjectReference")]),
            )
            .func("", "RegisterForTrackedStatsEvent", nat("None", &[])),
        Script::new("Keyword")
            .extends("Form")
            .func("", "SendStoryEvent", story_event_native())
            .func("", "SendStoryEventAndWait", story_event_native()),
        Script::new("EffectShader")
            .extends("Form")
            .func("", "Play", nat("None", &[("o", "ObjectReference"), f]))
            .func("", "Stop", nat("None", &[("o", "ObjectReference")])),
        Script::new("VisualEffect")
            .extends("Form")
            .func(
                "",
                "Play",
                nat(
                    "None",
                    &[("o", "ObjectReference"), f, ("x", "ObjectReference")],
                ),
            )
            .func("", "Stop", nat("None", &[("o", "ObjectReference")])),
        Script::new("ImageSpaceModifier")
            .extends("Form")
            .func("", "Apply", nat("None", &[f]))
            .func("", "ApplyCrossFade", nat("None", &[f]))
            .func("", "PopTo", nat("None", &[("m", "ImageSpaceModifier"), f]))
            .func("", "Remove", nat("None", &[]))
            .func("", "RemoveCrossFade", nat("None", &[f]).global()),
        Script::new("Location")
            .extends("Form")
            .func("", "SetKeywordData", nat("None", &[("k", "Keyword"), f]))
            .func("", "GetKeywordData", nat("Float", &[("k", "Keyword")]))
            .func("", "IsChild", nat("Bool", &[("o", "Location")]))
            .func("", "SetCleared", nat("None", &[b]))
            .func("", "IsCleared", nat("Bool", &[]))
            .func(
                "",
                "GetRefTypeAliveCount",
                nat("Int", &[("t", "LocationRefType")]),
            ),
        Script::new("Faction")
            .extends("Form")
            .func(
                "",
                "SetAlly",
                nat("None", &[("o", "Faction"), b, ("c", "Bool")]),
            )
            .func(
                "",
                "SetEnemy",
                nat("None", &[("o", "Faction"), b, ("c", "Bool")]),
            )
            .func("", "GetReaction", nat("Int", &[("o", "Faction")]))
            .func("", "GetCrimeGold", nat("Int", &[]))
            .func("", "GetCrimeGoldViolent", nat("Int", &[]))
            .func("", "GetCrimeGoldNonViolent", nat("Int", &[]))
            .func("", "ModCrimeGold", nat("None", &[i, b]))
            .func("", "SetCrimeGold", nat("None", &[i]))
            .func("", "SetCrimeGoldViolent", nat("None", &[i]))
            .func("", "CanPayCrimeGold", nat("Bool", &[]))
            .func("", "PlayerPayCrimeGold", nat("None", &[b, ("c", "Bool")]))
            .func("", "SendPlayerToJail", nat("None", &[b, ("c", "Bool")]))
            .func("", "SendAssaultAlarm", nat("None", &[]))
            .func("", "GetInfamy", nat("Int", &[]))
            .func("", "GetInfamyViolent", nat("Int", &[]))
            .func("", "GetInfamyNonViolent", nat("Int", &[])),
        Script::new("Spell")
            .extends("Form")
            .func(
                "",
                "Cast",
                nat(
                    "None",
                    &[("s", "ObjectReference"), ("t", "ObjectReference")],
                ),
            )
            .func(
                "",
                "RemoteCast",
                nat(
                    "None",
                    &[
                        ("s", "ObjectReference"),
                        ("a", "Actor"),
                        ("t", "ObjectReference"),
                    ],
                ),
            )
            .func("", "IsHostile", nat("Bool", &[])),
        Script::new("Scroll").extends("Form").func(
            "",
            "Cast",
            nat(
                "None",
                &[("s", "ObjectReference"), ("t", "ObjectReference")],
            ),
        ),
        Script::new("MagicEffect").extends("Form"),
        Script::new("Shout").extends("Form"),
        Script::new("WordOfPower").extends("Form"),
        Script::new("ActiveMagicEffect")
            .func("", "RegisterForUpdate", nat("None", &[f]))
            .func("", "RegisterForSingleUpdate", nat("None", &[f]))
            .func("", "UnregisterForUpdate", nat("None", &[]))
            .func("", "RegisterForUpdateGameTime", nat("None", &[f]))
            .func("", "RegisterForSingleUpdateGameTime", nat("None", &[f]))
            .func("", "UnregisterForUpdateGameTime", nat("None", &[]))
            .func("", "Dispel", nat("None", &[]))
            .func(
                "",
                "RegisterForAnimationEvent",
                nat("Bool", &[("r", "ObjectReference"), ("e", "String")]),
            )
            .func("", "GetBaseObject", nat("MagicEffect", &[]))
            .func("", "GetTargetActor", nat("Actor", &[]))
            .func("", "GetCasterActor", nat("Actor", &[])),
        Script::new("Perk").extends("Form"),
        Script::new("Message")
            .extends("Form")
            .func("", "Show", nat("Int", &[("a", "Float"); 9]))
            .func(
                "",
                "ShowAsHelpMessage",
                nat("None", &[("e", "String"), f, ("g", "Float"), i]),
            )
            .func(
                "",
                "ResetHelpMessage",
                nat("None", &[("e", "String")]).global(),
            ),
        Script::new("Cell")
            .extends("Form")
            .func("", "IsInterior", nat("Bool", &[]))
            .func("", "Reset", nat("None", &[]))
            .func("", "SetPublic", nat("None", &[b]))
            .func("", "IsAttached", nat("Bool", &[])),
        Script::new("FormList")
            .extends("Form")
            .func("", "Find", nat("Int", &[("a", "Form")]))
            .func("", "AddForm", nat("None", &[("a", "Form")]))
            .func("", "GetSize", nat("Int", &[]))
            .func("", "GetAt", nat("Form", &[i]))
            .func("", "HasForm", nat("Bool", &[("a", "Form")])),
        Script::new("LeveledItem")
            .extends("Form")
            .func(
                "",
                "AddForm",
                nat("None", &[("a", "Form"), i, ("n", "Int")]),
            )
            .func("", "Revert", nat("None", &[])),
        Script::new("LeveledActor")
            .extends("Form")
            .func("", "AddForm", nat("None", &[("a", "Actor"), i]))
            .func("", "Revert", nat("None", &[])),
        Script::new("Topic")
            .extends("Form")
            .func("", "Add", nat("None", &[])),
        Script::new("TopicInfo")
            .extends("Form")
            .func("", "GetOwningQuest", nat("Quest", &[])),
        Script::new("ObjectReference")
            .func("", "TranslateTo", nat("None", &[f; 8]))
            .func("", "StopTranslation", nat("None", &[]))
            .func("", "MoveToNode", {
                nat("None", &[("t", "ObjectReference"), ("n", "String")])
            })
            .extends("Form")
            .func("", "InterruptCast", nat("None", &[]))
            .func("", "DamageObject", nat("None", &[("f", "Float")]))
            .func("", "GetCurrentDestructionStage", nat("Int", &[]))
            .func("", "SetActorCause", nat("None", &[("a", "Actor")]))
            .func("", "ClearDestruction", nat("None", &[]))
            .func("", "MoveToMyEditorLocation", nat("None", &[]))
            .func("", "ProcessTrapHit", {
                let f = ("f", "Float");
                let mut p = vec![("t", "ObjectReference")];
                p.extend([f; 8]);
                p.extend([("m", "Int"), f]);
                nat("None", &p)
            })
            .func("", "Reset", nat("None", &[("t", "ObjectReference")]))
            .func("", "GetDistance", nat("Float", &[("o", "ObjectReference")]))
            .func("", "GetWorldSpace", nat("WorldSpace", &[]))
            .func(
                "",
                "Say",
                nat("None", &[("t", "Topic"), ("a", "Actor"), ("h", "Bool")]),
            )
            .func("", "Enable", nat("None", &[b]))
            .func("", "Disable", nat("None", &[b]))
            .func("", "Delete", nat("None", &[]))
            .func("", "IsDisabled", nat("Bool", &[]))
            .func("", "Is3DLoaded", nat("Bool", &[]))
            .func(
                "",
                "TetherToHorse",
                nat("None", &[("h", "ObjectReference")]),
            )
            .func("", "SetMotionType", nat("None", &[("m", "Int"), b]))
            .func("", "AddToMap", nat("None", &[b]))
            .func("", "EnableFastTravel", nat("None", &[b]))
            .func("", "IsMapMarkerVisible", nat("Bool", &[]))
            .func("", "CanFastTravelToMarker", nat("Bool", &[]))
            .func(
                "",
                "MoveTo",
                nat(
                    "None",
                    &[
                        ("t", "ObjectReference"),
                        ("x", "Float"),
                        ("y", "Float"),
                        ("z", "Float"),
                        b,
                    ],
                ),
            )
            .func("", "GetPositionX", nat("Float", &[]))
            .func("", "GetPositionY", nat("Float", &[]))
            .func("", "GetPositionZ", nat("Float", &[]))
            .func(
                "",
                "SetPosition",
                nat("None", &[f, ("g", "Float"), ("h", "Float")]),
            )
            .func("", "GetAngleZ", nat("Float", &[]))
            .func(
                "",
                "SetAngle",
                nat("None", &[f, ("g", "Float"), ("h", "Float")]),
            )
            .func("", "GetBaseObject", nat("Form", &[]))
            .func("", "GetParentCell", nat("Form", &[]))
            .func("", "BlockActivation", nat("None", &[b]))
            .func("", "IsActivationBlocked", nat("Bool", &[]))
            .func("", "SetNoFavorAllowed", nat("None", &[b]))
            .func("", "IgnoreFriendlyHits", nat("None", &[b]))
            .func("", "GetEditorLocation", nat("Location", &[]))
            .func("", "GetCurrentLocation", nat("Location", &[]))
            .func(
                "",
                "GetLinkedRef",
                nat("ObjectReference", &[("k", "Keyword")]),
            )
            .func("", "Activate", nat("Bool", &[("a", "ObjectReference"), b]))
            .func("", "PlayAnimation", nat("Bool", &[("e", "String")]))
            .func(
                "",
                "AddDependentAnimatedObjectReference",
                nat("Bool", &[("o", "ObjectReference")]),
            )
            .func(
                "",
                "RemoveDependentAnimatedObjectReference",
                nat("Bool", &[("o", "ObjectReference")]),
            )
            .func(
                "",
                "PlayAnimationAndWait",
                nat("Bool", &[("e", "String"), ("w", "String")]),
            )
            .func("", "WaitForAnimationEvent", nat("Bool", &[("w", "String")]))
            .func("", "Lock", nat("None", &[b, ("c", "Bool")]))
            .func("", "IsLocked", nat("Bool", &[]))
            .func("", "SetLockLevel", nat("None", &[i]))
            .func("", "GetLockLevel", nat("Int", &[]))
            .func("", "GetOpenState", nat("Int", &[]))
            .func("", "SetOpen", nat("None", &[b]))
            .func("", "SetActorOwner", nat("None", &[("a", "ActorBase")]))
            .func("", "SetFactionOwner", nat("None", &[("f", "Faction")]))
            .func("", "GetActorOwner", nat("ActorBase", &[]))
            .func("", "GetFactionOwner", nat("Faction", &[]))
            .func("", "SetDestroyed", nat("None", &[b]))
            .func("", "ClearDestruction", nat("None", &[]))
            .func("", "AddInventoryEventFilter", nat("None", &[("a", "Form")]))
            .func("", "AddItem", nat("None", &[("a", "Form"), i, b]))
            .func(
                "",
                "RemoveItem",
                nat("None", &[("a", "Form"), i, b, ("o", "ObjectReference")]),
            )
            .func("", "GetItemCount", nat("Int", &[("a", "Form")]))
            .func(
                "",
                "RemoveAllItems",
                nat("None", &[("o", "ObjectReference"), b, ("c", "Bool")]),
            )
            .func(
                "",
                "DropObject",
                nat("ObjectReference", &[("a", "Form"), i]),
            )
            .func("", "IsInDialogueWithPlayer", nat("Bool", &[]))
            .func("", "GetNthLinkedRef", nat("ObjectReference", &[i]))
            .func(
                "",
                "PlaceActorAtMe",
                nat("Actor", &[("a", "ActorBase"), i, ("z", "EncounterZone")]),
            )
            .func(
                "",
                "PlaceAtMe",
                nat("ObjectReference", &[("a", "Form"), i, b, ("c", "Bool")]),
            )
            .func(
                "",
                "PushActorAway",
                nat("None", &[("a", "Actor"), ("k", "Float")]),
            )
            .func(
                "",
                "KnockAreaEffect",
                nat("None", &[("m", "Float"), ("r", "Float")]),
            ),
        Script::new("ActorBase")
            .extends("Form")
            .func("", "IsUnique", nat("Bool", &[]))
            .func("", "SetEssential", nat("None", &[b]))
            .func("", "SetProtected", nat("None", &[b]))
            .func("", "IsEssential", nat("Bool", &[]))
            .func("", "IsProtected", nat("Bool", &[]))
            .func("", "SetInvulnerable", nat("None", &[b]))
            .func("", "IsInvulnerable", nat("Bool", &[]))
            .func("", "GetDeadCount", nat("Int", &[])),
        Script::new("Idle").extends("Form"),
        Script::new("Actor")
            .extends("ObjectReference")
            .func("", "HasLOS", nat("Bool", &[("t", "ObjectReference")]))
            .func("", "PlayIdle", nat("Bool", &[("i", "Idle")]))
            .func("", "SetRestrained", nat("None", &[b]))
            .func("", "SetVehicle", nat("None", &[("v", "ObjectReference")]))
            .func(
                "",
                "EquipItem",
                nat("None", &[("a", "Form"), b, ("c", "Bool")]),
            )
            .func(
                "",
                "UnequipItem",
                nat("None", &[("a", "Form"), b, ("c", "Bool")]),
            )
            .func("", "IsEquipped", nat("Bool", &[("a", "Form")]))
            .func("", "GetEquippedWeapon", nat("Form", &[b]))
            .func("", "GetEquippedItemType", nat("Int", &[i]))
            .func("", "GetEquippedArmorInSlot", nat("Form", &[i]))
            .func("", "GetEquippedShield", nat("Form", &[]))
            .func("", "ShowBarterMenu", nat("None", &[]))
            .func("", "OpenInventory", nat("None", &[b]))
            .func("", "SetOutfit", nat("None", &[("o", "Outfit"), b]))
            .func("", "GetDialogueTarget", nat("Actor", &[]))
            .func("", "ResetHealthAndLimbs", nat("None", &[]))
            .func("", "SetRelationshipRank", nat("None", &[("a", "Actor"), i]))
            .func("", "SetPlayerTeammate", nat("None", &[b, b]))
            .func("", "SetDoingFavor", nat("None", &[b]))
            .func("", "IsDoingFavor", nat("Bool", &[]))
            .func("", "ModFactionRank", nat("None", &[("g", "Faction"), i]))
            .func("", "IsInDialogueWithPlayer", nat("Bool", &[]))
            .func("", "IsInFaction", nat("Bool", &[("a", "Faction")]))
            .func("", "GetFactionRank", nat("Int", &[("a", "Faction")]))
            .func("", "SetFactionRank", nat("None", &[("a", "Faction"), i]))
            .func("", "AddToFaction", nat("None", &[("a", "Faction")]))
            .func("", "RemoveFromFaction", nat("None", &[("a", "Faction")]))
            .func("", "IsDead", nat("Bool", &[]))
            .func("", "Kill", nat("None", &[("a", "Actor")]))
            .func("", "KillSilent", nat("None", &[("a", "Actor")]))
            // Not native: Actor.psc's body (unique bases lose their
            // essential flag, then Kill).
            .func(
                "",
                "KillEssential",
                Func::new("None")
                    .params(&[("akKiller", "Actor")])
                    .locals(&[
                        ("::NoneVar", "None"),
                        ("f", "Form"),
                        ("ab", "ActorBase"),
                        ("u", "Bool"),
                    ])
                    .code(
                        "CallMethod GetBaseObject self f\nCast ab f\n\
                         CallMethod IsUnique ab u\nJmpF u 2\n\
                         CallMethod SetEssential ab ::NoneVar false\n\
                         CallMethod Kill self ::NoneVar akKiller",
                    ),
            )
            .func("", "Resurrect", nat("None", &[]))
            .func("", "IsGhost", nat("Bool", &[]))
            .func("", "SetAlpha", nat("None", &[f, b]))
            .func("", "SetCriticalStage", nat("None", &[i]))
            .func("", "AttachAshPile", nat("None", &[("b", "Form")]))
            .func("", "SetGhost", nat("None", &[b]))
            .func("", "SetNotShowOnStealthMeter", nat("None", &[b]))
            .func("", "SetAllowFlying", nat("None", &[b]))
            .func(
                "",
                "SetForcedLandingMarker",
                nat("None", &[("m", "ObjectReference")]),
            )
            .func("", "GetForcedLandingMarker", nat("ObjectReference", &[]))
            .func("", "IsAllowedToFly", nat("Bool", &[]))
            .func("", "CanFlyHere", nat("Bool", &[]))
            .func("", "AllowPCDialogue", nat("None", &[b]))
            .func("", "StartDeferredKill", nat("None", &[]))
            .func("", "EndDeferredKill", nat("None", &[]))
            .func("", "IsInCombat", nat("Bool", &[]))
            .func("", "IsCommandedActor", nat("Bool", &[]))
            .func("", "DamageActorValue", nat("None", &[("s", "String"), f]))
            .func("", "SetCrimeFaction", nat("None", &[("a", "Faction")]))
            .func("", "GetLevel", nat("Int", &[]))
            .func("", "AddPerk", nat("None", &[("a", "Perk")]))
            .func("", "RemovePerk", nat("None", &[("a", "Perk")]))
            .func("", "HasPerk", nat("Bool", &[("a", "Perk")]))
            .func("", "IsSneaking", nat("Bool", &[]))
            .func("", "IsDetectedBy", nat("Bool", &[("a", "Actor")]))
            .func("", "IsGuard", nat("Bool", &[]))
            .func("", "GetBribeAmount", nat("Int", &[]))
            .func("", "WillIntimidateSucceed", nat("Bool", &[]))
            .func("", "SetBribed", nat("None", &[b]))
            .func("", "SetIntimidated", nat("None", &[b]))
            .func("", "IsBribed", nat("Bool", &[]))
            .func("", "IsIntimidated", nat("Bool", &[]))
            .func("", "GetCrimeFaction", nat("Faction", &[]))
            .func("", "IsTrespassing", nat("Bool", &[]))
            .func("", "SendAssaultAlarm", nat("None", &[]))
            .func("", "SendTrespassAlarm", nat("None", &[("a", "Actor")]))
            .func("", "SetPlayerResistingArrest", nat("None", &[]))
            .func("", "IsArrested", nat("Bool", &[]))
            .func("", "IsArrestingTarget", nat("Bool", &[]))
            .func("", "AddSpell", nat("Bool", &[("a", "Spell"), b]))
            .func("", "AddShout", nat("Bool", &[("a", "Shout")]))
            .func("", "RemoveShout", nat("Bool", &[("a", "Shout")]))
            .func("", "EquipShout", nat("None", &[("a", "Shout")]))
            .func("", "UnequipShout", nat("None", &[("a", "Shout")]))
            .func("", "GetEquippedShout", nat("Shout", &[]))
            .func("", "GetVoiceRecoveryTime", nat("Float", &[]))
            .func("", "SetVoiceRecoveryTime", nat("None", &[("t", "Float")]))
            .func("", "HasSpell", nat("Bool", &[("a", "Form")]))
            .func("", "RemoveSpell", nat("Bool", &[("a", "Spell")]))
            .func("", "DispelSpell", nat("Bool", &[("a", "Spell")]))
            .func("", "DispelAllSpells", nat("None", &[]))
            .func("", "HasMagicEffect", nat("Bool", &[("a", "MagicEffect")]))
            .func(
                "",
                "HasMagicEffectWithKeyword",
                nat("Bool", &[("a", "Keyword")]),
            )
            .func(
                "",
                "DoCombatSpellApply",
                nat("None", &[("a", "Spell"), ("t", "ObjectReference")]),
            )
            .func("", "EquipSpell", nat("None", &[("a", "Spell"), i]))
            .func("", "UnequipSpell", nat("None", &[("a", "Spell"), i]))
            .func("", "GetEquippedSpell", nat("Spell", &[i]))
            .func("", "GetRelationshipRank", nat("Int", &[("a", "Actor")]))
            .func("", "GetCurrentPackage", nat("Package", &[]))
            .func("", "EvaluatePackage", nat("None", &[]))
            .func(
                "",
                "GetActorValuePercentage",
                nat("Float", &[("s", "String")]),
            )
            .func("", "GetActorValue", nat("Float", &[("s", "String")]))
            .func("", "GetBaseActorValue", nat("Float", &[("s", "String")]))
            .func("", "SetActorValue", nat("None", &[("s", "String"), f]))
            .func("", "ModActorValue", nat("None", &[("s", "String"), f]))
            .func("", "ForceActorValue", nat("None", &[("s", "String"), f]))
            .func("", "RestoreActorValue", nat("None", &[("s", "String"), f]))
            .func("", "IsBleedingOut", nat("Bool", &[]))
            .func("", "IsEssential", nat("Bool", &[]))
            .func("", "SetNoBleedoutRecovery", nat("None", &[b]))
            .func("", "GetNoBleedoutRecovery", nat("Bool", &[]))
            .func("", "GetCombatState", nat("Int", &[]))
            .func("", "GetCombatTarget", nat("Actor", &[]))
            .func("", "StartCombat", nat("None", &[("a", "Actor")]))
            .func("", "StopCombat", nat("None", &[])),
        Script::new("Quest")
            .extends("Form")
            .func("", "CompleteQuest", nat("None", &[]))
            .func("", "GetCurrentStageID", nat("Int", &[]))
            .func("", "SetCurrentStageID", nat("Bool", &[i]))
            .func("", "IsStageDone", nat("Bool", &[i]))
            .func(
                "",
                "SetObjectiveDisplayed",
                nat("None", &[i, b, ("c", "Bool")]),
            )
            .func("", "SetObjectiveCompleted", nat("None", &[i, b]))
            .func("", "SetObjectiveFailed", nat("None", &[i, b]))
            .func("", "IsObjectiveDisplayed", nat("Bool", &[i]))
            .func("", "IsObjectiveCompleted", nat("Bool", &[i]))
            .func("", "IsObjectiveFailed", nat("Bool", &[i]))
            .func("", "IsRunning", nat("Bool", &[]))
            .func("", "IsCompleted", nat("Bool", &[]))
            .func("", "Start", nat("Bool", &[]))
            .func("", "Stop", nat("None", &[]))
            .func("", "GetAlias", nat("Alias", &[i]))
            .func("", "Reset", nat("None", &[]))
            .func("", "IsActive", nat("Bool", &[]))
            .func("", "SetActive", nat("Bool", &[b]))
            .func("", "IsStopped", nat("Bool", &[]))
            .func("", "IsStopping", nat("Bool", &[]))
            .func("", "CompleteAllObjectives", nat("None", &[]))
            .func("", "FailAllObjectives", nat("None", &[]))
            .func(
                "",
                "UpdateCurrentInstanceGlobal",
                nat("Bool", &[("g", "GlobalVariable")]),
            )
            .func(
                "",
                "SetStage",
                Func::new("Bool")
                    .params(&[("s", "Int")])
                    .locals(&[("r", "Bool")])
                    .code("CallMethod SetCurrentStageID self r s\nReturn r"),
            ),
        Script::new("Alias")
            .func("", "GetOwningQuest", nat("Quest", &[]))
            .func("", "GetName", nat("String", &[]))
            .func("", "GetID", nat("Int", &[]))
            .func("", "RegisterForSingleUpdate", nat("None", &[f])),
        Script::new("ReferenceAlias")
            .extends("Alias")
            .func("", "GetReference", nat("ObjectReference", &[]))
            .func("", "ForceRefTo", nat("None", &[("r", "ObjectReference")]))
            .func("", "Clear", nat("None", &[]))
            .func("", "AddInventoryEventFilter", nat("None", &[("a", "Form")])),
        Script::new("GlobalVariable")
            .extends("Form")
            .func("", "GetValue", nat("Float", &[]))
            .func("", "SetValue", nat("None", &[f])),
        Script::new("Game")
            .func("", "GetPlayer", nat("Actor", &[]).global())
            .func("", "DisablePlayerControls", controls_call())
            .func(
                "",
                "ShakeCamera",
                nat(
                    "None",
                    &[("s", "ObjectReference"), ("a", "Float"), ("d", "Float")],
                )
                .global(),
            )
            .func("", "RequestSave", nat("None", &[]).global())
            .func("", "RequestAutoSave", nat("None", &[]).global())
            .func("", "UsingGamepad", nat("Bool", &[]).global())
            .func("", "EnablePlayerControls", controls_call())
            .func("", "IsMovementControlsEnabled", nat("Bool", &[]).global())
            .func("", "IsFightingControlsEnabled", nat("Bool", &[]).global())
            .func("", "IsCamSwitchControlsEnabled", nat("Bool", &[]).global())
            .func("", "IsLookingControlsEnabled", nat("Bool", &[]).global())
            .func("", "IsSneakingControlsEnabled", nat("Bool", &[]).global())
            .func("", "IsMenuControlsEnabled", nat("Bool", &[]).global())
            .func("", "IsActivateControlsEnabled", nat("Bool", &[]).global())
            .func("", "IsJournalControlsEnabled", nat("Bool", &[]).global())
            .func(
                "",
                "SetInChargen",
                nat("None", &[b, ("c", "Bool"), ("d", "Bool")]).global(),
            )
            .func("", "ShowFirstPersonGeometry", nat("None", &[b]).global())
            .func("", "SetSittingRotation", nat("None", &[f]).global())
            .func("", "SetHudCartMode", nat("None", &[b]).global())
            .func("", "ForceFirstPerson", nat("None", &[]).global())
            .func("", "ForceThirdPerson", nat("None", &[]).global())
            .func("", "SetPlayerAIDriven", nat("None", &[b]).global())
            .func(
                "",
                "FadeOutGame",
                nat("None", &[b, ("c", "Bool"), f, ("g", "Float")]).global(),
            )
            .func("", "EnableFastTravel", nat("None", &[b]).global())
            .func("", "IsFastTravelEnabled", nat("Bool", &[]).global())
            .func(
                "",
                "FastTravel",
                nat("None", &[("akDestination", "ObjectReference")]).global(),
            )
            .func(
                "",
                "TeachWord",
                nat("None", &[("w", "WordOfPower")]).global(),
            )
            .func(
                "",
                "UnlockWord",
                nat("None", &[("w", "WordOfPower")]).global(),
            )
            .func(
                "",
                "IsWordUnlocked",
                nat("Bool", &[("w", "WordOfPower")]).global(),
            )
            .func("", "GetForm", nat("Form", &[i]).global())
            .func(
                "",
                "ShowTrainingMenu",
                nat("None", &[("a", "Actor")]).global(),
            )
            .func("", "QueryStat", nat("Int", &[("s", "String")]).global())
            .func(
                "",
                "IncrementStat",
                nat("None", &[("s", "String"), i]).global(),
            ),
        Script::new("Debug")
            .func(
                "",
                "SendAnimationEvent",
                nat("None", &[("r", "ObjectReference"), ("e", "String")]).global(),
            )
            .func("", "Trace", nat("None", &[("s", "String"), i]).global())
            .func("", "Notification", nat("None", &[("s", "String")]).global())
            .func("", "MessageBox", nat("None", &[("s", "String")]).global())
            .func("", "OpenUserLog", nat("Bool", &[("s", "String")]).global())
            .func("", "CloseUserLog", nat("None", &[("s", "String")]).global())
            .func(
                "",
                "TraceUser",
                nat("Bool", &[("l", "String"), ("s", "String"), i]).global(),
            ),
        Script::new("Math")
            .func("", "abs", nat("Float", &[f]).global())
            .func("", "Floor", nat("Int", &[f]).global())
            .func("", "sqrt", nat("Float", &[f]).global())
            .func("", "cos", nat("Float", &[f]).global())
            .func("", "sin", nat("Float", &[f]).global())
            .func("", "pow", nat("Float", &[f, ("g", "Float")]).global()),
        Script::new("Utility")
            .func("", "GetCurrentGameTime", nat("Float", &[]).global())
            .func("", "GetCurrentRealTime", nat("Float", &[]).global())
            .func("", "Unbound", nat("None", &[]).global())
            .func("", "Wait", nat("None", &[("s", "Float")]).global())
            .func("", "WaitGameTime", nat("None", &[("h", "Float")]).global()),
        Script::new("Weapon").extends("Form").func(
            "",
            "Fire",
            nat("None", &[("s", "ObjectReference"), ("a", "Ammo")]),
        ),
        Script::new("Ammo").extends("Form"),
        Script::new("Sound")
            .extends("Form")
            .func("", "Play", nat("Int", &[("s", "ObjectReference")]))
            .func("", "PlayAndWait", nat("Bool", &[("s", "ObjectReference")]))
            .func("", "StopInstance", nat("None", &[i]).global())
            .func("", "SetInstanceVolume", nat("None", &[i, f]).global()),
        Script::new("MusicType")
            .extends("Form")
            .func("", "Add", nat("None", &[]))
            .func("", "Remove", nat("None", &[])),
        Script::new("SoundCategory")
            .extends("Form")
            .func("", "Mute", nat("None", &[]))
            .func("", "UnMute", nat("None", &[]))
            .func("", "Pause", nat("None", &[]))
            .func("", "UnPause", nat("None", &[]))
            .func("", "SetVolume", nat("None", &[f]))
            .func("", "SetFrequency", nat("None", &[f])),
        Script::new("Weather")
            .extends("Form")
            .func("", "SetActive", nat("None", &[b, ("a", "Bool")]))
            .func("", "ForceActive", nat("None", &[b]))
            .func("", "GetClassification", nat("Int", &[]))
            .func("", "ReleaseOverride", nat("None", &[]).global())
            .func("", "GetCurrentWeather", nat("Weather", &[]).global())
            .func("", "GetOutgoingWeather", nat("Weather", &[]).global())
            .func(
                "",
                "GetCurrentWeatherTransition",
                nat("Float", &[]).global(),
            )
            .func("", "GetSkyMode", nat("Int", &[]).global())
            .func("", "FindWeather", nat("Weather", &[i]).global()),
    ]
}

/// A script with a function-backed `TriggerType` whose setter traces
/// `<name> set <v>` and stores `v + offset`, and whose `OnInit` traces the
/// stored value.
fn setter_script(name: &str, offset: i32) -> Script {
    Script::new(name)
        .extends("ObjectReference")
        .var("::stored", "Int", "0")
        .prop(
            "TriggerType",
            "Int",
            None,
            Some(
                Func::new("None")
                    .params(&[("v", "Int")])
                    .locals(&[("::NoneVar", "None"), ("s", "String")])
                    .code(&format!(
                        "Cast s v\nStrCat s \"{name} set \" s\n\
                         CallStatic Debug Trace ::NoneVar s 0\nIAdd ::stored v {offset}"
                    )),
            ),
        )
        .func(
            "",
            "OnInit",
            Func::new("None")
                .locals(&[("::NoneVar", "None"), ("s", "String")])
                .code(&format!(
                    "Cast s ::stored\nStrCat s \"{name} init \" s\n\
                     CallStatic Debug Trace ::NoneVar s 0"
                )),
        )
}

/// An animation event handler tracing `<what> <source id> <event>`.
fn anim_trace(what: &str) -> Func {
    Func::new("None")
        .params(&[("akSource", "ObjectReference"), ("asEventName", "String")])
        .locals(&[("::NoneVar", "None"), ("id", "Int"), ("s", "String")])
        .code(&format!(
            "CallMethod GetFormID akSource id\nCast s id\nStrCat s \"{what} \" s\n\
             StrCat s s \" \"\nStrCat s s asEventName\nCallStatic Debug Trace ::NoneVar s 0"
        ))
}

/// The game's scripts for the fixture plugin.
pub fn game_scripts() -> Vec<Script> {
    vec![
        Script::new("QF_StartQuest")
            .extends("Quest")
            .var("::Marker_var", "ObjectReference", "none")
            .var("::Glob_var", "GlobalVariable", "none")
            .auto_prop("Marker", "ObjectReference", "::Marker_var")
            .auto_prop("Glob", "GlobalVariable", "::Glob_var")
            .var("::Lever_var", "LeverScript", "none")
            .auto_prop("Lever", "LeverScript", "::Lever_var")
            .func("", "OnInit", event(&trace("quest init")))
            .func(
                "",
                "Fragment_0",
                event(&format!(
                    "{}\nCallMethod SetObjectiveDisplayed self ::NoneVar 10 true false\n\
                     CallMethod Disable ::Marker_var ::NoneVar false",
                    trace("stage 0")
                )),
            )
            .func(
                "",
                "Fragment_10",
                event(&format!(
                    "{}\nCallMethod SetValue ::Glob_var ::NoneVar 3.0",
                    trace("stage 10")
                )),
            )
            .func("", "Fragment_20", event(&trace("stage 20"))),
        Script::new("MarkerAlias").extends("ReferenceAlias").func(
            "",
            "OnInit",
            Func::new("None")
                .locals(&[
                    ("::NoneVar", "None"),
                    ("r", "ObjectReference"),
                    ("id", "Int"),
                    ("s", "String"),
                ])
                .code(
                    "CallMethod GetReference self r\nCallMethod GetFormID r id\nCast s id\n\
                     StrCat s \"alias init \" s\nCallStatic Debug Trace ::NoneVar s 0",
                ),
        ),
        Script::new("QF_Fills")
            .extends("Quest")
            .var("::Ready_var", "Int", "0")
            .auto_prop("Ready", "Int", "::Ready_var")
            .func("", "Fragment_0", event(&trace("fills entry 0")))
            .func("", "Fragment_1", event(&trace("fills entry 1"))),
        Script::new("LaterScript")
            .extends("Quest")
            .var("::Mine_var", "Int", "0")
            .auto_prop("Mine", "Int", "::Mine_var")
            .func("", "OnInit", event(&trace("later init")))
            .func("", "Fragment_5", event(&trace("later stage 5")))
            .func(
                "",
                "StartSelf",
                Func::new("None")
                    .locals(&[("b", "Bool")])
                    .code("CallMethod Start self b\nIAdd ::Mine_var ::Mine_var 5"),
            ),
        Script::new("Starter")
            .func(
                "",
                "Story",
                Func::new("None")
                    .params(&[
                        ("kw", "Keyword"),
                        ("ref", "ObjectReference"),
                        ("q", "LaterScript"),
                    ])
                    .locals(&[("b", "Bool")])
                    .code(
                        "CallMethod SendStoryEventAndWait kw b None ref None 0 0\nPropSet Mine q 5",
                    )
                    .global(),
            )
            .func(
                "",
                "Go",
                Func::new("None")
                    .params(&[("q", "LaterScript")])
                    .locals(&[("::NoneVar", "None"), ("b", "Bool")])
                    .code("CallMethod Start q b\nPropSet Mine q 5")
                    .global(),
            )
            .func(
                "",
                "Stage",
                Func::new("None")
                    .params(&[("q", "LaterScript")])
                    .locals(&[("::NoneVar", "None"), ("b", "Bool")])
                    .code("CallMethod SetStage q b 5\nCast ::NoneVar b\nPropSet Mine q 5")
                    .global(),
            ),
        Script::new("LeverScript")
            .extends("ObjectReference")
            .func(
                "",
                "OnGainLOS",
                event(&trace("gain")).params(&[("v", "Actor"), ("t", "ObjectReference")]),
            )
            .func(
                "",
                "OnLostLOS",
                event(&trace("lost")).params(&[("v", "Actor"), ("t", "ObjectReference")]),
            )
            .func("", "OnAnimationEvent", anim_trace("anim"))
            .func(
                "",
                "OnAnimationEventUnregistered",
                anim_trace("unregistered"),
            )
            .func("", "OnUpdate", event(&trace("lever update")))
            .func("", "OnUpdateGameTime", event(&trace("lever game time")))
            .func(
                "",
                "OnSleepStart",
                event(&trace("sleep start")).params(&[("s", "Float"), ("e", "Float")]),
            )
            .func(
                "",
                "OnSleepStop",
                event(&trace("sleep stop")).params(&[("i", "Bool")]),
            )
            .var("::Power_var", "Int", "0")
            .auto_prop("Power", "Int", "::Power_var")
            .func(
                "",
                "OnInit",
                Func::new("None")
                    .locals(&[("::NoneVar", "None"), ("s", "String")])
                    .code(
                        "Cast s ::Power_var\nStrCat s \"lever \" s\n\
                         CallStatic Debug Trace ::NoneVar s 0",
                    ),
            ),
        Script::new("RefExtra")
            .extends("ObjectReference")
            .func("", "OnInit", event(&trace("ref extra")))
            .func("", "OnUpdate", event(&trace("extra update"))),
        Script::new("WatchScript").extends("ObjectReference").func(
            "",
            "OnActivate",
            Func::new("None")
                .params(&[("a", "ObjectReference")])
                .locals(&[("::NoneVar", "None"), ("id", "Int"), ("s", "String")])
                .code(
                    "CallMethod GetFormID a id\nCast s id\nStrCat s \"activated by \" s\n\
                     CallStatic Debug Trace ::NoneVar s 0",
                ),
        ),
        setter_script("SetterScript", 0),
        setter_script("SetterScriptB", 100),
        Script::new("Spammer").func(
            "",
            "Spam",
            Func::new("None")
                .params(&[("n", "Int")])
                .locals(&[("::NoneVar", "None"), ("i", "Int"), ("b", "Bool")])
                .code(
                    "Assign i 0\nCmpLt b i n\nJmpF b 4\n\
                     CallStatic Debug Trace ::NoneVar \"x\" 0\nIAdd i i 1\nJmp -4",
                )
                .global(),
        ),
        Script::new("Caller").func(
            "",
            "CallUnbound",
            Func::new("None")
                .locals(&[("::NoneVar", "None")])
                .code("CallStatic Utility Unbound ::NoneVar")
                .global(),
        ),
    ]
}

pub fn runtime() -> (Runtime, MemoryLog) {
    runtime_over(world())
}

pub fn runtime_over(world: Arc<World<'static>>) -> (Runtime, MemoryLog) {
    let mut src = MemorySource::default();
    for s in library().iter().chain(game_scripts().iter()) {
        src.insert(s.name(), s.build());
    }
    let log = MemoryLog::default();
    (Runtime::new(world, src, log.clone()), log)
}

/// Runs `obj.name(args)` to completion and returns the result.
pub fn call(rt: &mut Runtime, obj: sky_papyrus::ObjRef, name: &str, args: Vec<Value>) -> Value {
    let id = rt.vm_mut().call_method(obj, name, args);
    rt.run_ops(1_000_000);
    rt.vm_mut().take_result(id).expect("finished")
}

pub fn call_static(rt: &mut Runtime, class: &str, name: &str, args: Vec<Value>) -> Value {
    let id = rt.vm_mut().call_static(class, name, args).expect("link");
    rt.run_ops(1_000_000);
    rt.vm_mut().take_result(id).expect("finished")
}
