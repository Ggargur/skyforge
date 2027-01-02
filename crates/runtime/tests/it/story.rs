//! The story manager over a synthetic plugin: events walk a tree of
//! nodes, start quests whose aliases fill from the event, and conversations
//! between actors near the player send the actor dialogue event.
use crate::common;

use std::time::Duration;

use common::*;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::testutil::Script;
use sky_papyrus::{MemorySource, ObjRef, Value};
use sky_runtime::ambient::{Mood, Nearby};
use sky_runtime::story::{EVENT_ACTOR_DIALOGUE, EVENT_CHANGE_LOCATION, EVENT_SCRIPT, StoryEvent};
use sky_runtime::{Runtime, form_handle};

const NPC_A: u32 = 0x0100_0820;
const NPC_B: u32 = 0x0100_0821;
const NPC_C: u32 = 0x0100_0822;
const A: u32 = 0x0100_0A20;
const B: u32 = 0x0100_0A21;
const C: u32 = 0x0100_0A22;
const KW: u32 = 0x0100_0830;
const OTHER_KW: u32 = 0x0100_0831;
const LOC: u32 = 0x0100_0840;
/// R1 must be A.
const Q_ONE: u32 = 0x0100_0D30;
/// R1 must be B.
const Q_TWO: u32 = 0x0100_0D31;
/// R1 is anyone, L1 is the location alias.
const Q_LOC: u32 = 0x0100_0D32;
/// A script event quest.
const Q_SCRIPT: u32 = 0x0100_0D33;
/// Wants an `CLOC` event.
const Q_WRONG_KIND: u32 = 0x0100_0D34;
/// An event alias with no data member.
const Q_NO_MEMBER: u32 = 0x0100_0D35;
/// R1 anyone.
const Q_ANY: u32 = 0x0100_0D36;
/// Its own event conditions want R1 to be B.
const Q_GATED: u32 = 0x0100_0D37;
/// The new location of a `CLOC` event must be [`LOC`].
const Q_ARRIVE: u32 = 0x0100_0D38;
/// Makes a reference, then wants a location the event does not have.
const Q_HALF: u32 = 0x0100_0D39;
const LOC_B: u32 = 0x0100_0841;
/// Interior cells in [`LOC`], in [`LOC_B`] and in no location.
const AT_LOC: u32 = 0x0100_0901;
const AT_LOC_B: u32 = 0x0100_0902;
const NOWHERE: u32 = 0x0100_0903;
const CLOC_ROOT: u32 = 0x0100_0F02;
const PLAYER: u32 = 0x14;
const GUILD: u32 = 0x0100_0850;
const NOBODYS: u32 = 0x0100_0851;
/// Any placed reference in [`GUILD`].
const Q_GUILD: u32 = 0x0100_0D3A;
/// Makes a reference, initially disabled.
const Q_LETTER: u32 = 0x0100_0D3B;
const S_ONE: u32 = 0x0100_0E00;
/// A kill event quest: the victim and the killer.
const Q_KILL: u32 = 0x0100_0D3C;
const KILL_ROOT: u32 = 0x0100_0F03;
const ROOT: u32 = 0x0100_0F00;
/// A package with no interrupt flag.
const MUTE_PACKAGE: u32 = 0x0100_0C01;
const SCRIPT_ROOT: u32 = 0x0100_0F01;
/// The nodes of the test's tree start here.
const N0: u32 = 0x0100_0F10;

const EQ: u8 = 0;
const GET_IS_ID: u16 = 72;
const GET_EVENT_DATA: u16 = 576;
const R1: u32 = 0x3152;

fn own(local: u32) -> GlobalFormId {
    GlobalFormId::new(1, local & 0xFF_FFFF)
}

fn u(x: u32) -> Vec<u8> {
    x.to_le_bytes().to_vec()
}

/// An alias filled from the event `event` member `member`, with conditions.
fn event_alias(
    id: u32,
    name: &str,
    event: &[u8; 4],
    member: Option<&[u8; 2]>,
    conds: &[Vec<u8>],
) -> Vec<u8> {
    let mut v = sub(b"ALST", &u(id));
    v.extend(sub(b"ALID", &zstr(name)));
    v.extend(sub(b"FNAM", &u(0)));
    v.extend(sub(b"ALFE", event));
    if let Some(m) = member {
        v.extend(sub(b"ALFD", &[m[0], m[1], 0, 0]));
    }
    for c in conds {
        v.extend(c.clone());
    }
    v.extend(sub(b"ALED", &[]));
    v
}

/// `GetIsID(npc)` on the alias's reference.
fn is_id(npc: u32) -> Vec<u8> {
    ctda(EQ, 1.0, GET_IS_ID, npc, 0)
}

fn quest(id: u32, edid: &str, aliases: &[Vec<u8>]) -> Vec<u8> {
    scripted_quest(id, edid, &[], aliases)
}

fn scripted_quest(id: u32, edid: &str, scripts: &[&str], aliases: &[Vec<u8>]) -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr(edid));
    if !scripts.is_empty() {
        let list: Vec<_> = scripts.iter().map(|s| (*s, vec![])).collect();
        b.extend(sub(b"VMAD", &quest_vmad(&list, "", &[], id, &[])));
    }
    b.extend(sub(b"DNAM", &dnam(0)));
    b.extend(sub(b"NEXT", &[]));
    for a in aliases {
        b.extend(a.clone());
    }
    record(b"QUST", 0, id, &b)
}

/// A scene that begins with its quest and waits on a long timer.
fn scene(id: u32, quest: u32) -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr("StoryScene"));
    b.extend(sub(b"FNAM", &u(1)));
    b.extend(sub(b"HNAM", &[]));
    b.extend(sub(b"NAM0", &zstr("")));
    b.extend(sub(b"NEXT", &[]));
    b.extend(sub(b"NEXT", &[]));
    b.extend(sub(b"WNAM", &u(200)));
    b.extend(sub(b"HNAM", &[]));
    b.extend(sub(b"ANAM", &2u16.to_le_bytes()));
    b.extend(sub(b"NAM0", &zstr("")));
    b.extend(sub(b"ALID", &u(0)));
    b.extend(sub(b"INAM", &u(1)));
    b.extend(sub(b"SNAM", &u(0)));
    b.extend(sub(b"ENAM", &u(0)));
    b.extend(sub(b"SNAM", &100.0f32.to_le_bytes()));
    b.extend(sub(b"ANAM", &[]));
    b.extend(sub(b"PNAM", &u(quest)));
    b.extend(sub(b"INAM", &u(1)));
    record(b"SCEN", 0, id, &b)
}

fn smen(id: u32, code: &[u8; 4]) -> Vec<u8> {
    let b = [
        sub(b"PNAM", &u(0)),
        sub(b"SNAM", &u(0)),
        sub(b"CITC", &u(0)),
        sub(b"DNAM", &u(0)),
        sub(b"XNAM", &u(0)),
        sub(b"ENAM", code),
    ]
    .concat();
    record(b"SMEN", 0, id, &b)
}

fn conds(list: &[Vec<u8>]) -> Vec<u8> {
    let mut v = sub(b"CITC", &u(list.len() as u32));
    for c in list {
        v.extend(c.clone());
    }
    v
}

fn smbn(id: u32, parent: u32, previous: u32, list: &[Vec<u8>], flags: u32) -> Vec<u8> {
    let b = [
        sub(b"PNAM", &u(parent)),
        sub(b"SNAM", &u(previous)),
        conds(list),
        sub(b"DNAM", &u(flags)),
        sub(b"XNAM", &u(0)),
    ]
    .concat();
    record(b"SMBN", 0, id, &b)
}

/// A quest node: flags, max concurrent, quests to run, its quests with
/// hours until reset.
#[allow(clippy::too_many_arguments)]
fn smqn(
    id: u32,
    parent: u32,
    previous: u32,
    list: &[Vec<u8>],
    flags: u32,
    max: u32,
    run: u32,
    quests: &[(u32, f32)],
) -> Vec<u8> {
    let mut b = [
        sub(b"PNAM", &u(parent)),
        sub(b"SNAM", &u(previous)),
        conds(list),
        sub(b"DNAM", &u(flags)),
        sub(b"XNAM", &u(max)),
        sub(b"MNAM", &u(run)),
        sub(b"QNAM", &u(quests.len() as u32)),
    ]
    .concat();
    for (q, hours) in quests {
        b.extend(sub(b"NNAM", &u(*q)));
        if *hours > 0.0 {
            b.extend(sub(b"RNAM", &hours.to_le_bytes()));
        }
    }
    record(b"SMQN", 0, id, &b)
}

const RANDOM: u32 = 1;
const DO_ALL: u32 = 0x1_0000;
const SHARES: u32 = 0x2_0000;
const NUM: u32 = 0x4_0000;

/// A float setting.
fn gmst_f(name: &str, v: f32) -> Vec<u8> {
    record(
        b"GMST",
        0,
        0x0100_0900 + name.len() as u32,
        &[sub(b"EDID", &zstr(name)), sub(b"DATA", &v.to_le_bytes())].concat(),
    )
}

fn gmst_i(name: &str, v: i32) -> Vec<u8> {
    record(
        b"GMST",
        0,
        0x0100_0900 + name.len() as u32,
        &[sub(b"EDID", &zstr(name)), sub(b"DATA", &v.to_le_bytes())].concat(),
    )
}

/// The plugin: three actors, the quests and a tree under the actor
/// dialogue event given by `tree` (nodes under [`ROOT`]).
fn story_plugin(tree: &[Vec<u8>]) -> Vec<u8> {
    let mut f = tes4(0, 0, &["Test.esm"], None);
    let npc = |id, name: &str| record(b"NPC_", 0, id, &sub(b"EDID", &zstr(name)));
    let member = [u(GUILD), vec![0; 4]].concat();
    let alva = [sub(b"EDID", &zstr("Alva")), sub(b"SNAM", &member)].concat();
    f.extend(group(*b"FACT", 0, &record(b"FACT", 0, GUILD, &[])));
    let mut npcs = record(b"NPC_", 0, NPC_A, &alva);
    npcs.extend(npc(NPC_B, "Borg"));
    npcs.extend(npc(NPC_C, "Cade"));
    f.extend(group(*b"NPC_", 0, &npcs));
    let kw = |id, name: &str| record(b"KYWD", 0, id, &sub(b"EDID", &zstr(name)));
    let mut kws = kw(KW, "StoryKeyword");
    kws.extend(kw(OTHER_KW, "OtherKeyword"));
    f.extend(group(*b"KYWD", 0, &kws));
    // Conversations: every look finds one, once a second.
    let mut gm = gmst_f("fAISocialRadiusToTriggerConversation", 500.0);
    gm.extend(gmst_i("iAISocialDistanceToTriggerEvent", 200));
    gm.extend(gmst_f("fAISocialTimerForConversationsMin", 1.0));
    gm.extend(gmst_f("fAISocialTimerForConversationsMax", 1.0));
    gm.extend(gmst_f("fAISocialchanceForConversation", 100.0));
    f.extend(group(*b"GMST", 0, &gm));

    let adia = *b"ADIA";
    let mut quests = quest(
        Q_ONE,
        "ChatOne",
        &[
            event_alias(0, "Speaker", &adia, Some(b"R1"), &[is_id(NPC_A)]),
            event_alias(1, "Listener", &adia, Some(b"R2"), &[]),
        ],
    );
    quests.extend(quest(
        Q_TWO,
        "ChatTwo",
        &[
            event_alias(0, "Speaker", &adia, Some(b"R1"), &[is_id(NPC_B)]),
            event_alias(1, "Listener", &adia, Some(b"R2"), &[]),
        ],
    ));
    quests.extend(quest(
        Q_LOC,
        "ChatLoc",
        &[event_alias(0, "Speaker", &adia, Some(b"R1"), &[])]
            .into_iter()
            .chain([{
                // A location alias, filled with the first location.
                let mut v = sub(b"ALLS", &u(1));
                v.extend(sub(b"ALID", &zstr("Where")));
                v.extend(sub(b"FNAM", &u(0)));
                v.extend(sub(b"ALFE", &adia));
                v.extend(sub(b"ALFD", &[b'L', b'1', 0, 0]));
                v.extend(sub(b"ALED", &[]));
                v
            }])
            .collect::<Vec<_>>(),
    ));
    quests.extend(scripted_quest(
        Q_SCRIPT,
        "ScriptQuest",
        &["LaterScript"],
        &[event_alias(0, "Who", b"SCPT", Some(b"R1"), &[])],
    ));
    quests.extend(quest(
        Q_WRONG_KIND,
        "WrongKind",
        &[event_alias(0, "Who", b"CLOC", Some(b"R1"), &[])],
    ));
    quests.extend(quest(
        Q_NO_MEMBER,
        "NoMember",
        &[event_alias(0, "Who", &adia, None, &[])],
    ));
    quests.extend(quest(
        Q_ANY,
        "ChatAny",
        &[event_alias(0, "Speaker", &adia, Some(b"R1"), &[])],
    ));
    // `GetEventData GetIsID R1 B`, after `NEXT`.
    let r1_is_b = ctda(
        0,
        1.0,
        576,
        u32::from(u16::from_le_bytes(*b"R1")) << 16,
        NPC_B,
    );
    quests.extend(quest(Q_GATED, "Gated", &[r1_is_b]));
    // A location alias filled from a member of the change of location.
    let loc_alias = |id: u32, member: &[u8; 2], flags: u32, conds: &[Vec<u8>]| {
        let mut v = sub(b"ALLS", &u(id));
        v.extend(sub(b"ALID", &zstr("Place")));
        v.extend(sub(b"FNAM", &u(flags)));
        v.extend(sub(b"ALFE", b"CLOC"));
        v.extend(sub(b"ALFD", &[member[0], member[1], 0, 0]));
        for c in conds {
            v.extend(c.clone());
        }
        v.extend(sub(b"ALED", &[]));
        v
    };
    quests.extend(scripted_quest(
        Q_ARRIVE,
        "Arrive",
        &["ArriveScript"],
        &[
            loc_alias(0, b"L1", 2, &[]),
            // `GetIsID LOC`.
            loc_alias(1, b"L2", 0, &[is_id(LOC)]),
        ],
    ));
    let mut made = sub(b"ALST", &u(0));
    made.extend(sub(b"ALID", &zstr("Made")));
    made.extend(sub(b"FNAM", &u(0)));
    made.extend(sub(b"ALCO", &u(NPC_C)));
    made.extend(sub(b"ALCA", &u(0)));
    made.extend(sub(b"ALCL", &u(0)));
    made.extend(sub(b"ALED", &[]));
    quests.extend(quest(
        Q_HALF,
        "Half",
        &[made, loc_alias(1, b"L2", 0, &[is_id(LOC)])],
    ));
    // A matching alias with `GetInFaction GUILD`.
    let mut guild = sub(b"ALST", &u(0));
    guild.extend(sub(b"ALID", &zstr("Member")));
    guild.extend(sub(b"FNAM", &u(0)));
    // Either of two factions, the first of which nobody is in.
    guild.extend(ctda(EQ | 1, 1.0, 71, NOBODYS, 0));
    guild.extend(ctda(EQ, 1.0, 71, GUILD, 0));
    guild.extend(sub(b"ALED", &[]));
    quests.extend(quest(Q_GUILD, "Guild", &[guild]));
    let mut letter = sub(b"ALST", &u(0));
    letter.extend(sub(b"ALID", &zstr("Letter")));
    letter.extend(sub(b"FNAM", &u(0x8000)));
    letter.extend(sub(b"ALCO", &u(NPC_C)));
    letter.extend(sub(b"ALCA", &u(0)));
    letter.extend(sub(b"ALCL", &u(0)));
    letter.extend(sub(b"ALED", &[]));
    quests.extend(quest(Q_LETTER, "Letter", &[letter]));
    quests.extend(scripted_quest(
        Q_KILL,
        "Killed",
        &["KillScript"],
        &[
            event_alias(0, "Victim", b"KILL", Some(b"R1"), &[]),
            event_alias(1, "Killer", b"KILL", Some(b"R2"), &[]),
        ],
    ));
    f.extend(group(*b"QUST", 0, &quests));
    f.extend(group(*b"SCEN", 0, &scene(S_ONE, Q_ONE)));

    let mut nodes = smen(ROOT, b"ADIA");
    nodes.extend(smen(SCRIPT_ROOT, b"SCPT"));
    nodes.extend(smen(CLOC_ROOT, b"CLOC"));
    for n in tree {
        nodes.extend(n.clone());
    }
    // The records of each signature in their own group.
    let of = |sig: &[u8; 4]| -> Vec<u8> {
        let mut out = Vec::new();
        let mut at = 0;
        while at + 24 <= nodes.len() {
            let len = u32::from_le_bytes(nodes[at + 4..at + 8].try_into().unwrap()) as usize;
            if &nodes[at..at + 4] == sig {
                out.extend_from_slice(&nodes[at..at + 24 + len]);
            }
            at += 24 + len;
        }
        out
    };
    for sig in [b"SMEN", b"SMBN", b"SMQN"] {
        let body = of(sig);
        if !body.is_empty() {
            f.extend(group(*sig, 0, &body));
        }
    }

    let mute = sub(b"PKDT", &[0, 0, 0, 0, 18, 0, 0, 0, 0, 0, 0, 0]);
    f.extend(group(*b"PACK", 0, &record(b"PACK", 0, MUTE_PACKAGE, &mute)));
    let refs = [
        placed(b"ACHR", A, 0x400, NPC_A, [0.0; 3], None, None),
        placed(b"ACHR", B, 0x400, NPC_B, [60.0, 0.0, 0.0], None, None),
        placed(b"ACHR", C, 0x400, NPC_C, [5000.0, 0.0, 0.0], None, None),
    ]
    .concat();
    let label = 0x0100_0900u32.to_le_bytes();
    let mut contents = record(b"CELL", 0, 0x0100_0900, &sub(b"EDID", &zstr("Hall")));
    contents.extend(group(label, 6, &group(label, 8, &refs)));
    let subblock = group(0i32.to_le_bytes(), 3, &contents);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    let lctn = |id, name: &str| record(b"LCTN", 0, id, &sub(b"EDID", &zstr(name)));
    let mut locations = lctn(LOC, "Here");
    locations.extend(lctn(LOC_B, "There"));
    f.extend(group(*b"LCTN", 0, &locations));
    for (id, edid, location) in [
        (AT_LOC, "AtLoc", Some(LOC)),
        (AT_LOC_B, "AtLocB", Some(LOC_B)),
        (NOWHERE, "Nowhere", None),
    ] {
        let mut b = sub(b"EDID", &zstr(edid));
        if let Some(l) = location {
            b.extend(sub(b"XLCN", &u(l)));
        }
        let block = group(0i32.to_le_bytes(), 3, &record(b"CELL", 0, id, &b));
        f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &block)));
    }
    f
}

fn fresh(tree: &[Vec<u8>]) -> Runtime {
    let world = world_of(vec![
        ("Test.esm", plugin()),
        ("Story.esp", story_plugin(tree)),
    ]);
    let mut src = MemorySource::default();
    for s in library().iter().chain(game_scripts().iter()) {
        src.insert(s.name(), s.build());
    }
    let arrived = arrive_script();
    src.insert(arrived.name(), arrived.build());
    let killed = kill_script();
    src.insert(killed.name(), killed.build());
    let mut rt = Runtime::new(world, src, sky_papyrus::MemoryLog::default());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt.take_messages();
    rt
}

fn chat(a: u32, b: u32) -> StoryEvent {
    let mut e = StoryEvent::new(EVENT_ACTOR_DIALOGUE);
    e.refs = [Some(own(a)), Some(own(b))];
    e
}

fn running(rt: &Runtime, q: u32) -> bool {
    rt.quest(own(q)).is_some_and(|s| s.running)
}

/// A quest node under the event node with everything else default.
fn quests_node(quests: &[(u32, f32)]) -> Vec<Vec<u8>> {
    vec![smqn(N0, ROOT, 0, &[], 0, 0, 0, quests)]
}

// ------------------------------------------------------------- aliases

#[test]
fn aliases_fill_from_the_event_members_and_conditions_pick_the_quest() {
    let mut rt = fresh(&[]);
    // Directly, there is no event: the aliases do not fill.
    assert!(!rt.start_quest(own(Q_ONE)));
    assert!(!running(&rt, Q_ONE));

    // With the event: R1 and R2 fill the aliases.
    assert!(rt.start_quest_with_event(own(Q_ONE), &chat(A, B)));
    assert_eq!(rt.alias_ref(own(Q_ONE), 0), Some(own(A)));
    assert_eq!(rt.alias_ref(own(Q_ONE), 1), Some(own(B)));
    assert_eq!(rt.quest_story_event(own(Q_ONE)), Some(chat(A, B)));
    // The scene of the quest began with it.
    assert!(rt.scene_playing(own(S_ONE)));
    // Stopped: the event is forgotten.
    rt.stop_quest(own(Q_ONE));
    assert_eq!(rt.quest_story_event(own(Q_ONE)), None);
    assert_eq!(rt.alias_ref(own(Q_ONE), 0), None);

    // The match conditions of the alias still apply: R1 must be Alva.
    assert!(!rt.start_quest_with_event(own(Q_ONE), &chat(B, A)));
    assert!(!running(&rt, Q_ONE));
    assert_eq!(
        rt.quest_story_event(own(Q_ONE)),
        None,
        "a refusal keeps nothing"
    );
}

#[test]
fn location_aliases_take_a_location_member_and_references_a_reference_one() {
    let mut rt = fresh(&[]);
    let mut e = chat(A, B);
    e.locations[0] = Some(own(LOC));
    assert!(rt.start_quest_with_event(own(Q_LOC), &e));
    assert_eq!(rt.alias_ref(own(Q_LOC), 0), Some(own(A)));
    assert_eq!(rt.alias_location(own(Q_LOC), 1), Some(own(LOC)));
    // Without the location the alias that wants it cannot fill.
    rt.stop_quest(own(Q_LOC));
    assert!(!rt.start_quest_with_event(own(Q_LOC), &chat(A, B)));
}

#[test]
fn an_event_of_another_kind_or_an_alias_without_a_member_fills_nothing() {
    let mut rt = fresh(&[]);
    // A CLOC quest does not take an ADIA event.
    assert!(!rt.start_quest_with_event(own(Q_WRONG_KIND), &chat(A, B)));
    let mut cloc = chat(A, B);
    cloc.kind = *b"CLOC";
    assert!(rt.start_quest_with_event(own(Q_WRONG_KIND), &cloc));
    // `ALFE` without `ALFD`.
    assert!(!rt.start_quest_with_event(own(Q_NO_MEMBER), &chat(A, B)));
    // A member the event does not have (R2 empty).
    let mut one = chat(A, B);
    one.refs[1] = None;
    assert!(!rt.start_quest_with_event(own(Q_ONE), &one));
}

#[test]
fn a_dead_actor_is_not_taken_by_an_event_alias() {
    let mut rt = fresh(&[]);
    rt.kill_outright(own(B), None);
    // R2 is dead and the alias does not allow dead references.
    assert!(!rt.start_quest_with_event(own(Q_ONE), &chat(A, B)));
}

// ---------------------------------------------------------------- tree

#[test]
fn an_event_walks_to_a_quest_node_and_starts_the_first_quest_that_fills() {
    let mut rt = fresh(&quests_node(&[(Q_ONE, 0.0), (Q_TWO, 0.0)]));
    // A and B: the first quest fills.
    assert_eq!(rt.send_story_event(chat(A, B)), [own(Q_ONE)]);
    assert!(running(&rt, Q_ONE) && !running(&rt, Q_TWO));
    assert!(rt.scene_playing(own(S_ONE)));
    rt.stop_quest(own(Q_ONE));
    // B and A: the first cannot (R1 must be A), the second can.
    assert_eq!(rt.send_story_event(chat(B, A)), [own(Q_TWO)]);
    rt.stop_quest(own(Q_TWO));
    // C starts neither.
    assert!(rt.send_story_event(chat(C, A)).is_empty());
    // An event nothing is listening to.
    let mut other = chat(A, B);
    other.kind = *b"KILL";
    assert!(rt.send_story_event(other).is_empty());
}

#[test]
fn node_conditions_read_the_event_and_a_failing_node_hides_its_children() {
    // A branch for R1 = Alva only (GetEventData GetIsID R1), with the
    // quests inside, then a second node for anything.
    let gate = ctda(EQ, 1.0, GET_EVENT_DATA, R1 << 16, NPC_A);
    let tree = vec![
        smbn(N0, ROOT, 0, &[gate], 0),
        smqn(N0 + 1, N0, 0, &[], 0, 0, 0, &[(Q_TWO, 0.0)]),
        smqn(N0 + 2, ROOT, N0, &[], 0, 0, 0, &[(Q_ANY, 0.0)]),
    ];
    let mut rt = fresh(&tree);
    // R1 = Borg: the branch fails whatever is inside; the next node runs.
    assert_eq!(rt.send_story_event(chat(B, A)), [own(Q_ANY)]);
    rt.stop_quest(own(Q_ANY));
    // R1 = Alva: the branch passes but Q_TWO wants Borg; the event goes
    // on to the next sibling.
    assert_eq!(rt.send_story_event(chat(A, B)), [own(Q_ANY)]);
}

#[test]
fn run_on_event_data_conditions_gate_a_node() {
    let on_r1 = ctda_on(EQ, 1.0, GET_IS_ID, NPC_B, 0, 7, 0, R1 as i32);
    let tree = vec![smqn(N0, ROOT, 0, &[on_r1], 0, 0, 0, &[(Q_ANY, 0.0)])];
    let mut rt = fresh(&tree);
    assert!(rt.send_story_event(chat(A, B)).is_empty());
    assert_eq!(rt.send_story_event(chat(B, A)), [own(Q_ANY)]);
}

#[test]
fn an_event_is_consumed_by_the_node_that_starts_a_quest_unless_it_shares_it() {
    // Two nodes; the first starts Q_ANY.
    let alone = vec![
        smqn(N0, ROOT, 0, &[], 0, 0, 0, &[(Q_ANY, 0.0)]),
        smqn(N0 + 1, ROOT, N0, &[], 0, 0, 0, &[(Q_ONE, 0.0)]),
    ];
    let mut rt = fresh(&alone);
    assert_eq!(rt.send_story_event(chat(A, B)), [own(Q_ANY)]);
    // The node that shares the event lets the next one run.
    let shared = vec![
        smqn(N0, ROOT, 0, &[], SHARES, 0, 0, &[(Q_ANY, 0.0)]),
        smqn(N0 + 1, ROOT, N0, &[], 0, 0, 0, &[(Q_ONE, 0.0)]),
    ];
    let mut rt = fresh(&shared);
    assert_eq!(rt.send_story_event(chat(A, B)), [own(Q_ANY), own(Q_ONE)]);
}

#[test]
fn a_node_with_num_quests_starts_up_to_that_many() {
    let tree = vec![smqn(
        N0,
        ROOT,
        0,
        &[],
        NUM,
        0,
        2,
        &[(Q_TWO, 0.0), (Q_ONE, 0.0), (Q_ANY, 0.0)],
    )];
    let mut rt = fresh(&tree);
    // Q_TWO does not fill for A; the other two do and that is all it runs.
    assert_eq!(rt.send_story_event(chat(A, B)), [own(Q_ONE), own(Q_ANY)]);
}

#[test]
fn max_concurrent_stops_a_node_that_has_that_many_running() {
    let tree = vec![smqn(
        N0,
        ROOT,
        0,
        &[],
        0,
        1,
        0,
        &[(Q_ONE, 0.0), (Q_ANY, 0.0)],
    )];
    let mut rt = fresh(&tree);
    assert_eq!(rt.send_story_event(chat(A, B)), [own(Q_ONE)]);
    // One of the node's quests runs: no other starts from it.
    assert!(rt.send_story_event(chat(A, B)).is_empty());
    rt.stop_quest(own(Q_ONE));
    assert_eq!(rt.send_story_event(chat(A, B)), [own(Q_ONE)]);
}

#[test]
fn hours_until_reset_keep_a_quest_from_starting_again_too_soon() {
    // Stored as the Creation Kit's hours times 24: 576 is 24 hours.
    let tree = quests_node(&[(Q_ONE, 576.0)]);
    let mut rt = fresh(&tree);
    assert_eq!(rt.send_story_event(chat(A, B)), [own(Q_ONE)]);
    rt.stop_quest(own(Q_ONE));
    assert!(rt.send_story_event(chat(A, B)).is_empty(), "just ran");
    // Twenty-three game hours later: still waiting; past the day: again.
    rt.advance_time(Duration::from_secs(1), false, 23.0);
    assert!(rt.send_story_event(chat(A, B)).is_empty());
    rt.advance_time(Duration::from_secs(1), false, 1.5);
    assert_eq!(rt.send_story_event(chat(A, B)), [own(Q_ONE)]);
}

#[test]
fn a_node_of_quests_that_never_start_does_not_outlast_the_budget() {
    // The attempts count like nodes: with 4095 quests that cannot fill
    // before it, the last of the 4096 read is out of budget.
    let mut quests = vec![(Q_WRONG_KIND, 0.0); 4095];
    quests.push((Q_ONE, 0.0));
    let tree = quests_node(&quests);
    let mut rt = fresh(&tree);
    assert!(rt.send_story_event(chat(A, B)).is_empty());
    // With room to spare it does start.
    quests.drain(..4000);
    let mut rt = fresh(&quests_node(&quests));
    assert_eq!(rt.send_story_event(chat(A, B)), [own(Q_ONE)]);
}

#[test]
fn a_quest_that_already_runs_keeps_the_event_it_started_with() {
    let mut rt = fresh(&[]);
    assert!(rt.start_quest_with_event(own(Q_ANY), &chat(A, B)));
    assert!(rt.start_quest_with_event(own(Q_ANY), &chat(B, A)));
    let e = rt.quest_story_event(own(Q_ANY)).expect("event");
    assert_eq!(e.refs, [Some(own(A)), Some(own(B))]);
}

#[test]
fn do_all_before_repeating_runs_each_quest_once_a_round() {
    let tree = vec![smqn(
        N0,
        ROOT,
        0,
        &[],
        DO_ALL,
        0,
        0,
        &[(Q_ONE, 0.0), (Q_ANY, 0.0)],
    )];
    let mut rt = fresh(&tree);
    let mut order = Vec::new();
    for _ in 0..4 {
        let started = rt.send_story_event(chat(A, B));
        assert_eq!(started.len(), 1);
        order.push(started[0]);
        rt.stop_quest(started[0]);
    }
    // Both before either again.
    assert_eq!(order[0], own(Q_ONE));
    assert_eq!(order[1], own(Q_ANY));
    assert_eq!(order[2], own(Q_ONE));
    assert_eq!(order[3], own(Q_ANY));
}

/// `ClearSkiesQuest` is such a one: it has no alias, and its node no
/// condition, so only this keeps every script event from starting it.
#[test]
fn a_quests_own_event_conditions_are_asked_before_the_story_manager_starts_it() {
    let tree = vec![smqn(
        N0,
        ROOT,
        0,
        &[],
        0,
        0,
        0,
        &[(Q_GATED, 0.0), (Q_ANY, 0.0)],
    )];
    let mut rt = fresh(&tree);
    assert_eq!(rt.send_story_event(chat(A, B)), [own(Q_ANY)]);
    rt.stop_quest(own(Q_ANY));
    assert_eq!(rt.send_story_event(chat(B, A)), [own(Q_GATED)]);
}

#[test]
fn a_random_node_picks_among_its_quests_and_repeats_with_the_same_seed() {
    let tree = vec![smqn(
        N0,
        ROOT,
        0,
        &[],
        RANDOM,
        0,
        0,
        &[(Q_ONE, 0.0), (Q_ANY, 0.0)],
    )];
    let run = |tree: &[Vec<u8>]| {
        let mut rt = fresh(tree);
        let mut seen = Vec::new();
        for _ in 0..12 {
            let s = rt.send_story_event(chat(A, B));
            seen.push(s[0]);
            rt.stop_quest(s[0]);
        }
        seen
    };
    let a = run(&tree);
    assert!(a.contains(&own(Q_ONE)) && a.contains(&own(Q_ANY)), "{a:?}");
    assert_eq!(a, run(&tree), "reproducible");
}

#[test]
fn children_come_in_the_order_of_their_sibling_links_not_of_their_ids() {
    // Written third-first: the ids say Q_ONE's node is last, the links say
    // it is first.
    let tree = vec![
        smqn(N0 + 2, ROOT, N0 + 1, &[], 0, 0, 0, &[(Q_TWO, 0.0)]),
        smqn(N0 + 1, ROOT, N0, &[], 0, 0, 0, &[(Q_ANY, 0.0)]),
        smqn(N0, ROOT, 0, &[], 0, 0, 0, &[(Q_ONE, 0.0)]),
    ];
    let mut rt = fresh(&tree);
    assert_eq!(rt.send_story_event(chat(A, B)), [own(Q_ONE)]);
    rt.stop_quest(own(Q_ONE));
    // R1 = B: the first node's quest does not fill, the second's does.
    assert_eq!(rt.send_story_event(chat(B, A)), [own(Q_ANY)]);
}

#[test]
fn a_hostile_tree_is_walked_once_and_ends() {
    // Branches that are each other's parent hang off nothing; a node that
    // is its own sibling is still reached; a quest node with a missing
    // quest does nothing.
    let tree = vec![
        smbn(N0, N0 + 1, 0, &[], 0),
        smbn(N0 + 1, N0, 0, &[], 0),
        smbn(N0 + 2, ROOT, N0 + 2, &[], 0),
        smqn(N0 + 3, N0 + 2, 0, &[], 0, 0, 0, &[(0x0100_0DFF, 0.0)]),
    ];
    let mut rt = fresh(&tree);
    assert!(rt.send_story_event(chat(A, B)).is_empty());
}

// --------------------------------------------------------------- script

#[test]
fn send_story_event_from_a_script_reaches_the_script_event_nodes() {
    let kw_cond = ctda(EQ, 1.0, GET_EVENT_DATA, 0x314B << 16, KW);
    let tree = vec![smqn(
        N0,
        SCRIPT_ROOT,
        0,
        &[kw_cond],
        0,
        0,
        0,
        &[(Q_SCRIPT, 0.0)],
    )];
    let mut rt = fresh(&tree);
    let obj = |id: u32, class: &str| ObjRef::new(form_handle(own(id)), class);
    let val = |id: u32, class: &str| Value::Object(obj(id, class));
    // Another keyword: the node's condition fails.
    call(
        &mut rt,
        obj(OTHER_KW, "Keyword"),
        "SendStoryEvent",
        vec![
            Value::None,
            val(A, "ObjectReference"),
            Value::None,
            Value::Int(0),
            Value::Int(0),
        ],
    );
    assert!(!running(&rt, Q_SCRIPT));
    call(
        &mut rt,
        obj(KW, "Keyword"),
        "SendStoryEvent",
        vec![
            Value::None,
            val(A, "ObjectReference"),
            Value::None,
            Value::Int(0),
            Value::Int(0),
        ],
    );
    assert!(running(&rt, Q_SCRIPT));
    assert_eq!(rt.alias_ref(own(Q_SCRIPT), 0), Some(own(A)));
    let e = rt.quest_story_event(own(Q_SCRIPT)).expect("event");
    assert_eq!((e.kind, e.keyword), (EVENT_SCRIPT, Some(own(KW))));
}

#[test]
fn send_story_event_and_wait_says_whether_a_quest_started() {
    let kw_cond = ctda(EQ, 1.0, GET_EVENT_DATA, 0x314B << 16, KW);
    let tree = vec![smqn(
        N0,
        SCRIPT_ROOT,
        0,
        &[kw_cond],
        0,
        0,
        0,
        &[(Q_SCRIPT, 0.0)],
    )];
    let mut rt = fresh(&tree);
    let obj = |id: u32, class: &str| ObjRef::new(form_handle(own(id)), class);
    let args = || {
        vec![
            Value::None,
            Value::Object(obj(A, "ObjectReference")),
            Value::None,
            Value::Int(0),
            Value::Int(0),
        ]
    };
    let other = call(
        &mut rt,
        obj(OTHER_KW, "Keyword"),
        "SendStoryEventAndWait",
        args(),
    );
    assert!(matches!(other, Value::Bool(false)), "{other:?}");
    assert!(!running(&rt, Q_SCRIPT));
    let hit = call(&mut rt, obj(KW, "Keyword"), "SendStoryEventAndWait", args());
    assert!(matches!(hit, Value::Bool(true)), "{hit:?}");
    assert!(running(&rt, Q_SCRIPT));
}

/// The quest is reset before the caller goes on, so what it writes to it
/// next stays.
#[test]
fn what_is_written_after_send_story_event_and_wait_stays() {
    let kw_cond = ctda(EQ, 1.0, GET_EVENT_DATA, 0x314B << 16, KW);
    let tree = vec![smqn(
        N0,
        SCRIPT_ROOT,
        0,
        &[kw_cond],
        0,
        0,
        0,
        &[(Q_SCRIPT, 0.0)],
    )];
    let mut rt = fresh(&tree);
    let obj = |id: u32, class: &str| Value::Object(ObjRef::new(form_handle(own(id)), class));
    call_static(
        &mut rt,
        "Starter",
        "Story",
        vec![
            obj(KW, "Keyword"),
            obj(A, "ObjectReference"),
            obj(Q_SCRIPT, "LaterScript"),
        ],
    );
    assert!(running(&rt, Q_SCRIPT));
    let mine = rt
        .vm()
        .get_variable(form_handle(own(Q_SCRIPT)), "LaterScript", "::Mine_var");
    assert_eq!(mine.map(|v| v.to_int()), Some(5));
}

// -------------------------------------------------------------- social

fn near(actor: u32, distance: f32, at: f32, mood: Mood) -> Nearby {
    Nearby {
        actor: own(actor),
        distance,
        sees_player: false,
        mood,
        at: [at, 0.0, 0.0],
        overrides: Default::default(),
    }
}

#[test]
fn two_calm_neighbours_near_the_player_start_a_conversation_when_the_timer_runs_out() {
    let mut rt = fresh(&quests_node(&[(Q_ANY, 0.0)]));
    let s = rt.social_settings();
    assert_eq!(
        (s.radius, s.distance, s.timer, s.chance),
        (500.0, 200.0, (1.0, 1.0), 100.0)
    );
    let list = [
        near(A, 100.0, 0.0, Mood::Calm),
        near(B, 120.0, 60.0, Mood::Calm),
        near(C, 400.0, 5000.0, Mood::Calm),
    ];
    // The first look arms the timer; half a second is not enough.
    rt.ambient_update(0.5, &list);
    assert!(!running(&rt, Q_ANY));
    rt.ambient_update(0.6, &list);
    assert!(!running(&rt, Q_ANY));
    rt.ambient_update(0.6, &list);
    assert!(running(&rt, Q_ANY));
    // Whoever spoke first, the pair is A and B: C stands too far away.
    let e = rt.quest_story_event(own(Q_ANY)).expect("event");
    assert_eq!(e.kind, EVENT_ACTOR_DIALOGUE);
    let pair: std::collections::BTreeSet<_> = e.refs.iter().flatten().copied().collect();
    assert_eq!(pair, [own(A), own(B)].into());
}

#[test]
fn nobody_talks_when_the_actors_are_far_apart_fighting_or_alone() {
    let mut rt = fresh(&quests_node(&[(Q_ANY, 0.0)]));
    let sets: [Vec<Nearby>; 4] = [
        // Too far from each other.
        vec![
            near(A, 100.0, 0.0, Mood::Calm),
            near(C, 100.0, 5000.0, Mood::Calm),
        ],
        // One fights.
        vec![
            near(A, 100.0, 0.0, Mood::Calm),
            near(B, 100.0, 60.0, Mood::Combat),
        ],
        // Too far from the player.
        vec![
            near(A, 900.0, 0.0, Mood::Calm),
            near(B, 900.0, 60.0, Mood::Calm),
        ],
        // One of them.
        vec![near(A, 100.0, 0.0, Mood::Calm)],
    ];
    for list in &sets {
        for _ in 0..6 {
            rt.ambient_update(1.0, list);
        }
        assert!(!running(&rt, Q_ANY));
    }
}

// --------------------------------------------------------------- saves

#[test]
fn a_package_without_random_conversations_keeps_its_actor_out_of_them() {
    let mut rt = fresh(&quests_node(&[(Q_ANY, 0.0)]));
    rt.package_changed(own(B), None, Some(own(MUTE_PACKAGE)));
    let list = [
        near(A, 100.0, 0.0, Mood::Calm),
        near(B, 120.0, 60.0, Mood::Calm),
    ];
    for _ in 0..8 {
        rt.ambient_update(1.0, &list);
    }
    assert!(!running(&rt, Q_ANY));
}

#[test]
fn what_the_story_manager_remembers_is_saved_and_a_load_clears_the_session() {
    let tree = vec![smqn(
        N0,
        ROOT,
        0,
        &[],
        DO_ALL,
        0,
        0,
        &[(Q_ONE, 24.0), (Q_ANY, 24.0)],
    )];
    let mut rt = fresh(&tree);
    assert_eq!(rt.send_story_event(chat(A, B)), [own(Q_ONE)]);
    rt.stop_quest(own(Q_ONE));
    assert_eq!(rt.send_story_event(chat(A, B)), [own(Q_ANY)]);
    let snap = rt.snapshot();
    assert_eq!(snap.story.started.len(), 2);
    assert_eq!(snap.story.rounds.len(), 0, "the round is complete");
    assert_eq!(snap.story.events.len(), 1, "Q_ANY runs");
    snap.story.check().expect("what it writes it may read");

    // A runtime of the same plugins that loads the save remembers: the
    // quests are still cooling down and the running one keeps its event.
    let mut other = fresh(&tree);
    other.restore(&snap);
    assert!(running(&other, Q_ANY));
    assert_eq!(other.quest_story_event(own(Q_ANY)), Some(chat(A, B)));
    other.stop_quest(own(Q_ANY));
    assert!(
        other.send_story_event(chat(A, B)).is_empty(),
        "both cooling down"
    );
    assert_eq!(other.snapshot().story.started, snap.story.started);

    // A save of a quest that no longer runs keeps no event of it.
    let mut stale = snap.clone();
    stale.quests.retain(|(q, _)| *q != own(Q_ANY));
    let mut third = fresh(&tree);
    third.restore(&stale);
    assert_eq!(third.quest_story_event(own(Q_ANY)), None);
}

#[test]
fn the_snapshot_check_refuses_hostile_values() {
    use sky_runtime::story::{MAX_SAVED, StorySnapshot};
    let ok = StorySnapshot {
        started: vec![(own(1), 5.0), (own(2), 6.0)],
        rounds: vec![(own(10), vec![own(1), own(2)])],
        events: vec![(own(1), chat(A, B))],
    };
    assert!(ok.check().is_ok());
    let mut s = ok.clone();
    s.started = vec![(own(2), 5.0), (own(1), 6.0)];
    assert!(s.check().is_err(), "out of order");
    let mut s = ok.clone();
    s.started = vec![(own(1), 5.0), (own(1), 6.0)];
    assert!(s.check().is_err(), "twice");
    let mut s = ok.clone();
    s.started[0].1 = f64::NAN;
    assert!(s.check().is_err(), "not a number");
    let mut s = ok.clone();
    s.rounds[0].1 = vec![own(2), own(1)];
    assert!(s.check().is_err(), "a round out of order");
    let mut s = ok.clone();
    s.started = (0..=MAX_SAVED as u32).map(|i| (own(i + 1), 0.0)).collect();
    assert!(s.check().is_err(), "too many");
}

// ---------------------------------------------------- change of location

/// Traces what `OnStoryChangeLocation` says.
fn arrive_script() -> Script {
    let code = "Cast ::s a\nCast ::t b\nStrCat ::s ::s \" \" \nStrCat ::s ::s ::t\n\
                Cast ::t c\nStrCat ::s ::s \" \"\nStrCat ::s ::s ::t\n\
                CallStatic Debug Trace ::NoneVar ::s 0";
    let f = sky_papyrus::testutil::Func::new("None")
        .params(&[
            ("a", "ObjectReference"),
            ("b", "Location"),
            ("c", "Location"),
        ])
        .locals(&[("::NoneVar", "None"), ("::s", "String"), ("::t", "String")])
        .code(code);
    Script::new("ArriveScript")
        .extends("Quest")
        .func("", "OnStoryChangeLocation", f)
}

fn kill_script() -> Script {
    let code = "Cast ::s c\nCast ::t d\nStrCat ::s ::s \" \" \nStrCat ::s ::s ::t\n\
                CallStatic Debug Trace ::NoneVar ::s 0";
    let f = sky_papyrus::testutil::Func::new("None")
        .params(&[
            ("a", "ObjectReference"),
            ("b", "ObjectReference"),
            ("l", "Location"),
            ("c", "Int"),
            ("d", "Int"),
        ])
        .locals(&[("::NoneVar", "None"), ("::s", "String"), ("::t", "String")])
        .code(code);
    Script::new("KillScript")
        .extends("Quest")
        .func("", "OnStoryKillActor", f)
}

#[test]
fn a_death_is_told_with_who_died_and_who_killed() {
    let tree = [
        smen(KILL_ROOT, b"KILL"),
        smqn(N0, KILL_ROOT, 0, &[], 0, 0, 0, &[(Q_KILL, 0.0)]),
    ];
    let mut rt = fresh(&tree);
    let player = rt.player();
    assert!(rt.kill(own(B), Some(player)));
    rt.run_ops(1_000_000);
    assert!(running(&rt, Q_KILL));
    assert_eq!(rt.alias_ref(own(Q_KILL), 0), Some(own(B)));
    assert_eq!(rt.alias_ref(own(Q_KILL), 1), Some(player));
    let e = rt.quest_story_event(own(Q_KILL)).expect("the event");
    assert_eq!((e.kind, e.refs), (*b"KILL", [Some(own(B)), Some(player)]));
    let told = rt
        .take_messages()
        .into_iter()
        .any(|m| matches!(m, sky_runtime::Message::Trace { text, .. } if text.trim() == "1 0"));
    assert!(
        told,
        "OnStoryKillActor: a murder not reported, acquaintance"
    );
}

fn arrive(flags: u32, quests: &[(u32, f32)]) -> Vec<Vec<u8>> {
    vec![smqn(N0, CLOC_ROOT, 0, &[], flags, 0, 0, quests)]
}

fn enter(rt: &mut Runtime, cell: u32) {
    rt.set_player_cell(Some(own(cell)));
    rt.run_ops(1_000_000);
}

#[test]
fn a_change_of_the_players_location_is_sent_once_with_old_and_new() {
    let mut rt = fresh(&arrive(0, &[(Q_ARRIVE, 0.0)]));
    // The first cell of a session is no change.
    enter(&mut rt, AT_LOC);
    assert!(!running(&rt, Q_ARRIVE), "he was nowhere before");
    enter(&mut rt, AT_LOC_B);
    assert!(!running(&rt, Q_ARRIVE), "the new location is another");
    enter(&mut rt, AT_LOC);
    let told: Vec<_> = rt
        .take_messages()
        .into_iter()
        .filter_map(|m| match m {
            sky_runtime::Message::Trace { text, .. } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(told.len(), 1, "{told:?}");
    let [old, new] = [LOC_B, LOC].map(|l| format!("({:08X})", own(l).0));
    let (a, b) = (told[0].find(&old), told[0].find(&new));
    assert!(a.is_some() && a < b, "{told:?}");
    let player = GlobalFormId::new(0, PLAYER);
    let event = rt.quest_story_event(own(Q_ARRIVE)).expect("started");
    assert_eq!(event.kind, EVENT_CHANGE_LOCATION);
    assert_eq!(event.refs, [Some(player), None]);
    assert_eq!(event.locations, [Some(own(LOC_B)), Some(own(LOC))]);
    assert_eq!(rt.alias_location(own(Q_ARRIVE), 0), Some(own(LOC_B)));
    assert_eq!(rt.alias_location(own(Q_ARRIVE), 1), Some(own(LOC)));
    // The same location again is no change.
    rt.stop_quest(own(Q_ARRIVE));
    enter(&mut rt, AT_LOC);
    assert!(!running(&rt, Q_ARRIVE));
}

#[test]
fn a_load_sends_no_change_of_location() {
    let mut rt = fresh(&arrive(0, &[(Q_ARRIVE, 0.0)]));
    enter(&mut rt, AT_LOC_B);
    let save = rt.snapshot();
    // Loaded over a game whose player is somewhere else.
    enter(&mut rt, NOWHERE);
    rt.restore(&save);
    enter(&mut rt, AT_LOC_B);
    assert!(
        !running(&rt, Q_ARRIVE),
        "the host says where the save had him"
    );
}

#[test]
fn a_hundred_changes_with_a_quest_that_cannot_start_leave_nothing() {
    let mut rt = fresh(&arrive(0, &[(Q_HALF, 0.0)]));
    // Never in `LOC`: the second alias never fills.
    enter(&mut rt, AT_LOC_B);
    enter(&mut rt, NOWHERE);
    let first = rt.snapshot();
    for i in 0..100 {
        enter(&mut rt, if i % 2 == 0 { AT_LOC_B } else { NOWHERE });
    }
    let last = rt.snapshot();
    assert!(!running(&rt, Q_HALF));
    assert_eq!(last.refused_quests, first.refused_quests);
    assert_eq!(last.refused_quests.len(), 1);
    assert_eq!(last.created_refs, first.created_refs);
    assert_eq!(last.refs.len(), first.refs.len());
}

#[test]
fn an_alias_of_a_factions_member_follows_who_is_in_it() {
    let mut rt = fresh(&[]);
    assert!(rt.start_quest(own(Q_GUILD)));
    assert_eq!(rt.alias_ref(own(Q_GUILD), 0), Some(own(A)));
    rt.stop_quest(own(Q_GUILD));
    // A joins no more, B does: what the records say is not the last word.
    let actor = |id| ObjRef::new(form_handle(own(id)), "Actor");
    let guild = Value::Object(ObjRef::new(form_handle(own(GUILD)), "Faction"));
    call(&mut rt, actor(A), "RemoveFromFaction", vec![guild.clone()]);
    call(&mut rt, actor(B), "AddToFaction", vec![guild]);
    assert!(rt.start_quest(own(Q_GUILD)));
    assert_eq!(rt.alias_ref(own(Q_GUILD), 0), Some(own(B)));
}

#[test]
fn a_stopping_quest_takes_back_what_nobody_can_have_seen() {
    let mut rt = fresh(&[]);
    assert!(rt.start_quest(own(Q_LETTER)));
    let letter = rt.alias_ref(own(Q_LETTER), 0).expect("made");
    let kept = |rt: &mut Runtime| rt.snapshot().refs.iter().any(|r| r.id == letter);
    assert!(kept(&mut rt));
    rt.stop_quest(own(Q_LETTER));
    assert!(!kept(&mut rt), "disabled and held by nobody");
    // Enabled, it has been seen: it stays.
    assert!(rt.start_quest(own(Q_LETTER)));
    let letter = rt.alias_ref(own(Q_LETTER), 0).expect("made");
    let object = ObjRef::new(form_handle(letter), "ObjectReference");
    call(&mut rt, object, "Enable", vec![]);
    rt.stop_quest(own(Q_LETTER));
    assert!(rt.snapshot().refs.iter().any(|r| r.id == letter));
}

#[test]
fn what_a_change_of_location_started_loads_as_it_was() {
    let tree = arrive(0, &[(Q_ARRIVE, 0.0)]);
    let mut rt = fresh(&tree);
    enter(&mut rt, AT_LOC_B);
    enter(&mut rt, AT_LOC);
    assert!(rt.start_quest(own(Q_LETTER)));
    let letter = rt.alias_ref(own(Q_LETTER), 0).expect("made");
    let save = rt.snapshot();
    let mut loaded = fresh(&tree);
    loaded.restore(&save);
    enter(&mut loaded, AT_LOC);
    assert!(running(&loaded, Q_ARRIVE));
    assert_eq!(
        loaded.quest_story_event(own(Q_ARRIVE)),
        rt.quest_story_event(own(Q_ARRIVE))
    );
    let told = loaded.take_messages();
    assert!(
        !told
            .iter()
            .any(|m| matches!(m, sky_runtime::Message::Trace { .. })),
        "not told again: {told:?}"
    );
    loaded.stop_quest(own(Q_LETTER));
    assert!(!loaded.snapshot().refs.iter().any(|r| r.id == letter));
}

#[test]
fn what_a_stopping_quest_takes_back_is_out_of_the_world() {
    let mut rt = fresh(&[]);
    assert!(rt.start_quest(own(Q_LETTER)));
    let made = rt.alias_ref(own(Q_LETTER), 0).expect("made");
    let object = ObjRef::new(form_handle(made), "ObjectReference");
    call(&mut rt, object.clone(), "Enable", vec![]);
    rt.take_changed_references();
    assert!(rt.is_shown(made));
    // As the last stage of MQ104 does: disabled, and the quest stops
    // before the host has looked.
    call(&mut rt, object, "Disable", vec![]);
    rt.stop_quest(own(Q_LETTER));
    assert!(rt.take_changed_references().contains(&made));
    assert!(!rt.is_shown(made), "the host takes it out");
}
