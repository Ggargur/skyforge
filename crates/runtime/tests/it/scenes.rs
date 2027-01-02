//! Scenes over a synthetic plugin: started with their quest or by script,
//! two actors talking, timers, a phase skipped on its start conditions,
//! a phase held back by the completion fragment before it, fragments and
//! events, a save in the middle of one.
use crate::common;

use std::time::Duration;

use common::*;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::testutil::{Func, Script};
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_runtime::{Runtime, ScriptedSay, form_handle};

const VOICE: u32 = 0x0100_0810;
const NPC_A: u32 = 0x0100_0820;
const NPC_B: u32 = 0x0100_0821;
const A: u32 = 0x0100_0A20;
const B: u32 = 0x0100_0A21;
/// Not started with the game; its scenes begin with it.
const Q_SCENES: u32 = 0x0100_0D20;
/// The quest of the scene that gates a phase on a stage.
const Q_GATE: u32 = 0x0100_0D21;
const S_TALK: u32 = 0x0100_0E00;
const S_GATED: u32 = 0x0100_0E01;
const S_LATER: u32 = 0x0100_0E02;
/// Flagged "Show All Text" only; its first speaker talks to the second
/// and faces it.
const S_STAGED: u32 = 0x0100_0E03;
/// Phase 0 has a completion fragment, phase 1 asks for stage 20, phase 2
/// says a line.
const S_AFTER: u32 = 0x0100_0E04;
/// A quest with a script variable, a scene whose phase waits for it and
/// one that starts only when it is set.
const Q_VARS: u32 = 0x0100_0D22;
const S_WAITS: u32 = 0x0100_0E05;
const S_READY: u32 = 0x0100_0E06;
const GET_VM_QUEST_VARIABLE: u16 = 629;
/// A phase that ends once its first action is complete, its second still
/// running, one that asks for an action the scene does not have, one that
/// asks for that and its own, and one only for while the first is not
/// complete.
const S_FIRST: u32 = 0x0100_0E07;
const IS_SCENE_ACTION_COMPLETE: u16 = 550;
/// Repeats until its quest's variable is set; its one phase ends at once.
const S_AGAIN: u32 = 0x0100_0E08;
/// Begins with `Q_VARS` while `::go_var` is 0.
const S_BEGINS: u32 = 0x0100_0E09;
/// The quest of the scenes about who has an actor.
const Q_CAST: u32 = 0x0100_0D23;
/// With `A`: waits out its combat, and keeps it from being activated.
const S_KEEPS: u32 = 0x0100_0E0A;
/// With `A`, who is "Optional" in the second.
const S_WANTS: u32 = 0x0100_0E0B;
const S_SPARE: u32 = 0x0100_0E0C;
/// With `A`: repeats, and ends at its death or its combat.
const S_ROUND: u32 = 0x0100_0E0F;
/// One package action for `A`, of `Q_CAST`.
const S_PACK: u32 = 0x0100_0E10;
const PACKAGE: u32 = 0x0100_0F00;
/// Another package action for `A`, in a scene of its own.
const S_PACK_2: u32 = 0x0100_0E11;
const PACKAGE_2: u32 = 0x0100_0F01;
/// [`S_PACK`] with a long timer, so it plays on.
const S_PACK_ON: u32 = 0x0100_0E12;
const T_A: u32 = 0x0100_1100;
const T_B: u32 = 0x0100_1101;
const T_HIT: u32 = 0x0100_1102;
const I_A: u32 = 0x0100_1200;
const I_B: u32 = 0x0100_1201;

/// A line to say once, and the scene of it.
const T_ONCE: u32 = 0x0100_1103;
const I_ONCE: u32 = 0x0100_1203;
const S_ONCE: u32 = 0x0100_0E13;

const EQ: u8 = 0;
const GET_STAGE_DONE: u16 = 59;

fn own(local: u32) -> GlobalFormId {
    GlobalFormId::new(1, local & 0xFF_FFFF)
}

fn u32b(x: u32) -> Vec<u8> {
    x.to_le_bytes().to_vec()
}

fn w(s: &str) -> Vec<u8> {
    let mut v = (s.len() as u16).to_le_bytes().to_vec();
    v.extend(s.as_bytes());
    v
}

fn topic(id: u32, edid: &str, quest: u32, info: u32, line: &str) -> Vec<u8> {
    // Say Once is a response flag.
    let flags: u8 = if info == I_ONCE { 4 } else { 0 };
    let b = [
        sub(b"EDID", &zstr(edid)),
        sub(b"PNAM", &50.0f32.to_le_bytes()),
        sub(b"QNAM", &u32b(quest)),
        // Category scene.
        sub(b"DATA", &[0, 2, 0, 0]),
        sub(b"SNAM", b"SCEN"),
        sub(b"TIFC", &u32b(1)),
    ]
    .concat();
    let mut t = vec![0u8; 24];
    t[12] = 1;
    let i = [
        sub(b"ENAM", &[flags, 0, 0, 0]),
        sub(b"TRDT", &t),
        sub(b"NAM1", &zstr(line)),
    ]
    .concat();
    let mut out = record(b"DIAL", 0, id, &b);
    out.extend(group(id.to_le_bytes(), 7, &record(b"INFO", 0, info, &i)));
    out
}

/// A line of the combat's topics (a bark), by subtype.
fn bark_topic(id: u32, subtype: &[u8; 4], quest: u32, line: &str) -> Vec<u8> {
    let b = [
        sub(b"EDID", &zstr(&format!("Bark{id:X}"))),
        sub(b"PNAM", &50.0f32.to_le_bytes()),
        sub(b"QNAM", &u32b(quest)),
        sub(b"DATA", &[0, 7, 0, 0]),
        sub(b"SNAM", subtype),
        sub(b"TIFC", &u32b(1)),
    ]
    .concat();
    let mut t = vec![0u8; 24];
    t[12] = 1;
    let i = [
        sub(b"ENAM", &[0, 0, 0, 0]),
        sub(b"TRDT", &t),
        sub(b"NAM1", &zstr(line)),
    ]
    .concat();
    let mut out = record(b"DIAL", 0, id, &b);
    out.extend(group(
        id.to_le_bytes(),
        7,
        &record(b"INFO", 0, id + 0x1000, &i),
    ));
    out
}

fn quest(id: u32, edid: &str, aliases: &[Vec<u8>]) -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr(edid));
    b.extend(sub(b"DNAM", &dnam(0)));
    b.extend(sub(b"NEXT", &[]));
    for a in aliases {
        b.extend(a.clone());
    }
    // Stage 30 of the scenes' quest is its shut-down stage.
    for stage in [10u16, 20, 30] {
        let mut i = stage.to_le_bytes().to_vec();
        i.extend([if stage == 30 && id == Q_SCENES { 4 } else { 0 }, 0]);
        b.extend(sub(b"INDX", &i));
    }
    record(b"QUST", 0, id, &b)
}

/// One action: dialogue (0), package (1) or timer (2).
struct Act {
    kind: u16,
    alias: u32,
    start: u32,
    end: u32,
    topic: u32,
    seconds: f32,
    /// `HTID`: the alias spoken to.
    target: u32,
    /// The action's `FNAM`.
    flags: u32,
}

const NO_TARGET: u32 = 0xFFFF_FFFF;

fn say(alias: u32, phase: u32, topic: u32) -> Act {
    Act {
        kind: 0,
        alias,
        start: phase,
        end: phase,
        topic,
        seconds: 0.0,
        target: NO_TARGET,
        flags: 0,
    }
}

/// A line to the alias `target`, turning to face it when `face`.
fn say_to(alias: u32, phase: u32, topic: u32, target: u32, face: bool) -> Act {
    Act {
        target,
        flags: if face { 0x8000 } else { 0 },
        ..say(alias, phase, topic)
    }
}

fn timer(phase: u32, seconds: f32) -> Act {
    Act {
        kind: 2,
        alias: 0,
        start: phase,
        end: phase,
        topic: 0,
        seconds,
        target: NO_TARGET,
        flags: 0,
    }
}

/// The `VMAD` of a scene with a begin and an end fragment and a fragment
/// at the start of phase 1.
fn talk_fragments() -> Vec<u8> {
    let mut d = scene_vmad(3);
    for f in ["Fragment_0", "Fragment_1"] {
        d.push(0);
        d.extend(w("SF_Scene"));
        d.extend(w(f));
    }
    d.extend(1u16.to_le_bytes());
    d.extend([1, 1, 0, 0, 0, 0]);
    d.extend(w("SF_Scene"));
    d.extend(w("Fragment_2"));
    d
}

/// The `VMAD` of a scene with a fragment at the completion of phase 0.
fn completion_fragment() -> Vec<u8> {
    let mut d = scene_vmad(0);
    d.extend(1u16.to_le_bytes());
    d.extend([2, 0, 0, 0, 0, 0]);
    d.extend(w("SF_Scene"));
    d.extend(w("Fragment_3"));
    d
}

/// The start of a scene's `VMAD`, up to its fragment list; `flags` says
/// whether the begin (1) and end (2) fragments follow.
fn scene_vmad(flags: u8) -> Vec<u8> {
    let mut d = vmad(&[("SF_Scene", vec![])]);
    d.push(2);
    d.push(flags);
    d.extend(w("SF_Scene"));
    d
}

/// A scene of `phases` (each with its start and completion conditions).
/// The start and completion conditions of a phase.
type Phase = (Vec<Vec<u8>>, Vec<Vec<u8>>);

#[allow(clippy::too_many_arguments)]
fn scene(
    id: u32,
    quest: u32,
    flags: u32,
    phases: &[Phase],
    actors: &[u32],
    actions: &[Act],
    fragments: Option<Vec<u8>>,
    conditions: &[Vec<u8>],
) -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr("TestScene"));
    if let Some(d) = fragments {
        b.extend(sub(b"VMAD", &d));
    }
    b.extend(sub(b"FNAM", &u32b(flags)));
    for (start, done) in phases {
        b.extend(sub(b"HNAM", &[]));
        b.extend(sub(b"NAM0", &zstr("")));
        for c in start {
            b.extend(c.clone());
        }
        b.extend(sub(b"NEXT", &[]));
        for c in done {
            b.extend(c.clone());
        }
        b.extend(sub(b"NEXT", &[]));
        b.extend(sub(b"WNAM", &u32b(200)));
        b.extend(sub(b"HNAM", &[]));
    }
    for a in actors {
        b.extend(sub(b"ALID", &u32b(*a)));
        b.extend(sub(b"LNAM", &u32b(0)));
        b.extend(sub(b"DNAM", &u32b(0)));
    }
    for (n, a) in actions.iter().enumerate() {
        b.extend(sub(b"ANAM", &a.kind.to_le_bytes()));
        b.extend(sub(b"NAM0", &zstr("")));
        b.extend(sub(b"ALID", &u32b(a.alias)));
        b.extend(sub(b"INAM", &u32b(n as u32 + 1)));
        b.extend(sub(b"SNAM", &u32b(a.start)));
        b.extend(sub(b"ENAM", &u32b(a.end)));
        if a.flags != 0 {
            b.extend(sub(b"FNAM", &u32b(a.flags)));
        }
        match a.kind {
            1 => b.extend(sub(b"PNAM", &u32b(a.topic))),
            0 => {
                b.extend(sub(b"DATA", &u32b(a.topic)));
                b.extend(sub(b"HTID", &u32b(a.target)));
            }
            2 => b.extend(sub(b"SNAM", &a.seconds.to_le_bytes())),
            _ => {}
        }
        b.extend(sub(b"ANAM", &[]));
    }
    b.extend(sub(b"PNAM", &u32b(quest)));
    b.extend(sub(b"INAM", &u32b(actions.len() as u32)));
    for c in conditions {
        b.extend(c.clone());
    }
    record(b"SCEN", 0, id, &b)
}

/// `GetVMQuestVariable(Q_VARS, ::go_var) == 1`.
fn go_is_set() -> Vec<u8> {
    let mut c = ctda(EQ, 1.0, GET_VM_QUEST_VARIABLE, Q_VARS, 0);
    c.extend(sub(b"CIS2", &zstr("::go_var")));
    c
}

/// A scene of one actor (`LNAM`, `DNAM`) and a long timer.
fn cast_scene(id: u32, flags: u32, alias: u32, lnam: u32, dnam: u32) -> Vec<u8> {
    let b = [
        sub(b"EDID", &zstr("CastScene")),
        sub(b"FNAM", &u32b(flags)),
        sub(b"ALID", &u32b(alias)),
        sub(b"LNAM", &u32b(lnam)),
        sub(b"DNAM", &u32b(dnam)),
        sub(b"ANAM", &2u16.to_le_bytes()),
        sub(b"ALID", &u32b(0)),
        sub(b"INAM", &u32b(1)),
        sub(b"SNAM", &u32b(0)),
        sub(b"ENAM", &u32b(0)),
        sub(b"SNAM", &100f32.to_le_bytes()),
        sub(b"ANAM", &[]),
        sub(b"PNAM", &u32b(Q_CAST)),
    ]
    .concat();
    record(b"SCEN", 0, id, &b)
}

fn scene_plugin() -> Vec<u8> {
    let mut f = tes4(0, 0, &["Test.esm"], None);
    f.extend(group(
        *b"VTYP",
        0,
        &record(b"VTYP", 0, VOICE, &sub(b"EDID", &zstr("FemaleNord"))),
    ));
    let npc = |id, name: &str| {
        record(
            b"NPC_",
            0,
            id,
            &[sub(b"EDID", &zstr(name)), sub(b"VTCK", &u32b(VOICE))].concat(),
        )
    };
    let mut npcs = npc(NPC_A, "Alva");
    npcs.extend(npc(NPC_B, "Borg"));
    f.extend(group(*b"NPC_", 0, &npcs));

    let mut quests = quest(
        Q_SCENES,
        "SceneQuest",
        &[
            alias(0, "First", b"ALFR", A),
            alias(1, "Second", b"ALFR", B),
        ],
    );
    quests.extend(quest(Q_GATE, "GateQuest", &[alias(0, "First", b"ALFR", A)]));
    let mut vars = sub(b"EDID", &zstr("VarQuest"));
    vars.extend(sub(b"VMAD", &vmad(&[("VarScript", vec![])])));
    vars.extend(sub(b"DNAM", &dnam(0)));
    vars.extend(sub(b"NEXT", &[]));
    vars.extend(alias(0, "First", b"ALFR", A));
    quests.extend(record(b"QUST", 0, Q_VARS, &vars));
    quests.extend(quest(
        Q_CAST,
        "CastQuest",
        &[
            alias(0, "First", b"ALFR", A),
            alias(1, "Second", b"ALFR", B),
        ],
    ));
    f.extend(group(*b"QUST", 0, &quests));

    let mut topics = topic(T_A, "SceneTopicA", Q_SCENES, I_A, "Did you see that?");
    topics.extend(topic(T_B, "SceneTopicB", Q_SCENES, I_B, "I did."));
    topics.extend(bark_topic(T_HIT, b"HIT_", Q_SCENES, "Ow!"));
    topics.extend(topic(T_ONCE, "SceneOnce", Q_SCENES, I_ONCE, "Only now."));
    f.extend(group(*b"DIAL", 0, &topics));

    // Begin with the quest, stop it at the end; phase 0: A speaks, phase
    // 1: three seconds, phase 2: B answers.
    let talk = scene(
        S_TALK,
        Q_SCENES,
        3,
        &[(vec![], vec![]), (vec![], vec![]), (vec![], vec![])],
        &[0, 1],
        &[say(0, 0, T_A), timer(1, 3.0), say(1, 2, T_B)],
        Some(talk_fragments()),
        &[],
    );
    // A phase asked for only once a stage of the gate quest is done; the scene
    // itself starts only when told to and only if stage 10 was done.
    let gated = scene(
        S_GATED,
        Q_GATE,
        0,
        &[
            (vec![], vec![]),
            (vec![ctda(EQ, 1.0, GET_STAGE_DONE, Q_GATE, 20)], vec![]),
        ],
        &[0],
        &[timer(0, 0.0)],
        None,
        &[ctda(EQ, 1.0, GET_STAGE_DONE, Q_GATE, 10)],
    );
    // Starts only by script.
    let later = scene(
        S_LATER,
        Q_SCENES,
        0,
        &[(vec![], vec![])],
        &[0],
        &[timer(0, 100.0)],
        None,
        &[],
    );
    // Flag 4 is "Show All Text", not a start flag: the quest starting
    // does not begin it. A talks to B facing it; B answers to no one.
    let staged = scene(
        S_STAGED,
        Q_SCENES,
        4,
        &[(vec![], vec![]), (vec![], vec![])],
        &[0, 1],
        &[say_to(0, 0, T_A, 1, true), say(1, 1, T_B)],
        None,
        &[],
    );
    let after = scene(
        S_AFTER,
        Q_SCENES,
        0,
        &[
            (vec![], vec![]),
            (vec![ctda(EQ, 1.0, GET_STAGE_DONE, Q_SCENES, 20)], vec![]),
            (vec![], vec![]),
        ],
        &[0],
        &[timer(0, 0.0), timer(1, 5.0), say(0, 2, T_A)],
        Some(completion_fragment()),
        &[],
    );
    let once = scene(
        S_ONCE,
        Q_SCENES,
        0,
        &[(vec![], vec![])],
        &[0],
        &[say(0, 0, T_ONCE)],
        None,
        &[],
    );
    let waits = scene(
        S_WAITS,
        Q_VARS,
        0,
        &[(vec![], vec![go_is_set()])],
        &[0],
        &[timer(0, 0.0)],
        None,
        &[],
    );
    let ready = scene(
        S_READY,
        Q_VARS,
        0,
        &[(vec![], vec![])],
        &[0],
        &[timer(0, 100.0)],
        None,
        &[go_is_set()],
    );
    let done = |n, is| ctda(EQ, is, IS_SCENE_ACTION_COMPLETE, S_FIRST, n);
    let first = scene(
        S_FIRST,
        Q_VARS,
        0,
        &[
            (vec![], vec![done(1, 1.0)]),
            (vec![], vec![done(9, 1.0)]),
            (vec![], vec![done(4, 1.0), done(9, 1.0)]),
            (vec![done(1, 0.0)], vec![]),
        ],
        &[0],
        &[
            timer(0, 1.0),
            timer(0, 100.0),
            timer(1, 1.0),
            timer(2, 1.0),
            timer(3, 100.0),
        ],
        None,
        &[],
    );
    let mut go_not_set = ctda(EQ, 0.0, GET_VM_QUEST_VARIABLE, Q_VARS, 0);
    go_not_set.extend(sub(b"CIS2", &zstr("::go_var")));
    let again = scene(
        S_AGAIN,
        Q_VARS,
        8,
        &[(vec![], vec![])],
        &[0],
        &[timer(0, 0.0)],
        Some(talk_fragments()),
        &[go_not_set.clone()],
    );
    let begins = scene(
        S_BEGINS,
        Q_VARS,
        1,
        &[(vec![], vec![])],
        &[0],
        &[timer(0, 100.0)],
        None,
        &[go_not_set],
    );
    let package = Act {
        kind: 1,
        topic: PACKAGE,
        ..timer(0, 0.0)
    };
    let pack = scene(
        S_PACK,
        Q_CAST,
        0,
        &[(vec![], vec![])],
        &[0],
        &[package],
        None,
        &[],
    );
    let package_2 = Act {
        topic: PACKAGE_2,
        ..Act {
            kind: 1,
            ..timer(0, 0.0)
        }
    };
    let pack_2 = scene(
        S_PACK_2,
        Q_CAST,
        0,
        &[(vec![], vec![])],
        &[0],
        &[package_2],
        None,
        &[],
    );
    let package_on = Act {
        kind: 1,
        topic: PACKAGE,
        ..timer(0, 0.0)
    };
    let pack_on = scene(
        S_PACK_ON,
        Q_CAST,
        0,
        &[(vec![], vec![])],
        &[0],
        &[package_on, timer(0, 1000.0)],
        None,
        &[],
    );
    f.extend(group(
        *b"SCEN",
        0,
        &[
            pack_2,
            pack,
            pack_on,
            talk,
            gated,
            later,
            staged,
            once,
            after,
            waits,
            ready,
            first,
            again,
            begins,
            cast_scene(S_KEEPS, 0, 0, 1, 4),
            cast_scene(S_WANTS, 0, 0, 0, 0),
            cast_scene(S_SPARE, 0, 0, 2, 0),
            cast_scene(S_ROUND, 8, 0, 0, 0xA),
        ]
        .concat(),
    ));

    let refs = [
        placed(b"ACHR", A, 0x400, NPC_A, [0.0; 3], None, None),
        placed(b"ACHR", B, 0x400, NPC_B, [60.0, 0.0, 0.0], None, None),
    ]
    .concat();
    let label = 0x0100_0900u32.to_le_bytes();
    let mut contents = record(b"CELL", 0, 0x0100_0900, &sub(b"EDID", &zstr("Hall")));
    contents.extend(group(label, 6, &group(label, 8, &refs)));
    let subblock = group(0i32.to_le_bytes(), 3, &contents);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    f
}

fn fresh() -> Runtime {
    fresh_with(&trace("scene end"))
}

/// [`fresh`] with `end` as the code of the scene's end fragment.
fn fresh_with(end: &str) -> Runtime {
    fresh_fragments(end, Some(&trace("phase 0 over")))
}

/// [`fresh_with`], with `over` as the code of the completion fragment of
/// [`S_AFTER`]'s phase 0 (None: the script has no such function).
fn fresh_fragments(end: &str, over: Option<&str>) -> Runtime {
    let world = world_of(vec![("Test.esm", plugin()), ("Scene.esp", scene_plugin())]);
    let mut src = MemorySource::default();
    let sf = Script::new("SF_Scene")
        .extends("Scene")
        .func("", "Fragment_0", event(&trace("scene begin")))
        .func("", "Fragment_1", event(end))
        .func("", "Fragment_2", event(&trace("phase 1 starts")))
        .func("", "OnBegin", event(&trace("OnBegin event")))
        .func("", "OnEnd", event(&trace("OnEnd event")));
    let sf = match over {
        Some(code) => sf.func(
            "",
            "Fragment_3",
            event(code).locals(&[("::NoneVar", "None"), ("q", "Quest"), ("r", "Bool")]),
        ),
        None => sf,
    };
    let scene_class = Script::new("Scene")
        .extends("Form")
        .func("", "Start", Func::new("None").native())
        .func("", "ForceStart", Func::new("None").native())
        .func("", "Stop", Func::new("None").native())
        .func("", "IsPlaying", Func::new("Bool").native())
        .func("", "GetOwningQuest", Func::new("Quest").native())
        .func(
            "",
            "IsActionComplete",
            Func::new("Bool").params(&[("i", "Int")]).native(),
        );
    let go = event("Assign ::go_var 1");
    let vars = Script::new("VarScript")
        .extends("Quest")
        .var("::go_var", "Int", "0")
        .func("", "Go", go);
    for s in library()
        .iter()
        .chain(game_scripts().iter())
        .chain([&sf, &scene_class, &vars])
    {
        src.insert(s.name(), s.build());
    }
    let mut rt = Runtime::new(world, src, MemoryLog::default());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt.take_messages();
    rt
}

fn traces(rt: &mut Runtime) -> Vec<String> {
    rt.take_messages()
        .into_iter()
        .filter_map(|m| match m {
            sky_runtime::Message::Trace { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

/// The text of the one line a scripted say holds.
fn said(s: &ScriptedSay) -> String {
    match &s.lines[0].responses[0].text {
        Some(sky_runtime::DialogueText::Inline(t)) => t.clone(),
        other => format!("{other:?}"),
    }
}

fn secs(rt: &mut Runtime, s: f64) {
    rt.advance_time(Duration::from_secs_f64(s), false, 0.0);
    rt.run_ops(1_000_000);
}

fn call(rt: &mut Runtime, scene: u32, f: &str, args: Vec<Value>) -> sky_papyrus::StackId {
    let id = rt
        .vm_mut()
        .call_method(ObjRef::new(form_handle(own(scene)), "Scene"), f, args);
    rt.run_ops(1_000_000);
    id
}

#[test]
fn a_scene_flagged_to_begin_with_its_quest_plays_its_phases_in_order() {
    let mut rt = fresh();
    assert!(!rt.scene_playing(own(S_TALK)));
    assert!(rt.start_quest(own(Q_SCENES)));
    rt.run_ops(1_000_000);
    assert!(rt.scene_playing(own(S_TALK)));
    // The other scene of the quest was not flagged.
    assert!(!rt.scene_playing(own(S_LATER)));

    // Time passes and the first action begins: the first actor speaks.
    secs(&mut rt, 0.1);
    let lines = rt.take_say_requests();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].lines[0].speaker, own(A));
    assert_eq!(said(&lines[0]), "Did you see that?");
    assert_eq!(rt.scene_phase(own(S_TALK)), Some(0));
    // Nothing moves on until the line is over, however long it takes.
    secs(&mut rt, 30.0);
    assert_eq!(rt.scene_phase(own(S_TALK)), Some(0));
    assert!(rt.take_say_requests().is_empty());
    // No script waits for it: the call reports nothing to wake.
    assert!(!rt.say_finished(lines[0].id));
    rt.run_ops(1_000_000);

    // Phase 1 is a timer of three seconds.
    secs(&mut rt, 0.1);
    assert_eq!(rt.scene_phase(own(S_TALK)), Some(1));
    secs(&mut rt, 2.5);
    assert_eq!(rt.scene_phase(own(S_TALK)), Some(1));
    secs(&mut rt, 0.6);
    // Phase 2: the second actor answers.
    secs(&mut rt, 0.1);
    let lines = rt.take_say_requests();
    assert_eq!(lines.len(), 1, "phase {:?}", rt.scene_phase(own(S_TALK)));
    assert_eq!(lines[0].lines[0].speaker, own(B));
    assert_eq!(said(&lines[0]), "I did.");
    rt.say_finished(lines[0].id);
    secs(&mut rt, 0.1);
    // Over; the scene stopped its quest ("stop quest on end").
    assert!(!rt.scene_playing(own(S_TALK)));
    assert!(!rt.quest(own(Q_SCENES)).expect("quest").running);
    assert_eq!(
        traces(&mut rt),
        [
            "OnBegin event",
            "scene begin",
            "phase 1 starts",
            "OnEnd event",
            "scene end"
        ]
    );
}

#[test]
fn an_actor_s_parts_are_the_playing_scenes_it_is_cast_in() {
    let mut rt = fresh();
    assert!(rt.scene_parts(own(A)).is_empty());
    assert!(rt.start_quest(own(Q_SCENES)));
    rt.run_ops(1_000_000);
    assert_eq!(rt.scene_parts(own(A)), [(own(S_TALK), 0)]);
    let me = rt.player();
    assert!(rt.scene_parts(me).is_empty());
    assert!(rt.stop_scene(own(S_TALK)));
    assert!(rt.scene_parts(own(A)).is_empty());
}

#[test]
fn start_looks_at_the_scene_conditions_and_force_start_does_not() {
    let mut rt = fresh();
    assert!(rt.start_quest(own(Q_GATE)));
    rt.run_ops(1_000_000);
    // Stage 10 was not done: the scene's own condition fails.
    assert!(!rt.start_scene(own(S_GATED), false));
    assert!(!rt.scene_playing(own(S_GATED)));
    assert!(rt.set_stage(own(Q_GATE), 10));
    rt.run_ops(1_000_000);
    assert!(rt.start_scene(own(S_GATED), false));
    assert!(rt.scene_playing(own(S_GATED)));
    // Not twice.
    assert!(!rt.start_scene(own(S_GATED), false));
    assert!(rt.stop_scene(own(S_GATED)));
    assert!(!rt.stop_scene(own(S_GATED)));
    assert!(rt.start_scene(own(S_GATED), true));
}

fn set_go(rt: &mut Runtime) {
    rt.vm_mut().call_method(
        ObjRef::new(form_handle(own(Q_VARS)), "VarScript"),
        "Go",
        vec![],
    );
    rt.run_ops(1_000_000);
}

#[test]
fn a_phase_waits_for_a_script_variable() {
    let mut rt = fresh();
    rt.start_quest(own(Q_VARS));
    rt.run_ops(1_000_000);
    assert!(rt.start_scene(own(S_WAITS), false));
    for _ in 0..3 {
        secs(&mut rt, 1.0);
        assert!(rt.scene_playing(own(S_WAITS)));
    }
    set_go(&mut rt);
    secs(&mut rt, 0.1);
    assert!(!rt.scene_playing(own(S_WAITS)));
}

#[test]
fn a_phase_ends_on_an_action_being_complete_whatever_the_others_do() {
    let mut rt = fresh();
    rt.start_quest(own(Q_VARS));
    rt.run_ops(1_000_000);
    assert!(rt.start_scene(own(S_FIRST), true));
    secs(&mut rt, 0.5);
    assert_eq!(rt.scene_phase(own(S_FIRST)), Some(0));
    // The next two wait for their own action, then go on, as the opening's
    // tower scene has to (`000D0594`, phase 24), and the one that gives the
    // controls back on the tamed dragon (`0401FB96`, phase 6).
    for phase in [1, 2] {
        secs(&mut rt, 1.0);
        assert_eq!(rt.scene_phase(own(S_FIRST)), Some(phase));
    }
    // The last is passed by: the first action is complete.
    secs(&mut rt, 1.0);
    assert!(!rt.scene_playing(own(S_FIRST)));
}

#[test]
fn a_repeating_scene_starts_again_while_its_conditions_hold() {
    let mut rt = fresh();
    rt.start_quest(own(Q_VARS));
    rt.run_ops(1_000_000);
    assert!(rt.start_scene(own(S_AGAIN), false));
    // Each pass is over at once: one a step, saved in between like any.
    for _ in 0..3 {
        secs(&mut rt, 0.1);
        assert!(rt.scene_playing(own(S_AGAIN)));
    }
    let snap = rt.snapshot();
    rt.restore(&snap);
    assert!(rt.scene_playing(own(S_AGAIN)));
    set_go(&mut rt);
    secs(&mut rt, 0.1);
    assert!(!rt.scene_playing(own(S_AGAIN)));
    // Stopped is not ended: it stays stopped.
    let mut rt = fresh();
    rt.start_quest(own(Q_VARS));
    rt.run_ops(1_000_000);
    rt.start_scene(own(S_AGAIN), false);
    rt.stop_scene(own(S_AGAIN));
    secs(&mut rt, 0.1);
    assert!(!rt.scene_playing(own(S_AGAIN)));
}

/// The end fragment of a repeating scene that stops its own scene ends
/// the repeating.
#[test]
fn a_repeating_scene_stopped_by_its_end_fragment_stays_stopped() {
    let mut rt = fresh_with("CallMethod Stop self ::NoneVar");
    rt.start_quest(own(Q_VARS));
    rt.run_ops(1_000_000);
    assert!(rt.start_scene(own(S_AGAIN), false));
    secs(&mut rt, 0.1);
    secs(&mut rt, 0.1);
    assert!(!rt.scene_playing(own(S_AGAIN)));
}

/// A scene that begins with a quest the host started is in a save taken
/// before the scripts run.
#[test]
fn a_save_keeps_a_scene_still_waiting_to_start() {
    let mut rt = fresh();
    rt.start_quest(own(Q_VARS));
    let snap = rt.snapshot();
    assert_eq!(snap.scenes.starting, [own(S_BEGINS)]);
    rt.restore(&snap);
    rt.run_ops(1_000_000);
    assert!(rt.scene_playing(own(S_BEGINS)));
}

#[test]
fn a_scene_conditioned_on_a_variable_starts_when_it_is_set_by_host_or_script() {
    let mut rt = fresh();
    rt.start_quest(own(Q_VARS));
    rt.run_ops(1_000_000);
    assert!(!rt.start_scene(own(S_READY), false));
    call(&mut rt, S_READY, "Start", vec![]);
    assert!(!rt.scene_playing(own(S_READY)));
    set_go(&mut rt);
    assert!(
        !rt.scene_playing(own(S_READY)),
        "an old refusal is not kept"
    );
    assert!(rt.start_scene(own(S_READY), false));
    rt.stop_scene(own(S_READY));
    // A script cannot be answered inside its own call: it starts after.
    call(&mut rt, S_READY, "Start", vec![]);
    assert!(rt.scene_playing(own(S_READY)));
}

#[test]
fn a_phase_whose_start_conditions_fail_is_skipped() {
    let mut rt = fresh();
    rt.start_quest(own(Q_GATE));
    rt.run_ops(1_000_000);
    // Phase 1 asks for stage 20, which is not done: it is passed by, and
    // the scene is over.
    assert!(rt.start_scene(own(S_GATED), true));
    secs(&mut rt, 0.1);
    assert!(!rt.scene_playing(own(S_GATED)));
}

#[test]
fn natives_start_stop_and_ask_a_scene() {
    let mut rt = fresh();
    rt.start_quest(own(Q_SCENES));
    rt.run_ops(1_000_000);
    let playing = |rt: &mut Runtime| {
        let id = call(rt, S_LATER, "IsPlaying", vec![]);
        matches!(rt.vm_mut().take_result(id), Some(Value::Bool(true)))
    };
    assert!(!playing(&mut rt));
    call(&mut rt, S_LATER, "Start", vec![]);
    assert!(playing(&mut rt));
    assert!(rt.scene_playing(own(S_LATER)));
    call(&mut rt, S_LATER, "Stop", vec![]);
    assert!(!playing(&mut rt));
    call(&mut rt, S_LATER, "ForceStart", vec![]);
    assert!(playing(&mut rt));
    // Its only action (a hundred seconds) is not complete yet.
    let id = call(&mut rt, S_LATER, "IsActionComplete", vec![Value::Int(1)]);
    assert!(matches!(
        rt.vm_mut().take_result(id),
        Some(Value::Bool(false))
    ));
    // Nor is one the scene does not have, however far below 1.
    let id = call(
        &mut rt,
        S_LATER,
        "IsActionComplete",
        vec![Value::Int(i32::MIN)],
    );
    assert!(matches!(
        rt.vm_mut().take_result(id),
        Some(Value::Bool(false))
    ));
}

#[test]
fn a_scene_ends_with_its_quest() {
    let mut rt = fresh();
    rt.start_quest(own(Q_SCENES));
    rt.run_ops(1_000_000);
    assert!(rt.start_scene(own(S_LATER), false));
    assert!(rt.scene_playing(own(S_TALK)) && rt.scene_playing(own(S_LATER)));
    rt.vm_mut().call_method(
        ObjRef::new(form_handle(own(Q_SCENES)), "Quest"),
        "Stop",
        vec![],
    );
    rt.run_ops(1_000_000);
    assert!(!rt.scene_playing(own(S_TALK)) && !rt.scene_playing(own(S_LATER)));
    // A scene of a quest that does not run does not start.
    assert!(!rt.start_scene(own(S_LATER), true));
}

/// A scene that stops its quest does so once its end fragment has run.
#[test]
fn a_scene_stops_its_quest_after_its_end_fragment() {
    let end = format!(
        "CallStatic Utility Wait ::NoneVar 5.0\n{}",
        trace("scene end")
    );
    let mut rt = fresh_with(&end);
    rt.start_quest(own(Q_SCENES));
    rt.run_ops(1_000_000);
    let running = |rt: &Runtime| rt.quest(own(Q_SCENES)).expect("state").running;
    for _ in 0..2 {
        secs(&mut rt, 0.1);
        let line = rt.take_say_requests();
        rt.say_finished(line[0].id);
        secs(&mut rt, 0.1);
        secs(&mut rt, 3.5);
    }
    secs(&mut rt, 0.1);
    assert!(!rt.scene_playing(own(S_TALK)));
    assert!(running(&rt), "the fragment still waits");
    assert!(!traces(&mut rt).contains(&"scene end".to_owned()));
    secs(&mut rt, 6.0);
    secs(&mut rt, 0.1);
    assert!(traces(&mut rt).contains(&"scene end".to_owned()));
    assert!(!running(&rt));
    assert_eq!(rt.quest(own(Q_SCENES)).expect("q").stages_done, [30]);
}

#[test]
fn a_scene_in_the_middle_is_saved_and_goes_on_after_a_load() {
    let mut rt = fresh();
    rt.start_quest(own(Q_SCENES));
    rt.run_ops(1_000_000);
    secs(&mut rt, 0.1);
    let first = rt.take_say_requests();
    rt.say_finished(first[0].id);
    secs(&mut rt, 0.1);
    secs(&mut rt, 1.0);
    assert_eq!(rt.scene_phase(own(S_TALK)), Some(1));
    let snap = rt.snapshot();
    assert_eq!(snap.scenes.playing.len(), 1);
    let p = &snap.scenes.playing[0];
    assert_eq!(
        (p.scene, p.phase, p.begun, p.began),
        (own(S_TALK), 1, true, true)
    );
    assert_eq!(p.done, [0]);
    assert_eq!(p.timers.len(), 1);
    assert!((p.timers[0].1 - 2.0).abs() < 0.2, "{:?}", p.timers);
    assert!(snap.scenes.check().is_ok());

    // A load puts it back where it was: the first line is not said again,
    // the timer goes on from what it had left.
    let mut copy = fresh();
    copy.restore(&snap);
    copy.run_ops(1_000_000);
    assert!(copy.scene_playing(own(S_TALK)));
    assert_eq!(copy.scene_phase(own(S_TALK)), Some(1));
    assert_eq!(copy.snapshot().scenes, snap.scenes);
    secs(&mut copy, 0.1);
    assert!(copy.take_say_requests().is_empty());
    secs(&mut copy, 2.2);
    secs(&mut copy, 0.1);
    let answer = copy.take_say_requests();
    assert_eq!(answer.len(), 1);
    assert_eq!(said(&answer[0]), "I did.");

    // A save of a scene whose quest no longer runs puts nothing back.
    let mut stopped = fresh();
    stopped.restore(&snap);
    let mut snap2 = snap.clone();
    snap2.quests.retain(|(q, _)| *q != own(Q_SCENES));
    let mut other = fresh();
    other.restore(&snap2);
    assert!(!other.scene_playing(own(S_TALK)));
}

#[test]
fn a_load_ends_the_scenes_of_the_session_before_it() {
    let mut rt = fresh();
    rt.start_quest(own(Q_SCENES));
    rt.run_ops(1_000_000);
    secs(&mut rt, 0.1);
    assert!(rt.scene_playing(own(S_TALK)));
    // A save made before the scene began.
    let (clean, _) = (fresh().snapshot(), ());
    rt.restore(&clean);
    assert!(!rt.scene_playing(own(S_TALK)));
    assert!(rt.take_say_requests().is_empty());
    // The line of the old session being over does not touch anything.
    assert!(!rt.say_finished(1));
}

#[test]
fn flag_four_alone_does_not_begin_with_the_quest() {
    let mut rt = fresh();
    assert!(rt.start_quest(own(Q_SCENES)));
    rt.run_ops(1_000_000);
    secs(&mut rt, 0.1);
    assert!(rt.scene_playing(own(S_TALK)));
    assert!(!rt.scene_playing(own(S_STAGED)));
    // A script starts it, as for any scene without the begin flag.
    assert!(rt.start_scene(own(S_STAGED), false));
    assert!(rt.scene_playing(own(S_STAGED)));
}

#[test]
fn a_scene_line_says_who_it_is_for_whether_to_face_and_whether_to_show_the_text() {
    let mut rt = fresh();
    assert!(rt.start_quest(own(Q_SCENES)));
    rt.run_ops(1_000_000);
    // Only the staged scene is of interest: stop the one that began.
    assert!(rt.stop_scene(own(S_TALK)));
    assert!(rt.start_scene(own(S_STAGED), false));
    secs(&mut rt, 0.1);
    let lines = rt.take_say_requests();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].lines[0].speaker, own(A));
    let stage = lines[0].stage;
    assert_eq!(stage.target, Some(own(B)), "A talks to B");
    assert!(stage.face_target, "the action has the Face Target flag");
    rt.say_finished(lines[0].id);
    secs(&mut rt, 0.1);
    // B's line names no target and has no flag.
    let lines = rt.take_say_requests();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].lines[0].speaker, own(B));
    assert_eq!(lines[0].stage.target, None);
    assert!(!lines[0].stage.face_target);
}

#[test]
fn a_scene_line_is_the_speakers_dialogue_while_it_is_said() {
    let mut rt = fresh();
    assert!(rt.start_quest(own(Q_SCENES)));
    rt.run_ops(1_000_000);
    assert!(rt.stop_scene(own(S_TALK)));
    let target = |rt: &mut Runtime, actor: u32| {
        let actor = ObjRef::new(form_handle(own(actor)), "Actor");
        match common::call(rt, actor, "GetDialogueTarget", Vec::new()) {
            Value::Object(o) => Some(o.handle),
            _ => None,
        }
    };
    let b = Some(form_handle(own(B)));
    let say = |rt: &mut Runtime| {
        assert!(rt.start_scene(own(S_STAGED), false));
        secs(rt, 0.1);
        rt.take_say_requests().remove(0)
    };
    let line = say(&mut rt);
    assert_eq!(line.lines[0].to, Some(own(B)));
    assert_eq!(target(&mut rt, A), b);
    assert_eq!(target(&mut rt, B), None, "only the speaker");
    rt.say_finished(line.id);
    assert_eq!(target(&mut rt, A), None);
    // Stopped in the middle of the line.
    assert!(rt.stop_scene(own(S_STAGED)));
    say(&mut rt);
    assert_eq!(target(&mut rt, A), b);
    assert!(rt.stop_scene(own(S_STAGED)));
    assert_eq!(target(&mut rt, A), None);
    // A load drops it.
    say(&mut rt);
    let save = rt.snapshot();
    rt.restore(&save);
    assert_eq!(target(&mut rt, A), None);
}

#[test]
fn a_script_say_has_no_staging() {
    let mut rt = fresh();
    assert!(rt.start_quest(own(Q_SCENES)));
    rt.run_ops(1_000_000);
    secs(&mut rt, 0.1);
    // The talk scene (flags 3: no Show All Text) names no targets.
    let lines = rt.take_say_requests();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].stage, sky_runtime::SayStage::default());
}

#[test]
fn a_bark_does_not_cut_off_the_line_of_a_scene() {
    use sky_runtime::actor_values::{Hit, HitOutcome};
    let mut rt = fresh();
    assert!(rt.start_quest(own(Q_SCENES)));
    rt.run_ops(1_000_000);
    secs(&mut rt, 0.1);
    let lines = rt.take_say_requests();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].lines[0].speaker, own(A));
    // A is in the middle of its line: a blow makes it say nothing over it.
    let blow = Hit {
        target: own(A),
        attacker: Some(rt.player()),
        source: None,
        damage: 0.1,
        power: false,
        blocked: false,
    };
    assert!(matches!(rt.hit(blow), HitOutcome::Damaged(_)));
    assert!(rt.take_say_requests().is_empty());
    // The line over, the next blow is answered.
    rt.say_finished(lines[0].id);
    assert!(matches!(rt.hit(blow), HitOutcome::Damaged(_)));
    let barks = rt.take_say_requests();
    assert_eq!(barks.len(), 1);
    assert_eq!(said(&barks[0]), "Ow!");
}

const SET_STAGE: &str = "CallMethod GetOwningQuest self q\nCallMethod SetStage q r 20";
const WAIT: &str = "CallStatic Utility Wait ::NoneVar 3.0";

/// [`S_AFTER`] playing, with `over` as its phase 0 completion fragment.
fn after(over: &str) -> Runtime {
    let mut rt = fresh_fragments(&trace("scene end"), Some(over));
    rt.start_quest(own(Q_SCENES));
    rt.run_ops(1_000_000);
    assert!(rt.stop_scene(own(S_TALK)));
    assert!(rt.start_scene(own(S_AFTER), false));
    secs(&mut rt, 0.1);
    rt
}

/// Phase 1 of [`S_AFTER`] runs its five seconds, then phase 2 says its line.
fn plays_on(rt: &mut Runtime) {
    secs(rt, 0.1);
    assert!(rt.scene_playing(own(S_AFTER)));
    assert_eq!(rt.scene_phase(own(S_AFTER)), Some(1));
    assert!(rt.take_say_requests().is_empty());
    secs(rt, 5.0);
    secs(rt, 0.1);
    assert_eq!(rt.take_say_requests().len(), 1);
}

#[test]
fn a_phase_asks_for_what_the_completion_fragment_before_it_set() {
    let mut rt = after(SET_STAGE);
    plays_on(&mut rt);
}

#[test]
fn a_phase_waits_for_a_completion_fragment_that_waits() {
    let mut rt = after(&format!("{WAIT}\n{SET_STAGE}"));
    for _ in 0..10 {
        secs(&mut rt, 0.1);
        assert_eq!(rt.scene_phase(own(S_AFTER)), Some(1));
    }
    secs(&mut rt, 3.0);
    plays_on(&mut rt);
}

#[test]
fn a_load_in_the_wait_of_a_completion_fragment_still_waits() {
    let code = format!("{WAIT}\n{SET_STAGE}");
    let mut rt = after(&code);
    secs(&mut rt, 1.0);
    let snap = rt.snapshot();
    assert!(snap.scenes.check().is_ok());
    // Loaded over the session itself, and into another.
    let mut copy = fresh_fragments(&trace("scene end"), Some(&code));
    copy.restore(&snap);
    for rt in [&mut rt, &mut copy] {
        rt.restore(&snap);
        assert_eq!(rt.snapshot().scenes, snap.scenes);
        secs(rt, 1.0);
        assert!(rt.scene_playing(own(S_AFTER)));
        assert!(!rt.quest(own(Q_SCENES)).unwrap().stages_done.contains(&20));
        secs(rt, 3.0);
        plays_on(rt);
    }
}

#[test]
fn a_completion_fragment_that_stops_the_scene_leaves_no_later_line() {
    for code in [
        "CallMethod Stop self ::NoneVar".to_owned(),
        format!("{WAIT}\nCallMethod Stop self ::NoneVar"),
    ] {
        let mut rt = after(&code);
        for _ in 0..3 {
            secs(&mut rt, 2.0);
        }
        assert!(!rt.scene_playing(own(S_AFTER)));
        assert!(rt.take_say_requests().is_empty(), "{code}");
    }
}

/// A fragment that cannot run does not hold the scene.
#[test]
fn a_missing_completion_fragment_does_not_hold_the_scene() {
    let mut rt = fresh_fragments(&trace("scene end"), None);
    rt.start_quest(own(Q_SCENES));
    rt.run_ops(1_000_000);
    assert!(rt.stop_scene(own(S_TALK)));
    assert!(rt.start_scene(own(S_AFTER), false));
    secs(&mut rt, 0.1);
    secs(&mut rt, 0.1);
    // Phase 1 is skipped (nothing set stage 20), phase 2 says its line.
    assert_eq!(rt.scene_phase(own(S_AFTER)), Some(2));
    assert_eq!(rt.take_say_requests().len(), 1);
}

/// A runtime with the cast's quest running.
fn cast() -> Runtime {
    let mut rt = fresh();
    rt.start_quest(own(Q_CAST));
    rt.run_ops(1_000_000);
    rt
}

#[test]
fn a_scene_starts_without_an_optional_actor_another_has() {
    let mut rt = cast();
    assert!(rt.start_scene(own(S_KEEPS), false));
    assert!(rt.start_scene(own(S_WANTS), false));
    assert!(rt.start_scene(own(S_SPARE), false));
    let without = |rt: &mut Runtime, s| {
        let snap = rt.snapshot().scenes;
        let p = snap.playing.into_iter().find(|p| p.scene == own(s));
        p.expect("playing").without
    };
    assert!(without(&mut rt, S_WANTS).is_empty());
    assert_eq!(without(&mut rt, S_SPARE), [0]);
    // A save keeps it.
    let snap = rt.snapshot();
    rt.restore(&snap);
    assert_eq!(rt.snapshot().scenes, snap.scenes);
    // `ForceStart` leaves nobody out.
    rt.stop_scene(own(S_SPARE));
    assert!(rt.start_scene(own(S_SPARE), true));
    assert!(without(&mut rt, S_SPARE).is_empty());
}

#[test]
fn an_actor_kept_by_a_scene_is_not_activated_and_its_fight_holds_the_scene() {
    let mut rt = cast();
    let (a, b) = (own(A), own(B));
    assert!(!rt.scene_bars_activation(a));
    assert!(rt.start_scene(own(S_KEEPS), false));
    secs(&mut rt, 1.0);
    assert!(rt.scene_bars_activation(a));
    assert!(!rt.scene_bars_activation(b));
    rt.set_combat_target(a, Some(b));
    let left = |rt: &mut Runtime| rt.snapshot().scenes.playing[0].timers.clone();
    let before = left(&mut rt);
    secs(&mut rt, 50.0);
    assert_eq!(left(&mut rt), before);
    rt.set_combat_target(a, None);
    secs(&mut rt, 10.0);
    assert_ne!(left(&mut rt), before);
    rt.stop_scene(own(S_KEEPS));
    assert!(!rt.scene_bars_activation(a));
}

#[test]
fn a_repeating_scene_its_actor_would_end_at_once_waits_to_repeat() {
    let mut rt = cast();
    let (a, b) = (own(A), own(B));
    assert!(rt.start_scene(own(S_ROUND), false));
    secs(&mut rt, 1.0);
    rt.set_combat_target(a, Some(b));
    // It ends, and is not begun again at every update.
    for _ in 0..3 {
        secs(&mut rt, 1.0);
        assert!(!rt.scene_playing(own(S_ROUND)));
        assert_eq!(rt.snapshot().scenes.starting, [own(S_ROUND)]);
    }
    rt.set_combat_target(a, None);
    secs(&mut rt, 1.0);
    assert!(rt.scene_playing(own(S_ROUND)));
}

/// `GetStageDone(Q_GATE, 20) == 0`.
fn gate_not_reached() -> sky_conditions::Cond {
    let mut ctda = [0u8; 32];
    ctda[8..10].copy_from_slice(&GET_STAGE_DONE.to_le_bytes());
    ctda[12..16].copy_from_slice(&1u32.to_le_bytes());
    ctda[16..20].copy_from_slice(&20u32.to_le_bytes());
    let c = sky_records::condition::Condition::decode(&ctda).expect("ctda");
    sky_conditions::Cond::resolve(&c, |f| (f.0 == 1).then(|| own(Q_GATE)))
}

/// The CK wiki's "Scenes Tab": a package action's conditions are asked
/// when it starts, and it does not switch after.
#[test]
fn a_scene_package_stays_after_its_conditions_stop_holding() {
    let (a, b, pack) = (own(A), own(B), own(PACKAGE));
    let conds = [gate_not_reached()];
    let holds = |rt: &Runtime, who, what| rt.scene_package_holds(None, who, what, &conds);
    let start = |rt: &mut Runtime| {
        rt.start_quest(own(Q_CAST));
        rt.run_ops(1_000_000);
        call(rt, S_PACK, "ForceStart", vec![]);
        secs(rt, 0.1);
        assert_eq!(rt.scene_packages(), [(a, pack)]);
    };
    let mut rt = fresh();
    start(&mut rt);
    assert_eq!(holds(&rt, b, pack), None);
    assert_eq!(holds(&rt, a, own(S_PACK)), None);
    assert_eq!(holds(&rt, a, pack), Some(true));
    rt.set_stage(own(Q_GATE), 20);
    rt.run_ops(1_000_000);
    assert!(!rt.package_conditions_pass(None, a, &conds));
    assert_eq!(holds(&rt, a, pack), Some(true), "it began");

    // The answer is held over a load.
    let copy = loaded(&mut rt);
    assert_eq!(copy.scene_packages(), [(a, pack)]);
    assert_eq!(holds(&copy, a, pack), Some(true), "after a load");
}

/// A new runtime with `rt`'s save loaded, its scenes run once.
fn loaded(rt: &mut Runtime) -> Runtime {
    let snap = rt.snapshot();
    let mut copy = fresh();
    copy.restore(&snap);
    copy.run_ops(1_000_000);
    secs(&mut copy, 0.1);
    copy
}

/// A package refused as its action starts stays refused, over a load and
/// when another scene's package is let go; one not asked about before the
/// save is asked after the load.
#[test]
fn a_scene_package_refused_stays_refused() {
    let (a, pack) = (own(A), own(PACKAGE));
    let conds = [gate_not_reached()];
    let holds = |rt: &Runtime, what| rt.scene_package_holds(None, a, what, &conds);
    let started = |stage: bool| {
        let mut rt = fresh();
        if stage {
            rt.set_stage(own(Q_GATE), 20);
        }
        rt.start_quest(own(Q_CAST));
        rt.run_ops(1_000_000);
        call(&mut rt, S_PACK_ON, "ForceStart", vec![]);
        secs(&mut rt, 0.1);
        rt
    };
    let mut rt = started(true);
    assert_eq!(holds(&rt, pack), Some(false));
    assert_eq!(holds(&loaded(&mut rt), pack), Some(false), "after a load");

    call(&mut rt, S_PACK_2, "ForceStart", vec![]);
    secs(&mut rt, 0.1);
    assert_eq!(holds(&rt, own(PACKAGE_2)), Some(false));
    rt.stop_scene(own(S_PACK_2));
    assert_eq!(holds(&rt, pack), Some(false), "given back");

    // Not asked before the save: asked now.
    let mut rt = started(false);
    let mut copy = loaded(&mut rt);
    assert_eq!(holds(&copy, pack), Some(true), "nothing changed");
    rt.set_stage(own(Q_GATE), 20);
    rt.run_ops(1_000_000);
    copy = loaded(&mut rt);
    assert_eq!(holds(&copy, pack), Some(false), "asked now");
}

/// A package its conditions refuse never runs, so its action waits for no
/// arrival.
#[test]
fn a_package_refused_is_not_waited_for() {
    let mut rt = fresh();
    rt.set_stage(own(Q_GATE), 20);
    rt.start_quest(own(Q_CAST));
    rt.run_ops(1_000_000);
    call(&mut rt, S_PACK, "ForceStart", vec![]);
    secs(&mut rt, 0.1);
    let conds = [gate_not_reached()];
    let held = rt.scene_package_holds(None, own(A), own(PACKAGE), &conds);
    assert_eq!(held, Some(false));
    let copy = loaded(&mut rt);
    assert!(!copy.scene_playing(own(S_PACK)), "after a load");
    secs(&mut rt, 0.2);
    assert!(!rt.scene_playing(own(S_PACK)));
    assert_eq!(rt.scene_packages(), []);
}

/// An actor of two scenes runs the later package, and the earlier one
/// again once the later scene lets it go.
#[test]
fn a_package_let_go_gives_back_the_one_of_the_scene_still_running() {
    let a = own(A);
    let mut rt = fresh();
    rt.start_quest(own(Q_CAST));
    rt.run_ops(1_000_000);
    for scene in [S_PACK, S_PACK_2] {
        call(&mut rt, scene, "ForceStart", vec![]);
        secs(&mut rt, 0.1);
    }
    assert_eq!(rt.scene_packages(), [(a, own(PACKAGE_2))]);
    rt.stop_scene(own(S_PACK_2));
    assert_eq!(rt.scene_packages(), [(a, own(PACKAGE))]);
    rt.stop_scene(own(S_PACK));
    assert_eq!(rt.scene_packages(), []);
}

/// CK wiki "Scenes Tab": the actions of a dead or disabled actor count as
/// completed.
#[test]
fn a_package_of_an_actor_who_dies_or_is_disabled_is_not_waited_for() {
    type Gone = fn(&mut Runtime, GlobalFormId) -> bool;
    let kill: Gone = |rt, a| rt.kill(a, None);
    let disable: Gone = |rt, a| rt.set_disabled(a, true);
    for gone in [kill, disable] {
        let mut rt = fresh();
        rt.start_quest(own(Q_CAST));
        rt.run_ops(1_000_000);
        call(&mut rt, S_PACK, "ForceStart", vec![]);
        secs(&mut rt, 0.1);
        assert!(rt.scene_playing(own(S_PACK)));
        assert!(gone(&mut rt, own(A)));
        secs(&mut rt, 0.2);
        assert!(!rt.scene_playing(own(S_PACK)));
        assert_eq!(rt.scene_packages(), []);
    }
}

/// `IsInScene`: 1 for whom a playing scene has, 0 for anyone else and
/// once it is over.
#[test]
fn the_condition_is_in_scene_asks_the_playing_scenes() {
    let in_scene = [sky_conditions::Cond {
        function: 590,
        operator: Some(sky_records::condition::Operator::Equal),
        or: false,
        swap_subject_target: false,
        against: sky_conditions::Against::Float(1.0),
        params: [sky_conditions::Param::None, sky_conditions::Param::None],
        run_on: sky_records::condition::RunOn::Subject,
        reference: None,
        param3: -1,
        link_keyword: None,
    }];
    let mut rt = fresh();
    assert!(!rt.conditions_pass(own(A), &in_scene));
    assert!(rt.start_quest(own(Q_SCENES)));
    rt.run_ops(1_000_000);
    assert!(rt.conditions_pass(own(A), &in_scene));
    assert!(!rt.conditions_pass(rt.player(), &in_scene));
    assert!(rt.stop_scene(own(S_TALK)));
    assert!(!rt.conditions_pass(own(A), &in_scene));
}

/// A save runs the end fragment of a line being said only when the load
/// will not say that line over.
#[test]
fn a_scene_line_is_said_again_after_a_load_unless_it_is_said_once() {
    let mut rt = fresh();
    assert!(rt.start_quest(own(Q_SCENES)));
    rt.run_ops(1_000_000);
    assert!(rt.stop_scene(own(S_TALK)));
    for (scene, again) in [(S_STAGED, true), (S_ONCE, false)] {
        assert!(rt.start_scene(own(scene), false));
        secs(&mut rt, 0.1);
        let line = rt.take_say_requests().remove(0);
        let info = line.lines[0].info;
        assert_eq!(rt.said_again_after_load(line.id, info), again);
    }
}
