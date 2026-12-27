//! Dialogue selection over a synthetic plugin: greetings, the topic list,
//! say-once and random responses, links, fragments and the natives.
use crate::common;

use common::*;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::testutil::Script;
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_records::dialogue::{
    BRANCH_BLOCKING, BRANCH_EXCLUSIVE, BRANCH_TOP_LEVEL, INFO_FORCE_SUBTITLE, INFO_GOODBYE,
    INFO_INVISIBLE_CONTINUE, INFO_RANDOM, INFO_RANDOM_END, INFO_SAY_ONCE, INFO_WALK_AWAY,
    INFO_WALK_AWAY_INVISIBLE,
};
use sky_runtime::ambient::{Mood, Nearby};
use sky_runtime::{DialogueLine, DialogueText, Runtime, form_handle};
use std::time::Duration;

const VOICE: u32 = 0x0100_0810;
const KEEPER_NPC: u32 = 0x0100_0820;
const GUARD_NPC: u32 = 0x0100_0821;
const KEEPER: u32 = 0x0100_0A20;
const GUARD: u32 = 0x0100_0A21;

const Q_GENERIC: u32 = 0x0100_0D10;
const Q_TOWN: u32 = 0x0100_0D11;
const Q_STOPPED: u32 = 0x0100_0D12;
const Q_GUARDS: u32 = 0x0100_0D13;

const Q_STAFF: u32 = 0x0100_0D14;
const STAFF_FACTION: u32 = 0x0100_0830;
const T_HELLO_STAFF: u32 = 0x0100_1010;

const T_HELLO: u32 = 0x0100_1000;
const T_HELLO_TOWN: u32 = 0x0100_1001;
const T_HELLO_STOPPED: u32 = 0x0100_1002;
const T_HELLO_GUARDS: u32 = 0x0100_1003;
const T_BYE: u32 = 0x0100_1004;
const T_ROOM: u32 = 0x0100_1005;
const T_YES: u32 = 0x0100_1006;
const T_NO: u32 = 0x0100_1007;
const T_RUMOUR: u32 = 0x0100_1008;
const T_HIDDEN: u32 = 0x0100_1009;
const T_BLOCK: u32 = 0x0100_100A;
const T_ONLY: u32 = 0x0100_100B;
const T_MORE: u32 = 0x0100_100C;
const T_MORE2: u32 = 0x0100_100D;
const T_SHARED: u32 = 0x0100_100E;
const T_NO_TEXT: u32 = 0x0100_100F;

/// A question whose response the player may not back out of for free:
/// its walk-away topic is `T_REFUSE`, listed or not.
const T_ASK: u32 = 0x0100_1012;
const T_ASK_OPENLY: u32 = 0x0100_1013;
const T_REFUSE: u32 = 0x0100_1014;
/// Links only the walk-away topic it does not list.
const T_ASK_ONLY: u32 = 0x0100_1015;
/// Its walk-away topic has no response.
const T_ASK_IN_VAIN: u32 = 0x0100_1016;
const T_UNANSWERABLE: u32 = 0x0100_1017;
/// Said on without a choice: to a plain line, and to the walk-away topic
/// itself.
const T_ASK_ON: u32 = 0x0100_1018;
const T_ASK_LAST: u32 = 0x0100_1019;
const I_REFUSE: u32 = 0x0100_2400;
/// Lines with reset hours and no Say Once.
const T_COOLDOWN: u32 = 0x0100_101A;
const T_ASIDE: u32 = 0x0100_101B;

const I_ROOM_FIRST: u32 = 0x0100_2000;
const I_ROOM_AGAIN: u32 = 0x0100_2001;
const I_YES: u32 = 0x0100_2002;
const I_SHARED: u32 = 0x0100_2003;
const I_BYE: u32 = 0x0100_2004;
const I_RANDOM: [u32; 3] = [0x0100_2010, 0x0100_2011, 0x0100_2012];
const I_AFTER_RANDOM: u32 = 0x0100_2013;

/// A leveled actor who is a private, then from level 20 a sergeant, each
/// with a voice of his own.
const PICKED: u32 = 0x0100_0A22;
const PICKED_NPC: u32 = 0x0100_0822;
const PRIVATE_NPC: u32 = 0x0100_0823;
const SERGEANT_NPC: u32 = 0x0100_0824;
const RANKS: u32 = 0x0100_0840;
const PRIVATE_VOICE: u32 = 0x0100_0811;
const SERGEANT_VOICE: u32 = 0x0100_0812;
const Q_RANKS: u32 = 0x0100_0D15;
const T_HELLO_RANKS: u32 = 0x0100_1011;

const EQ: u8 = 0;
const GET_IS_VOICE_TYPE: u16 = 426;
const GET_IS_ID: u16 = 72;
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

/// `INFO` VMAD: script `name` with a begin and an end fragment.
fn info_vmad(name: &str) -> Vec<u8> {
    let mut d = vmad(&[(name, vec![])]);
    d.push(2);
    d.push(3);
    d.extend(w(name));
    for f in ["Fragment_0", "Fragment_1"] {
        d.push(0);
        d.extend(w(name));
        d.extend(w(f));
    }
    d
}

#[derive(Default)]
struct I {
    id: u32,
    flags: u16,
    reset: u16,
    lines: Vec<&'static str>,
    conds: Vec<Vec<u8>>,
    links: Vec<u32>,
    shared: Option<u32>,
    prompt: Option<&'static str>,
    script: Option<&'static str>,
    walk_away: Option<u32>,
}

fn info(id: u32, line: &'static str) -> I {
    I {
        id,
        lines: vec![line],
        ..Default::default()
    }
}

impl I {
    fn flags(mut self, f: u16) -> I {
        self.flags = f;
        self
    }
    fn cond(mut self, c: Vec<u8>) -> I {
        self.conds.push(c);
        self
    }
    fn links(mut self, l: &[u32]) -> I {
        self.links = l.to_vec();
        self
    }
    fn build(&self) -> Vec<u8> {
        let mut b = Vec::new();
        if let Some(s) = self.script {
            b.extend(sub(b"VMAD", &info_vmad(s)));
        }
        let mut enam = self.flags.to_le_bytes().to_vec();
        enam.extend(self.reset.to_le_bytes());
        b.extend(sub(b"ENAM", &enam));
        for l in &self.links {
            b.extend(sub(b"TCLT", &u32b(*l)));
        }
        if let Some(t) = self.walk_away {
            b.extend(sub(b"TWAT", &u32b(t)));
        }
        if let Some(s) = self.shared {
            b.extend(sub(b"DNAM", &u32b(s)));
        }
        for (n, line) in self.lines.iter().enumerate() {
            let mut t = vec![0u8; 24];
            t[12] = n as u8 + 1;
            b.extend(sub(b"TRDT", &t));
            b.extend(sub(b"NAM1", &zstr(line)));
        }
        for c in &self.conds {
            b.extend(c.clone());
        }
        if let Some(p) = self.prompt {
            b.extend(sub(b"RNAM", &zstr(p)));
        }
        record(b"INFO", 0, self.id, &b)
    }
}

/// A `DIAL` and its children group.
fn topic(
    id: u32,
    edid: &str,
    text: Option<&str>,
    quest: u32,
    subtype: &[u8; 4],
    priority: f32,
    infos: &[I],
) -> Vec<u8> {
    let mut b = Vec::new();
    if !edid.is_empty() {
        b.extend(sub(b"EDID", &zstr(edid)));
    }
    if let Some(t) = text {
        b.extend(sub(b"FULL", &zstr(t)));
    }
    b.extend(sub(b"PNAM", &priority.to_le_bytes()));
    // The branches whose lines lead into or out of an exclusive one.
    if let Some(branch) = [(T_ROOM, 0x0100_3000), (T_ONLY, 0x0100_3004)]
        .iter()
        .find(|b| b.0 == id)
    {
        b.extend(sub(b"BNAM", &u32b(branch.1)));
    }
    b.extend(sub(b"QNAM", &u32b(quest)));
    b.extend(sub(b"DATA", &[0, 0, 0, 0]));
    b.extend(sub(b"SNAM", subtype));
    b.extend(sub(b"TIFC", &u32b(infos.len() as u32)));
    let mut out = record(b"DIAL", 0, id, &b);
    let children: Vec<u8> = infos.iter().flat_map(I::build).collect();
    out.extend(group(id.to_le_bytes(), 7, &children));
    out
}

fn branch(id: u32, quest: u32, flags: u32, start: u32) -> Vec<u8> {
    let b = [
        sub(b"QNAM", &u32b(quest)),
        sub(b"TNAM", &u32b(0)),
        sub(b"DNAM", &u32b(flags)),
        sub(b"SNAM", &u32b(start)),
    ]
    .concat();
    record(b"DLBR", 0, id, &b)
}

fn quest(id: u32, edid: &str, flags: u16, priority: u8, conds: &[Vec<u8>]) -> Vec<u8> {
    let mut d = flags.to_le_bytes().to_vec();
    d.extend([priority, 0]);
    d.extend([0u8; 8]);
    let mut b = sub(b"EDID", &zstr(edid));
    b.extend(sub(b"DNAM", &d));
    for c in conds {
        b.extend(c.clone());
    }
    b.extend(sub(b"NEXT", &[]));
    // A stage, so `SetStage` works.
    for stage in [10u16, 20, 30] {
        let mut i = stage.to_le_bytes().to_vec();
        i.extend([0, 0]);
        b.extend(sub(b"INDX", &i));
    }
    record(b"QUST", 0, id, &b)
}

fn talk_plugin() -> Vec<u8> {
    let sge = sky_records::quest::QUEST_START_GAME_ENABLED;
    let mut f = tes4(0, 0, &["Test.esm"], None);
    let voices = [
        (VOICE, "FemaleNord"),
        (PRIVATE_VOICE, "MaleYoungEager"),
        (SERGEANT_VOICE, "MaleCommander"),
    ]
    .map(|(id, edid)| record(b"VTYP", 0, id, &sub(b"EDID", &zstr(edid))))
    .concat();
    f.extend(group(*b"VTYP", 0, &voices));
    let mut ranks = sub(b"LVLD", &[0]);
    ranks.extend(sub(b"LVLF", &[0]));
    for (level, member) in [(1u8, PRIVATE_NPC), (20, SERGEANT_NPC)] {
        let mut entry = [0u8; 12];
        entry[0] = level;
        entry[4..8].copy_from_slice(&u32b(member));
        entry[8] = 1;
        ranks.extend(sub(b"LVLO", &entry));
    }
    f.extend(group(*b"LVLN", 0, &record(b"LVLN", 0, RANKS, &ranks)));
    let keeper = [sub(b"EDID", &zstr("Keeper")), sub(b"VTCK", &u32b(VOICE))].concat();
    let mut npcs = record(b"NPC_", 0, KEEPER_NPC, &keeper);
    npcs.extend(record(b"NPC_", 0, GUARD_NPC, &sub(b"EDID", &zstr("Guard"))));
    for (id, voice) in [(PRIVATE_NPC, PRIVATE_VOICE), (SERGEANT_NPC, SERGEANT_VOICE)] {
        npcs.extend(record(b"NPC_", 0, id, &sub(b"VTCK", &u32b(voice))));
    }
    // "Use Traits" (bit 0 of the template flags, at 18 of `ACBS`).
    let mut acbs = [0u8; 24];
    acbs[18] = 1;
    let picked = [sub(b"ACBS", &acbs), sub(b"TPLT", &u32b(RANKS))].concat();
    npcs.extend(record(b"NPC_", 0, PICKED_NPC, &picked));
    f.extend(group(*b"NPC_", 0, &npcs));

    let mut quests = quest(Q_GENERIC, "DialogueGeneric", sge, 0, &[]);
    quests.extend(quest(Q_TOWN, "DialogueTown", sge, 30, &[]));
    quests.extend(quest(Q_STOPPED, "Stopped", 0, 90, &[]));
    quests.extend(quest(
        Q_GUARDS,
        "Guards",
        sge,
        50,
        &[ctda(EQ, 1.0, GET_IS_ID, GUARD_NPC, 0)],
    ));
    quests.extend(quest(
        Q_RANKS,
        "Ranks",
        sge,
        80,
        &[ctda(EQ, 1.0, GET_IS_ID, PICKED_NPC, 0)],
    ));
    // Not started with the game: its alias holds the keeper and puts
    // it in the staff faction.
    let staff = [
        sub(b"EDID", &zstr("Staff")),
        sub(b"DNAM", &[0, 0, 95, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        sub(b"NEXT", &[]),
        sub(b"ALST", &u32b(0)),
        sub(b"ALID", &zstr("Keeper")),
        sub(b"FNAM", &u32b(0)),
        sub(b"ALFR", &u32b(KEEPER)),
        sub(b"ALFC", &u32b(STAFF_FACTION)),
        sub(b"ALED", &[]),
    ]
    .concat();
    quests.extend(record(b"QUST", 0, Q_STAFF, &staff));
    f.extend(group(*b"QUST", 0, &quests));
    f.extend(group(
        *b"FACT",
        0,
        &record(b"FACT", 0, STAFF_FACTION, &sub(b"EDID", &zstr("Staff"))),
    ));

    let top = BRANCH_TOP_LEVEL;
    let mut branches = branch(0x0100_3000, Q_GENERIC, top, T_ROOM);
    branches.extend(branch(0x0100_3001, Q_TOWN, top, T_RUMOUR));
    branches.extend(branch(0x0100_3002, Q_GENERIC, 0, T_HIDDEN));
    // Blocking and not top-level, as most blocking branches of the
    // masters are.
    branches.extend(branch(0x0100_3003, Q_GENERIC, BRANCH_BLOCKING, T_BLOCK));
    branches.extend(branch(
        0x0100_3004,
        Q_GENERIC,
        top | BRANCH_EXCLUSIVE,
        T_ONLY,
    ));
    branches.extend(branch(0x0100_3005, Q_GUARDS, top, T_MORE));
    branches.extend(branch(0x0100_3006, Q_GENERIC, top, T_NO_TEXT));
    f.extend(group(*b"DLBR", 0, &branches));

    let is_keeper = || ctda(EQ, 1.0, GET_IS_ID, KEEPER_NPC, 0);
    let mut room_first = info(I_ROOM_FIRST, "First time.")
        .flags(INFO_SAY_ONCE)
        .links(&[T_YES, T_NO]);
    // Two game hours.
    room_first.reset = 5460;
    let mut yes = info(I_YES, "Good.");
    yes.script = Some("TIF_Yes");
    yes.prompt = Some("Yes, please.");
    let mut bye = info(I_BYE, "unused");
    bye.flags = INFO_GOODBYE;
    bye.shared = Some(I_SHARED);
    let mut scripted = info(0x0100_2503, "My book?")
        .links(&[T_YES, T_NO])
        .cond(ctda(EQ, 1.0, GET_STAGE_DONE, Q_TOWN, 30));
    scripted.script = Some("TIF_Yes");
    let mut shared = info(I_SHARED, "Shared line.");
    shared.lines.push("And a second.");
    let r = INFO_RANDOM;
    let asks = |id: u32, flags: u16, links: &[u32], away: u32| {
        let mut i = info(id, "Well?").flags(INFO_WALK_AWAY | flags).links(links);
        i.walk_away = Some(away);
        i
    };
    let mut refuse = info(I_REFUSE, "Then you are under arrest.").flags(INFO_GOODBYE);
    refuse.script = Some("TIF_Yes");
    let custom = |id: u32, edid: &str, text: &str, infos: &[I]| {
        topic(id, edid, Some(text), Q_GENERIC, b"CUST", 50.0, infos)
    };
    let hidden = INFO_WALK_AWAY_INVISIBLE;
    let on = hidden | INFO_INVISIBLE_CONTINUE;
    let cooling = |id: u32, line| {
        let mut i = info(id, line);
        i.reset = 5460;
        i
    };
    let walked = [
        custom(
            T_COOLDOWN,
            "Cooldown",
            "News?",
            &[
                cooling(0x0100_2500, "Fresh bread."),
                info(0x0100_2501, "Nothing new."),
            ],
        ),
        custom(T_ASIDE, "Aside", "And?", &[cooling(0x0100_2502, "Well.")]),
        custom(T_REFUSE, "Refuse", "Never.", &[refuse]),
        custom(
            T_UNANSWERABLE,
            "Unanswerable",
            "Hm.",
            &[info(0x0100_2405, "Never said.").cond(ctda(EQ, 1.0, GET_IS_ID, 0x0100_0999, 0))],
        ),
        custom(
            T_ASK,
            "Ask",
            "Ask me.",
            &[asks(0x0100_2401, hidden, &[T_REFUSE, T_YES], T_REFUSE)],
        ),
        custom(
            T_ASK_OPENLY,
            "AskOpenly",
            "Ask me openly.",
            &[asks(0x0100_2402, 0, &[T_REFUSE, T_YES], T_REFUSE)],
        ),
        custom(
            T_ASK_ONLY,
            "AskOnly",
            "Only ask.",
            &[asks(0x0100_2403, hidden, &[T_REFUSE], T_REFUSE)],
        ),
        custom(
            T_ASK_IN_VAIN,
            "AskInVain",
            "Ask in vain.",
            &[asks(0x0100_2404, 0, &[T_YES], T_UNANSWERABLE)],
        ),
        custom(
            T_ASK_ON,
            "AskOn",
            "Ask on.",
            &[asks(0x0100_2406, on, &[T_MORE2, T_REFUSE], T_REFUSE)],
        ),
        custom(
            T_ASK_LAST,
            "AskLast",
            "Ask last.",
            &[asks(0x0100_2407, on, &[T_REFUSE], T_REFUSE)],
        ),
    ]
    .concat();
    let topics = [
        topic(
            T_HELLO,
            "Hello",
            None,
            Q_GENERIC,
            b"HELO",
            50.0,
            &[info(0x0100_2100, "Hello.")],
        ),
        topic(
            T_HELLO_TOWN,
            "",
            None,
            Q_TOWN,
            b"HELO",
            50.0,
            &[
                info(0x0100_2101, "Not for you.").cond(ctda(EQ, 1.0, GET_IS_ID, 0x0100_0999, 0)),
                info(0x0100_2102, "Welcome to the inn.").cond(is_keeper()),
            ],
        ),
        topic(
            T_HELLO_STOPPED,
            "",
            None,
            Q_STOPPED,
            b"HELO",
            50.0,
            &[info(0x0100_2103, "Never said.")],
        ),
        topic(
            T_HELLO_GUARDS,
            "",
            None,
            Q_GUARDS,
            b"HELO",
            50.0,
            &[info(0x0100_2104, "Move along.").flags(INFO_FORCE_SUBTITLE)],
        ),
        topic(
            T_HELLO_STAFF,
            "",
            None,
            Q_STAFF,
            b"HELO",
            50.0,
            &[info(0x0100_210D, "Staff only.").cond(ctda(EQ, 1.0, 71, STAFF_FACTION, 0))],
        ),
        topic(T_BYE, "Bye", None, Q_GENERIC, b"GBYE", 50.0, &[bye]),
        topic(
            T_ROOM,
            "RoomTopic",
            Some("A room?"),
            Q_GENERIC,
            b"CUST",
            50.0,
            &[room_first, info(I_ROOM_AGAIN, "Again.")],
        ),
        topic(T_YES, "Yes", Some("Yes."), Q_GENERIC, b"CUST", 50.0, &[yes]),
        topic(
            T_NO,
            "No",
            Some("No."),
            Q_GENERIC,
            b"CUST",
            50.0,
            &[info(0x0100_2105, "Fine.").flags(INFO_GOODBYE)],
        ),
        topic(
            T_RUMOUR,
            "Rumour",
            Some("Rumours?"),
            Q_TOWN,
            b"CUST",
            50.0,
            &[
                info(0x0100_2106, "Guards hear other things.")
                    .cond(ctda(EQ, 1.0, GET_IS_ID, GUARD_NPC, 0)),
                info(I_RANDOM[0], "One.").flags(r),
                info(I_RANDOM[1], "Two.").flags(r),
                info(I_RANDOM[2], "Three.").flags(r | INFO_RANDOM_END),
                info(I_AFTER_RANDOM, "After the group."),
            ],
        ),
        topic(
            T_HIDDEN,
            "Hidden",
            Some("A secret."),
            Q_GENERIC,
            b"CUST",
            50.0,
            &[info(0x0100_2107, "Shh.")],
        ),
        topic(
            T_BLOCK,
            "Block",
            None,
            Q_GENERIC,
            b"CUST",
            50.0,
            &[
                info(0x0100_2108, "Halt!").cond(ctda(EQ, 1.0, GET_STAGE_DONE, Q_TOWN, 10)),
                scripted,
            ],
        ),
        topic(
            T_ONLY,
            "Only",
            Some("Only this."),
            Q_GENERIC,
            b"CUST",
            50.0,
            &[info(0x0100_2109, "Nothing else.").cond(ctda(EQ, 1.0, GET_STAGE_DONE, Q_TOWN, 20))],
        ),
        topic(
            T_MORE,
            "More",
            Some("Tell me."),
            Q_GUARDS,
            b"CUST",
            50.0,
            &[info(0x0100_210A, "First part.")
                .flags(INFO_INVISIBLE_CONTINUE)
                .links(&[T_MORE2])],
        ),
        topic(
            T_MORE2,
            "More2",
            None,
            Q_GUARDS,
            b"CUST",
            50.0,
            &[info(0x0100_210B, "Second part.")],
        ),
        topic(
            T_SHARED,
            "SharedInfo",
            None,
            Q_GENERIC,
            b"IDAT",
            50.0,
            &[shared],
        ),
        topic(
            T_NO_TEXT,
            "NoText",
            None,
            Q_GENERIC,
            b"CUST",
            50.0,
            &[info(0x0100_210C, "Nobody asks.")],
        ),
        topic(
            T_HELLO_RANKS,
            "HelloRanks",
            None,
            Q_RANKS,
            b"HELO",
            50.0,
            &[
                info(0x0100_2300, "Private here.").cond(ctda(
                    EQ,
                    1.0,
                    GET_IS_VOICE_TYPE,
                    PRIVATE_VOICE,
                    0,
                )),
                info(0x0100_2301, "Sergeant here.").cond(ctda(
                    EQ,
                    1.0,
                    GET_IS_VOICE_TYPE,
                    SERGEANT_VOICE,
                    0,
                )),
            ],
        ),
    ]
    .concat();
    f.extend(group(*b"DIAL", 0, &[topics, walked].concat()));

    let refs = [
        placed(b"ACHR", KEEPER, 0x400, KEEPER_NPC, [0.0; 3], None, None),
        placed(
            b"ACHR",
            GUARD,
            0x400,
            GUARD_NPC,
            [50.0, 0.0, 0.0],
            None,
            None,
        ),
        placed(
            b"ACHR",
            PICKED,
            0x400,
            PICKED_NPC,
            [90.0, 0.0, 0.0],
            None,
            None,
        ),
    ]
    .concat();
    let label = 0x0100_0900u32.to_le_bytes();
    let mut contents = record(b"CELL", 0, 0x0100_0900, &sub(b"EDID", &zstr("Inn")));
    contents.extend(group(label, 6, &group(label, 8, &refs)));
    let subblock = group(0i32.to_le_bytes(), 3, &contents);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    f
}

fn fresh() -> (Runtime, MemoryLog) {
    let world = world_of(vec![("Test.esm", plugin()), ("Talk.esp", talk_plugin())]);
    let mut src = MemorySource::default();
    let tif = Script::new("TIF_Yes")
        .extends("TopicInfo")
        .func(
            "",
            "Fragment_0",
            event(&trace("begin")).params(&[("akSpeakerRef", "ObjectReference")]),
        )
        .func(
            "",
            "Fragment_1",
            // The body of most vanilla fragments.
            event(&format!(
                "{}\nCallMethod GetOwningQuest self q\nCallMethod SetStage q r 20\n\
                 CallMethod GetDialogueTarget akSpeakerRef t\nCast s t\n\
                 CallStatic Debug Trace ::NoneVar s 0",
                trace("end")
            ))
            .params(&[("akSpeakerRef", "ObjectReference")])
            .locals(&[
                ("::NoneVar", "None"),
                ("q", "Quest"),
                ("r", "Bool"),
                ("t", "Actor"),
                ("s", "String"),
            ]),
        );
    for s in library().iter().chain(game_scripts().iter()).chain([&tif]) {
        src.insert(s.name(), s.build());
    }
    let log = MemoryLog::default();
    (Runtime::new(world, src, log.clone()), log)
}

fn booted() -> (Runtime, MemoryLog) {
    let (mut rt, log) = fresh();
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt.take_messages();
    (rt, log)
}

fn texts(lines: &[DialogueLine]) -> Vec<String> {
    lines
        .iter()
        .flat_map(|l| &l.responses)
        .map(|r| match &r.text {
            Some(DialogueText::Inline(s)) => s.clone(),
            other => format!("{other:?}"),
        })
        .collect()
}

fn list(rt: &mut Runtime, speaker: u32) -> Vec<String> {
    rt.dialogue_topics(own(speaker))
        .iter()
        .map(|c| match &c.text {
            Some(DialogueText::Inline(s)) => s.clone(),
            other => format!("{other:?}"),
        })
        .collect()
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

#[test]
fn the_greeting_comes_from_the_running_quest_of_highest_priority_that_has_one() {
    let (mut rt, _) = booted();
    // The town's quest (30) before the generic one (0); the guards' quest
    // (50) fails its dialogue conditions for the keeper and the stopped
    // one (90) is not used at all.
    let hello = rt.dialogue_start(own(KEEPER));
    assert_eq!(texts(&hello), ["Welcome to the inn."]);
    assert_eq!(hello[0].speaker, own(KEEPER));
    assert_eq!(rt.dialogue_with(), Some(own(KEEPER)));
    rt.dialogue_end(own(KEEPER));
    assert_eq!(rt.dialogue_with(), None);
    let halt = rt.dialogue_start(own(GUARD));
    assert_eq!(texts(&halt), ["Move along."]);
    // The response's own flag comes with its line.
    assert!(halt[0].force_subtitle && !hello[0].force_subtitle);
}

#[test]
fn an_alias_puts_its_reference_in_the_alias_factions_while_the_quest_runs() {
    let (mut rt, _) = booted();
    assert_eq!(
        texts(&rt.dialogue_start(own(KEEPER))),
        ["Welcome to the inn."]
    );
    assert!(rt.start_quest(own(Q_STAFF)));
    rt.run_ops(1_000_000);
    assert_eq!(rt.alias_ref(own(Q_STAFF), 0), Some(own(KEEPER)));
    // The staff quest's hello needs the faction its alias gives.
    assert_eq!(texts(&rt.dialogue_start(own(KEEPER))), ["Staff only."]);
    assert_eq!(texts(&rt.dialogue_start(own(GUARD))), ["Move along."]);
}

/// What the two speakers say and list, in a fixed order.
fn answers(rt: &mut Runtime) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    for speaker in [KEEPER, GUARD] {
        out.push(texts(&rt.dialogue_start(own(speaker))));
        out.push(list(rt, speaker));
        rt.dialogue_close(own(speaker));
    }
    out
}

#[test]
fn a_prepared_speaker_answers_as_one_that_is_not_and_the_state_still_counts() {
    let (mut plain, _) = booted();
    let (mut ready, _) = booted();
    ready.dialogue_prepare(own(KEEPER));
    ready.dialogue_prepare(own(GUARD));
    // Preparing twice, or an actor that is no speaker, changes nothing.
    ready.dialogue_prepare(own(KEEPER));
    ready.dialogue_prepare(own(Q_TOWN));
    assert_eq!(answers(&mut ready), answers(&mut plain));
    assert_eq!(
        texts(&ready.dialogue_start(own(KEEPER))),
        ["Welcome to the inn."]
    );
    // What the speaker's fixed traits cannot rule out is read from the
    // game as it is now: the staff quest's faction makes the keeper say
    // another hello after it was prepared.
    assert!(ready.start_quest(own(Q_STAFF)));
    ready.run_ops(1_000_000);
    assert_eq!(texts(&ready.dialogue_start(own(KEEPER))), ["Staff only."]);
    assert_eq!(texts(&ready.dialogue_start(own(GUARD))), ["Move along."]);
}

/// A script waiting for a line it asked for when the game is saved goes on
/// when the save loads (the line is not said again).
#[test]
fn a_say_waiting_when_the_game_is_saved_goes_on_after_the_load() {
    let (mut rt, _) = booted();
    let hidden = ObjRef::new(form_handle(own(T_HIDDEN)), "Topic");
    let id = rt.vm_mut().call_method(
        ObjRef::new(form_handle(own(GUARD)), "Actor"),
        "Say",
        vec![Value::Object(hidden), Value::None, Value::Bool(false)],
    );
    rt.run_ops(1_000_000);
    assert_eq!(
        rt.vm().stack_status(id),
        Some(sky_papyrus::StackStatus::Suspended)
    );
    let snap = rt.snapshot();
    assert_eq!(snap.say_waiting, [id.0]);
    let (mut copy, _) = fresh();
    copy.restore(&snap);
    copy.run_ops(1_000_000);
    assert!(matches!(copy.vm_mut().take_result(id), Some(Value::None)));
    assert!(copy.snapshot().say_waiting.is_empty());
    // The request nobody took is not replayed.
    assert!(copy.take_say_requests().is_empty());
}

#[test]
fn the_list_holds_top_level_topics_with_a_valid_response_by_priority() {
    let (mut rt, _) = booted();
    rt.dialogue_start(own(KEEPER));
    // The town's topic first; the normal branch, the blocking one, the
    // one whose response fails and the one without text are left out.
    assert_eq!(list(&mut rt, KEEPER), ["Rumours?", "A room?"]);
    assert_eq!(
        list(&mut rt, GUARD),
        ["Tell me.", "Rumours?", "A room?"],
        "the guards' quest passes its conditions for the guard"
    );
}

#[test]
fn say_once_links_and_reset_hours() {
    let (mut rt, _) = booted();
    rt.dialogue_start(own(KEEPER));
    let first = rt.dialogue_choose(own(KEEPER), own(T_ROOM));
    assert_eq!(texts(&first), ["First time."]);
    assert_eq!(first[0].info, own(I_ROOM_FIRST));
    assert!(rt.dialogue_said(own(I_ROOM_FIRST)));
    // Its links replace the list; a response's prompt wins over the
    // topic's text.
    assert_eq!(list(&mut rt, KEEPER), ["Yes, please.", "No."]);
    let yes = rt.dialogue_choose(own(KEEPER), own(T_YES));
    assert_eq!(texts(&yes), ["Good."]);
    // No links: back to the top level, the chosen topic marked.
    let top = rt.dialogue_topics(own(KEEPER));
    assert_eq!(top.len(), 2);
    assert!(!top[0].said && top[1].said);
    // Said once: the next response down.
    assert_eq!(
        texts(&rt.dialogue_choose(own(KEEPER), own(T_ROOM))),
        ["Again."]
    );
    rt.dialogue_choose(own(KEEPER), own(T_ROOM));
    // After its two reset hours it is said again.
    rt.advance_time(Duration::from_secs(1), false, 1.0);
    assert_eq!(
        texts(&rt.dialogue_choose(own(KEEPER), own(T_ROOM))),
        ["Again."]
    );
    rt.advance_time(Duration::from_secs(1), false, 1.5);
    assert_eq!(
        texts(&rt.dialogue_choose(own(KEEPER), own(T_ROOM))),
        ["First time."]
    );
}

#[test]
fn a_goodbye_response_and_the_goodbye_topic_end_the_conversation() {
    let (mut rt, _) = booted();
    rt.dialogue_start(own(KEEPER));
    rt.dialogue_choose(own(KEEPER), own(T_ROOM));
    let no = rt.dialogue_choose(own(KEEPER), own(T_NO));
    assert_eq!(texts(&no), ["Fine."]);
    assert!(no[0].goodbye);
    // The goodbye topic's response shares another's lines and voice
    // files.
    let bye = rt.dialogue_end(own(KEEPER));
    assert_eq!(texts(&bye), ["Shared line.", "And a second."]);
    assert!(bye[0].goodbye);
    assert_eq!(bye[0].info, own(I_BYE));
    let voices: Vec<_> = bye[0].responses.iter().map(|r| r.voice.clone()).collect();
    assert_eq!(
        voices,
        [
            Some(
                "sound/voice/talk.esp/femalenord/dialoguegeneric_sharedinfo_00002003_1.fuz".into()
            ),
            Some(
                "sound/voice/talk.esp/femalenord/dialoguegeneric_sharedinfo_00002003_2.fuz".into()
            ),
        ]
    );
    // An actor without a voice type has no voice file.
    let hello = rt.dialogue_start(own(GUARD));
    assert_eq!(hello[0].responses[0].voice, None);
}

#[test]
fn a_random_group_says_each_of_its_responses_before_repeating() {
    let (mut rt, _) = booted();
    rt.dialogue_start(own(KEEPER));
    let mut round = Vec::new();
    for _ in 0..3 {
        let l = rt.dialogue_choose(own(KEEPER), own(T_RUMOUR));
        round.push(l[0].info);
    }
    round.sort();
    assert_eq!(round, I_RANDOM.map(own));
    // The group still wins over the response after it.
    for _ in 0..6 {
        let l = rt.dialogue_choose(own(KEEPER), own(T_RUMOUR));
        assert!(I_RANDOM.map(own).contains(&l[0].info));
        assert_ne!(l[0].info, own(I_AFTER_RANDOM));
    }
    // A response above the group wins when its conditions pass.
    rt.dialogue_start(own(GUARD));
    assert_eq!(
        texts(&rt.dialogue_choose(own(GUARD), own(T_RUMOUR))),
        ["Guards hear other things."]
    );
}

#[test]
fn blocking_and_exclusive_branches() {
    let (mut rt, _) = booted();
    assert!(rt.set_stage(own(Q_TOWN), 10));
    rt.run_ops(1_000_000);
    // A valid blocking branch is said in place of the greeting.
    assert_eq!(texts(&rt.dialogue_start(own(KEEPER))), ["Halt!"]);
    assert_eq!(list(&mut rt, KEEPER), ["Rumours?", "A room?"]);
}

/// An exclusive branch is an ordinary one until the speaker says a line of
/// it, then a blocking one until it says one of another branch (CK wiki
/// "Dialogue Branch").
#[test]
fn an_exclusive_branch_takes_over_once_entered() {
    let (mut rt, _) = booted();
    assert!(rt.set_stage(own(Q_TOWN), 20));
    rt.run_ops(1_000_000);
    let greeted = |rt: &mut Runtime| {
        let said = texts(&rt.dialogue_start(own(KEEPER)));
        (said, list(rt, KEEPER))
    };
    let out = greeted(&mut rt);
    assert_eq!(out.0, ["Welcome to the inn."]);
    assert_eq!(out.1, ["Rumours?", "A room?", "Only this."]);
    let only = rt.dialogue_choose(own(KEEPER), own(T_ONLY));
    assert_eq!(texts(&only), ["Nothing else."]);
    // A goodbye, of no branch, leaves it in.
    rt.dialogue_end(own(KEEPER));
    let inside = (
        vec!["Nothing else.".to_owned()],
        vec!["Only this.".to_owned()],
    );
    assert_eq!(greeted(&mut rt), inside);
    rt.dialogue_close(own(KEEPER));
    // Kept in a save, and the guard is not in it.
    let snap = rt.snapshot();
    let (mut copy, _) = fresh();
    copy.restore(&snap);
    assert_eq!(copy.snapshot(), snap);
    assert_eq!(greeted(&mut copy), inside);
    assert_eq!(texts(&copy.dialogue_start(own(GUARD))), ["Move along."]);
    // A line of another branch, here a script's, leads out.
    let room = ObjRef::new(form_handle(own(T_ROOM)), "Topic");
    let keeper = ObjRef::new(form_handle(own(KEEPER)), "Actor");
    let args = vec![Value::Object(room), Value::None, Value::Bool(false)];
    copy.vm_mut().call_method(keeper, "Say", args);
    copy.run_ops(1_000_000);
    assert_eq!(copy.take_say_requests().len(), 1);
    assert_eq!(greeted(&mut copy), out);
}

/// A blocking branch's line is also the hello, but not one that saying
/// would use up, one only the menu may say (CK wiki "Dialogue Branch"), or
/// one whose script may close its choices.
#[test]
fn a_blocking_line_is_also_the_hello() {
    let hello = |rt: &mut Runtime| {
        let near = Nearby {
            actor: own(KEEPER),
            distance: 100.0,
            sees_player: true,
            mood: Mood::Calm,
            at: [100.0, 0.0, 0.0],
            overrides: Default::default(),
        };
        rt.ambient_update(0.25, &[near]);
        let lines = rt.take_say_requests();
        texts(&lines.into_iter().flat_map(|s| s.lines).collect::<Vec<_>>())
    };
    let (mut rt, _) = booted();
    assert_eq!(hello(&mut rt), ["Welcome to the inn."]);
    let (mut rt, _) = booted();
    assert!(rt.set_stage(own(Q_TOWN), 10));
    rt.run_ops(1_000_000);
    assert_eq!(hello(&mut rt), ["Halt!"]);
    let (mut rt, _) = booted();
    assert!(rt.set_stage(own(Q_TOWN), 30));
    rt.run_ops(1_000_000);
    assert_eq!(hello(&mut rt), ["Welcome to the inn."]);
    assert_eq!(texts(&rt.dialogue_start(own(KEEPER))), ["My book?"]);
}

#[test]
fn an_invisible_continue_response_is_followed_by_its_link() {
    let (mut rt, _) = booted();
    rt.dialogue_start(own(GUARD));
    let lines = rt.dialogue_choose(own(GUARD), own(T_MORE));
    assert_eq!(texts(&lines), ["First part.", "Second part."]);
    assert_eq!(lines[1].topic, own(T_MORE2));
}

#[test]
fn begin_and_end_fragments_run_with_the_speaker() {
    let (mut rt, log) = booted();
    let stage = |rt: &mut Runtime| {
        let q = ObjRef::new(form_handle(own(Q_GENERIC)), "Quest");
        match call(rt, q, "GetCurrentStageID", vec![]) {
            Value::Int(s) => s,
            _ => -1,
        }
    };
    rt.dialogue_start(own(KEEPER));
    rt.dialogue_choose(own(KEEPER), own(T_ROOM));
    let yes = rt.dialogue_choose(own(KEEPER), own(T_YES));
    rt.run_ops(1_000_000);
    assert_eq!(traces(&mut rt), ["begin"]);
    assert_eq!(stage(&mut rt), 0);
    // The conversation is over before the end fragment runs, as after a
    // goodbye: it still asks whom the speaker talked to.
    rt.dialogue_end(own(KEEPER));
    rt.run_ops(1_000_000);
    traces(&mut rt);
    rt.dialogue_line_ended(&yes[0]);
    rt.run_ops(1_000_000);
    let heard = traces(&mut rt);
    assert_eq!(heard[0], "end");
    let player = format!("{:08X}", rt.player().0);
    assert!(heard[1].to_ascii_uppercase().contains(&player), "{heard:?}");
    // Once it has run, nobody.
    let keeper = ObjRef::new(form_handle(own(KEEPER)), "Actor");
    let v = call(&mut rt, keeper, "GetDialogueTarget", vec![]);
    assert!(matches!(v, Value::None), "{v:?}");
    // `GetOwningQuest().SetStage(20)`: the quest of the response's topic.
    assert_eq!(stage(&mut rt), 20);
    // A response without fragments runs nothing.
    let again = rt.dialogue_choose(own(KEEPER), own(T_ROOM));
    rt.dialogue_line_ended(&again[0]);
    rt.run_ops(1_000_000);
    assert!(traces(&mut rt).is_empty());
    assert_eq!(sky_runtime::summarize_log(&log.entries()).errors, 0);
}

#[test]
fn topic_add_say_and_is_in_dialogue_with_player() {
    let (mut rt, log) = booted();
    let actor = |id: u32| ObjRef::new(form_handle(own(id)), "Actor");
    let talking = |rt: &mut Runtime, id: u32| {
        matches!(
            call(rt, actor(id), "IsInDialogueWithPlayer", vec![]),
            Value::Bool(true)
        )
    };
    assert!(!talking(&mut rt, KEEPER));
    rt.dialogue_start(own(KEEPER));
    assert!(talking(&mut rt, KEEPER) && !talking(&mut rt, GUARD));
    let as_reference = ObjRef::new(form_handle(own(KEEPER)), "ObjectReference");
    let v = call(&mut rt, as_reference, "IsInDialogueWithPlayer", vec![]);
    assert!(v.truthy(), "{v:?}");

    // Topic.Add: a topic of a normal branch joins the list.
    let hidden = ObjRef::new(form_handle(own(T_HIDDEN)), "Topic");
    call(&mut rt, hidden.clone(), "Add", vec![]);
    assert_eq!(list(&mut rt, KEEPER), ["Rumours?", "A room?", "A secret."]);

    // Say: the host gets the response the actor gives for the topic, and
    // the script waits until the line is over.
    let id = rt.vm_mut().call_method(
        actor(GUARD),
        "Say",
        vec![Value::Object(hidden), Value::None, Value::Bool(false)],
    );
    rt.run_ops(1_000_000);
    assert_eq!(
        rt.vm().stack_status(id),
        Some(sky_papyrus::StackStatus::Suspended),
        "Say waits for the line"
    );
    let said = rt.take_say_requests();
    assert_eq!(said.len(), 1);
    assert_eq!(texts(&said[0].lines), ["Shh."]);
    assert_eq!(said[0].lines[0].speaker, own(GUARD));
    assert!(rt.take_say_requests().is_empty());
    assert_eq!(
        rt.vm().stack_status(id),
        Some(sky_papyrus::StackStatus::Suspended)
    );
    assert!(rt.say_finished(said[0].id));
    rt.run_ops(1_000_000);
    assert!(matches!(rt.vm_mut().take_result(id), Some(Value::None)));
    assert!(!rt.say_finished(said[0].id), "a request finishes once");
    // A scripted line leaves the player's list alone.
    assert_eq!(list(&mut rt, KEEPER), ["Rumours?", "A room?", "A secret."]);
    rt.dialogue_end(own(KEEPER));
    assert!(!talking(&mut rt, KEEPER));
    assert_eq!(sky_runtime::summarize_log(&log.entries()).errors, 0);
}

/// A `Say` for a topic the speaker has no response to returns at once: the
/// host has nothing to report.
#[test]
fn saying_a_topic_without_a_response_does_not_wait() {
    let (mut rt, _) = booted();
    let id = rt.vm_mut().call_method(
        ObjRef::new(form_handle(own(GUARD)), "Actor"),
        "Say",
        // The goodbye topic of the keeper's quest is not one the guard has
        // a response to (and a missing topic is none at all).
        vec![Value::None, Value::None, Value::Bool(false)],
    );
    rt.run_ops(1_000_000);
    assert!(matches!(rt.vm_mut().take_result(id), Some(Value::None)));
    assert!(rt.take_say_requests().is_empty());
}

#[test]
fn closing_a_conversation_says_no_goodbye() {
    let (mut rt, _) = booted();
    rt.dialogue_start(own(KEEPER));
    rt.dialogue_close(own(KEEPER));
    assert_eq!(rt.dialogue_with(), None);
    assert!(!rt.dialogue_said(own(I_BYE)));
    // Closing a conversation that is not on changes nothing.
    rt.dialogue_start(own(GUARD));
    rt.dialogue_close(own(KEEPER));
    assert_eq!(rt.dialogue_with(), Some(own(GUARD)));
}

#[test]
fn what_was_said_survives_a_snapshot() {
    let (mut rt, _) = booted();
    rt.dialogue_start(own(KEEPER));
    rt.dialogue_choose(own(KEEPER), own(T_ROOM));
    let hidden = ObjRef::new(form_handle(own(T_HIDDEN)), "Topic");
    call(&mut rt, hidden, "Add", vec![]);
    let snap = rt.snapshot();
    assert_eq!(snap.dialogue_said.len(), 2, "the greeting and the room");
    assert_eq!(snap.dialogue_added, [own(T_HIDDEN)]);
    assert_eq!(snap.dialogue_talked, [own(KEEPER)]);

    let (mut copy, _) = fresh();
    copy.restore(&snap);
    assert_eq!(copy.snapshot(), snap);
    // A load ends the conversation; what was said stays said.
    assert_eq!(copy.dialogue_with(), None);
    assert!(copy.dialogue_said(own(I_ROOM_FIRST)));
    copy.dialogue_start(own(KEEPER));
    assert_eq!(
        texts(&copy.dialogue_choose(own(KEEPER), own(T_ROOM))),
        ["Again."]
    );
    assert_eq!(
        list(&mut copy, KEEPER),
        ["Rumours?", "A room?", "A secret."]
    );
}

#[test]
fn global_tags_in_text_are_replaced() {
    let (mut rt, _) = booted();
    assert_eq!(
        rt.expand_text("Rent (<Global=TestGlobal> gold) <Global=Nope> <Alias=X>"),
        "Rent (1.50 gold) <Global=Nope> <Alias=X>"
    );
    assert!(rt.set_global(gid(GLOB), 10.0));
    assert_eq!(rt.expand_text("<Global=testglobal>"), "10");
}

/// Names for the keeper's base, as a host's string tables would give.
fn names_of(base: GlobalFormId, reference: GlobalFormId) -> Option<sky_runtime::ObjectNames> {
    // The reference too: it picks the name from a leveled template.
    (base == own(KEEPER_NPC) && reference == own(KEEPER)).then(|| sky_runtime::ObjectNames {
        full: "the innkeeper".into(),
        short: Some("Keep".into()),
    })
}

#[test]
fn alias_tags_name_what_fills_the_alias_of_the_quest() {
    let (mut rt, _) = booted();
    let q = Some(own(Q_STAFF));
    let expand = |rt: &mut Runtime, t: &str, q| rt.expand_text_in(t, q, &mut names_of);
    // Nothing fills the alias before the quest starts: the tag stays.
    assert_eq!(
        expand(&mut rt, "Ask <Alias=Keeper>.", q),
        "Ask <Alias=Keeper>."
    );
    assert!(rt.start_quest(own(Q_STAFF)));
    rt.run_ops(1_000_000);
    assert_eq!(
        expand(&mut rt, "Ask <Alias=Keeper>.", q),
        "Ask the innkeeper."
    );
    // Names are not case sensitive; the short name, a capital, a pronoun.
    assert_eq!(
        expand(&mut rt, "<alias.shortname=keeper>'s inn", q),
        "Keep's inn"
    );
    assert_eq!(
        expand(&mut rt, "<Alias.Cap=Keeper> is here", q),
        "The innkeeper is here"
    );
    assert_eq!(
        expand(&mut rt, "Show <Alias.PronounObj=Keeper> this", q),
        "Show him this"
    );
    // The pronouns of the CK wiki's "Text Replacement" page, and `Cap`
    // on any of them.
    let all = "<Alias.Pronoun=Keeper> <Alias.PronounPos=Keeper> \
               <Alias.PronounPosObj=Keeper> <Alias.PronounRef=Keeper> \
               <Alias.PronounInt=Keeper>";
    assert_eq!(expand(&mut rt, all, q), "he his his himself himself");
    assert_eq!(
        expand(
            &mut rt,
            "<Alias.PronounCap=Keeper>, <Alias.ShortNameCap=Keeper>",
            q
        ),
        "He, Keep"
    );
    assert_eq!(
        expand(&mut rt, "<Alias.PronounSub=Keeper>", q),
        "<Alias.PronounSub=Keeper>"
    );
    // Only `Alias` and `Alias.` are alias tags.
    assert_eq!(expand(&mut rt, "<Aliases=Keeper>", q), "<Aliases=Keeper>");
    // An alias the quest does not have, and no quest at all.
    assert_eq!(expand(&mut rt, "<Alias=Nobody>", q), "<Alias=Nobody>");
    assert_eq!(expand(&mut rt, "<Alias=Keeper>", None), "<Alias=Keeper>");
    // Without names (a host without string tables) the tag stays too.
    assert_eq!(
        rt.expand_text_in("<Alias=Keeper>", q, &mut |_, _| None),
        "<Alias=Keeper>"
    );
}

#[test]
fn the_bribe_cost_and_crime_gold_tags_follow_the_actor_talked_with() {
    let (mut rt, _) = booted();
    // Nobody to talk with: nothing to say about it.
    assert_eq!(rt.expand_text("<BribeCost> gold"), "<BribeCost> gold");
    rt.dialogue_start(own(KEEPER));
    let cost = rt.bribe_amount(own(KEEPER));
    assert_eq!(rt.expand_text("<BribeCost> gold"), format!("{cost} gold"));
    assert_eq!(rt.expand_text("<bribecost>"), cost.to_string());
    assert_eq!(rt.expand_text("<CrimeGold> gold"), "0 gold");
    rt.dialogue_end(own(KEEPER));
}

// ------------------------------------------------------------- walk away

fn asked(topic: u32) -> (Runtime, MemoryLog) {
    let (mut rt, log) = booted();
    rt.dialogue_start(own(KEEPER));
    assert_eq!(
        texts(&rt.dialogue_choose(own(KEEPER), own(topic))),
        ["Well?"]
    );
    rt.run_ops(1_000_000);
    rt.take_messages();
    (rt, log)
}

#[test]
fn backing_out_says_the_walk_away_topic_and_runs_its_fragment() {
    let (mut rt, _) = asked(T_ASK);
    let lines = rt.dialogue_end(own(KEEPER));
    assert_eq!(texts(&lines), ["Then you are under arrest."]);
    assert_eq!(lines[0].topic, own(T_REFUSE));
    assert_eq!(rt.dialogue_with(), None);
    assert!(!rt.dialogue_said(own(I_BYE)), "in place of the goodbye");
    rt.run_ops(1_000_000);
    assert_eq!(traces(&mut rt), ["begin"]);
    // Said once: the next conversation ends with the goodbye.
    rt.dialogue_start(own(KEEPER));
    let bye = rt.dialogue_end(own(KEEPER));
    assert_eq!(bye[0].info, own(I_BYE));
}

#[test]
fn the_walk_away_topic_is_listed_unless_flagged_invisible() {
    let (mut rt, _) = asked(T_ASK);
    assert_eq!(list(&mut rt, KEEPER), ["Yes, please."]);
    let (mut rt, _) = asked(T_ASK_OPENLY);
    assert_eq!(list(&mut rt, KEEPER), ["Never.", "Yes, please."]);
    // Alone and unlisted: nothing to choose, the topic list does not
    // come back in its place, and leaving still says it.
    let (mut rt, _) = asked(T_ASK_ONLY);
    assert!(list(&mut rt, KEEPER).is_empty());
    assert_eq!(rt.dialogue_end(own(KEEPER))[0].info, own(I_REFUSE));
}

#[test]
fn an_answer_a_close_or_a_load_takes_the_walk_away_back() {
    let goodbye = |rt: &mut Runtime| rt.dialogue_end(own(KEEPER))[0].info;
    let (mut rt, _) = asked(T_ASK);
    rt.dialogue_choose(own(KEEPER), own(T_YES));
    assert_eq!(goodbye(&mut rt), own(I_BYE));
    let (mut rt, _) = asked(T_ASK);
    rt.dialogue_close(own(KEEPER));
    rt.dialogue_start(own(KEEPER));
    assert_eq!(goodbye(&mut rt), own(I_BYE));
    // A load over the conversation.
    let (mut rt, _) = asked(T_ASK);
    let snap = rt.snapshot();
    rt.restore(&snap);
    assert_eq!(goodbye(&mut rt), own(I_BYE));
    // A walk-away topic with nothing to say: the goodbye.
    let (mut rt, _) = asked(T_ASK_IN_VAIN);
    assert_eq!(goodbye(&mut rt), own(I_BYE));
}

/// A line others follow without a choice has its own walk-away topic, up
/// to its end and no longer.
#[test]
fn backing_out_of_a_chain_is_out_of_the_line_being_said() {
    let chain = |topic: u32| {
        let (mut rt, _) = booted();
        rt.dialogue_start(own(KEEPER));
        let said = rt.dialogue_choose(own(KEEPER), own(topic));
        assert_eq!(said.len(), 2);
        (rt, said)
    };
    for topic in [T_ASK_ON, T_ASK_LAST] {
        let (mut rt, said) = chain(topic);
        let lines = rt.dialogue_back_out(own(KEEPER), &said);
        assert_eq!(texts(&lines), ["Then you are under arrest."]);
        assert_eq!(rt.dialogue_with(), None);
        rt.run_ops(1_000_000);
        assert_eq!(traces(&mut rt), ["begin"], "once");
    }
    let (mut rt, said) = chain(T_ASK_ON);
    let lines = rt.dialogue_back_out(own(KEEPER), &said[1..]);
    assert_eq!(lines[0].info, own(I_BYE));
}

#[test]
fn a_scripts_say_leaves_the_walk_away_of_the_conversation() {
    let (mut rt, _) = asked(T_ASK);
    let room = ObjRef::new(form_handle(own(T_ROOM)), "Topic");
    rt.vm_mut().call_method(
        ObjRef::new(form_handle(own(GUARD)), "Actor"),
        "Say",
        vec![Value::Object(room), Value::None, Value::Bool(false)],
    );
    rt.run_ops(1_000_000);
    rt.take_say_requests();
    assert_eq!(rt.dialogue_end(own(KEEPER))[0].info, own(I_REFUSE));
}

// -------------------------------------------- activation without a menu

/// Speakers of [`lone_plugin`]: a hello and nothing else, a goodbye
/// hello, a hello with links, a hello that runs on into a goodbye, a hello
/// and a topic, a blocking greeting with a prompt, one without.
const LONE: u32 = 0x0100_0B00;
const LONE_BYE: u32 = 0x0100_0B01;
const LONE_LINKS: u32 = 0x0100_0B02;
const LONE_CHAIN: u32 = 0x0100_0B03;
const LONE_TOPIC: u32 = 0x0100_0B04;
const LONE_BLOCK: u32 = 0x0100_0B05;
const LONE_MUTE_BLOCK: u32 = 0x0100_0B06;
const LONE_ALL: [u32; 7] = [
    LONE,
    LONE_BYE,
    LONE_LINKS,
    LONE_CHAIN,
    LONE_TOPIC,
    LONE_BLOCK,
    LONE_MUTE_BLOCK,
];
const LONE_QUEST: u32 = 0x0100_0D20;

/// The NPC of the speaker `r`.
fn base_of(r: u32) -> u32 {
    r - 0x100
}

fn is(r: u32) -> Vec<u8> {
    ctda(EQ, 1.0, GET_IS_ID, base_of(r), 0)
}

fn lone_plugin() -> Vec<u8> {
    let sge = sky_records::quest::QUEST_START_GAME_ENABLED;
    let mut f = tes4(0, 0, &["Test.esm"], None);
    let npcs: Vec<u8> = LONE_ALL
        .iter()
        .flat_map(|&r| record(b"NPC_", 0, base_of(r), &sub(b"EDID", &zstr("Lone"))))
        .collect();
    f.extend(group(*b"NPC_", 0, &npcs));
    f.extend(group(*b"QUST", 0, &quest(LONE_QUEST, "Lone", sge, 0, &[])));
    let top = BRANCH_TOP_LEVEL;
    let mut branches = branch(0x0100_3100, LONE_QUEST, top, 0x0100_1100);
    for (b, t) in [(0x0100_3101, 0x0100_1101), (0x0100_3102, 0x0100_1102)] {
        branches.extend(branch(b, LONE_QUEST, BRANCH_BLOCKING, t));
    }
    f.extend(group(*b"DLBR", 0, &branches));

    let says = |id: u32, line, who: u32| info(id, line).cond(is(who));
    let mut greet = says(0x0100_2206, "Stop there.", LONE_BLOCK);
    greet.prompt = Some("What is it?");
    let custom = |id, text, infos: &[I]| topic(id, "", text, LONE_QUEST, b"CUST", 50.0, infos);
    let topics = [
        topic(
            0x0100_1103,
            "",
            None,
            LONE_QUEST,
            b"HELO",
            50.0,
            &[
                says(0x0100_2200, "Hm.", LONE),
                says(0x0100_2201, "Go away.", LONE_BYE).flags(INFO_GOODBYE),
                says(0x0100_2202, "Well?", LONE_LINKS).links(&[0x0100_1104]),
                says(0x0100_2203, "Listen.", LONE_CHAIN)
                    .flags(INFO_INVISIBLE_CONTINUE)
                    .links(&[0x0100_1105]),
                says(0x0100_2204, "Yes?", LONE_TOPIC),
            ],
        ),
        topic(
            0x0100_1106,
            "",
            None,
            LONE_QUEST,
            b"GBYE",
            50.0,
            &[info(0x0100_2207, "Farewell.")],
        ),
        custom(
            0x0100_1100,
            Some("Ask."),
            &[says(0x0100_2205, "Ask away.", LONE_TOPIC)],
        ),
        custom(0x0100_1101, None, &[greet]),
        custom(
            0x0100_1102,
            None,
            &[says(0x0100_2208, "Halt.", LONE_MUTE_BLOCK)],
        ),
        custom(0x0100_1104, Some("Fine."), &[info(0x0100_2209, "Good.")]),
        custom(
            0x0100_1105,
            None,
            &[info(0x0100_220A, "Now go.").flags(INFO_GOODBYE)],
        ),
    ]
    .concat();
    f.extend(group(*b"DIAL", 0, &topics));

    let refs: Vec<u8> = LONE_ALL
        .iter()
        .flat_map(|&r| placed(b"ACHR", r, 0x400, base_of(r), [0.0; 3], None, None))
        .collect();
    let label = 0x0100_0901u32.to_le_bytes();
    let mut contents = record(b"CELL", 0, 0x0100_0901, &sub(b"EDID", &zstr("Alone")));
    contents.extend(group(label, 6, &group(label, 8, &refs)));
    let subblock = group(1i32.to_le_bytes(), 3, &contents);
    f.extend(group(*b"CELL", 0, &group(1i32.to_le_bytes(), 2, &subblock)));
    f
}

fn alone() -> Runtime {
    let world = world_of(vec![("Test.esm", plugin()), ("Lone.esp", lone_plugin())]);
    let mut src = MemorySource::default();
    for s in library().iter().chain(game_scripts().iter()) {
        src.insert(s.name(), s.build());
    }
    let mut rt = Runtime::new(world, src, MemoryLog::default());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt
}

/// Whether activating `speaker` opens the menu.
fn opens(rt: &mut Runtime, speaker: u32) -> bool {
    let lines = rt.dialogue_start(own(speaker));
    let menu = rt.dialogue_opens_menu(own(speaker), &lines);
    rt.dialogue_close(own(speaker));
    menu
}

#[test]
fn only_a_speaker_with_something_to_discuss_opens_the_menu() {
    let mut rt = alone();
    assert!(!opens(&mut rt, LONE));
    assert!(!opens(&mut rt, LONE_BYE));
    assert!(opens(&mut rt, LONE_LINKS));
    // It ends in a goodbye, but does not start with one.
    assert!(opens(&mut rt, LONE_CHAIN));
    assert!(opens(&mut rt, LONE_TOPIC));
    assert!(opens(&mut rt, LONE_BLOCK));
    assert!(!opens(&mut rt, LONE_MUTE_BLOCK));
    // A guard that arrests always has its say in the menu.
    rt.set_arresting(Some(own(LONE_BYE)));
    assert!(opens(&mut rt, LONE_BYE));
    assert!(!opens(&mut rt, LONE));
}

#[test]
fn a_blocking_greeting_with_a_prompt_lists_that_topic_alone() {
    let mut rt = alone();
    assert_eq!(texts(&rt.dialogue_start(own(LONE_BLOCK))), ["Stop there."]);
    assert_eq!(list(&mut rt, LONE_BLOCK), ["What is it?"]);
}

#[test]
fn a_free_line_is_no_conversation_and_keeps_the_speaker_busy() {
    let mut rt = alone();
    let mut said = Vec::new();
    for who in [LONE, LONE_TOPIC] {
        rt.dialogue_start(own(who));
        said.push(rt.dialogue_say_free(own(who)));
        assert_eq!(rt.dialogue_with(), None);
    }
    assert_ne!(said[0], said[1]);
    assert_eq!(rt.ambient_speaking(), [own(LONE), own(LONE_TOPIC)]);
    // Not listed for a frame (the AI does not run them yet): still busy.
    rt.ambient_update(0.1, &[]);
    assert_eq!(rt.ambient_speaking(), [own(LONE), own(LONE_TOPIC)]);
    // Neither a bark nor another line of its own while it speaks.
    assert!(!rt.favor_line(own(LONE), *b"HELO"));
    rt.say_finished(said[0]);
    assert_eq!(rt.ambient_speaking(), [own(LONE_TOPIC)]);
    assert!(rt.favor_line(own(LONE), *b"HELO"));
}

#[test]
fn an_activation_counts_as_the_approach_hello() {
    use sky_runtime::ambient::{Mood, Nearby};
    let mut rt = alone();
    let near = |distance| {
        [Nearby {
            actor: own(LONE),
            distance,
            sees_player: true,
            mood: Mood::Calm,
            at: [0.0; 3],
            overrides: Default::default(),
        }]
    };
    // Activated while listed out of earshot, or before it was listed.
    for listed in [true, false] {
        rt.ambient_update(0.1, &[]);
        if listed {
            rt.ambient_update(0.1, &near(2000.0));
        }
        rt.dialogue_start(own(LONE));
        let id = rt.dialogue_say_free(own(LONE));
        rt.ambient_update(0.1, &near(50.0));
        rt.say_finished(id);
        rt.ambient_update(0.1, &near(50.0));
        assert!(rt.take_say_requests().is_empty(), "listed {listed}");
    }
}

#[test]
fn an_actor_activated_from_behind_does_not_greet_after_its_line() {
    use sky_runtime::ambient::{Mood, Nearby};
    let mut rt = alone();
    let near = |sees_player| {
        [Nearby {
            actor: own(LONE),
            distance: 50.0,
            sees_player,
            mood: Mood::Calm,
            at: [0.0; 3],
            overrides: Default::default(),
        }]
    };
    // It has not seen the player for longer than `fAIGreetingTimer`, and
    // does so only once it has turned to answer.
    for _ in 0..3 {
        rt.ambient_update(3.0, &near(false));
    }
    rt.dialogue_start(own(LONE));
    let id = rt.dialogue_say_free(own(LONE));
    rt.ambient_update(0.1, &near(false));
    rt.ambient_update(0.1, &near(true));
    rt.say_finished(id);
    rt.ambient_update(0.1, &near(true));
    assert!(rt.take_say_requests().is_empty());
}

/// What a speaker's traits rule out is kept per speaker; a leveled actor
/// picked anew has other traits, though no save was loaded.
#[test]
fn an_actor_picked_anew_says_the_lines_of_its_new_voice() {
    let (mut rt, _) = booted();
    for (player, line) in [(1, "Private here."), (30, "Sergeant here.")] {
        rt.set_player_level(player);
        let said = rt.dialogue_start(own(PICKED));
        assert_eq!(texts(&said), [line], "at {player}");
        rt.dialogue_close(own(PICKED));
    }
}

/// "Hours Until Reset" (CK wiki "Topic Info"): after the line, that speaker
/// does not say it for that long, with or without Say Once; another does.
/// Say Once counts for each speaker too.
#[test]
fn reset_hours_and_say_once_count_for_each_speaker() {
    let (mut rt, _) = booted();
    let say = |rt: &mut Runtime, who: u32, topic: u32| {
        rt.dialogue_start(own(who));
        let said = texts(&rt.dialogue_choose(own(who), own(topic)));
        rt.dialogue_close(own(who));
        said
    };
    // Two reset hours and no Say Once, then what follows it.
    assert_eq!(say(&mut rt, KEEPER, T_COOLDOWN), ["Fresh bread."]);
    assert_eq!(say(&mut rt, KEEPER, T_COOLDOWN), ["Nothing new."]);
    assert_eq!(say(&mut rt, GUARD, T_COOLDOWN), ["Fresh bread."]);
    // Say Once: the keeper's is spent, not the guard's.
    assert_eq!(say(&mut rt, KEEPER, T_ROOM), ["First time."]);
    assert_eq!(say(&mut rt, KEEPER, T_ROOM), ["Again."]);
    assert_eq!(say(&mut rt, GUARD, T_ROOM), ["First time."]);
    // It all survives a load, over a running game too.
    let snap = rt.snapshot();
    let (mut copy, _) = booted();
    say(&mut copy, GUARD, T_COOLDOWN);
    say(&mut copy, KEEPER, T_ASIDE);
    copy.restore(&snap);
    assert_eq!(copy.snapshot(), snap);
    assert_eq!(say(&mut copy, KEEPER, T_COOLDOWN), ["Nothing new."]);
    // Over: said again, and the entries are kept no longer.
    copy.advance_time(Duration::from_secs(1), false, 2.5);
    assert!(copy.snapshot().dialogue_said_by.is_empty());
    assert_eq!(say(&mut copy, KEEPER, T_COOLDOWN), ["Fresh bread."]);
}

/// A save from before speakers were kept says who said nothing: its Say
/// Once responses stay said for everybody, as they were.
#[test]
fn what_an_older_save_has_said_once_is_said_for_everybody() {
    let (mut rt, _) = booted();
    rt.dialogue_start(own(KEEPER));
    rt.dialogue_choose(own(KEEPER), own(T_ROOM));
    let mut snap = rt.snapshot();
    // As `sky-save` reads such a save.
    snap.dialogue_said_by.clear();
    snap.dialogue_said_by_all = snap.dialogue_said.iter().map(|s| s.0).collect();
    let (mut copy, _) = booted();
    copy.restore(&snap);
    let room = |rt: &mut Runtime, who: u32| {
        rt.dialogue_start(own(who));
        texts(&rt.dialogue_choose(own(who), own(T_ROOM)))
    };
    assert_eq!(room(&mut copy, GUARD), ["Again."]);
    // Its two reset hours over, it is one speaker's again.
    copy.advance_time(Duration::from_secs(1), false, 2.5);
    assert_eq!(room(&mut copy, GUARD), ["First time."]);
    assert_eq!(room(&mut copy, KEEPER), ["First time."]);
}
