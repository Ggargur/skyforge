//! Ambient lines over a synthetic plugin: hellos, idle comments and combat
//! barks said through the same path as a script's `Say`.
use crate::common;

use std::time::Duration;

use common::*;
use sky_conditions::{Against, Cond, Param};
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource};
use sky_records::condition::{Operator, RunOn};
use sky_records::package::{InterruptOverride, interrupt};
use sky_runtime::actor_values::{Hit, HitOutcome};
use sky_runtime::ambient::{MAX_ACTORS, MAX_LINES, Mood, Nearby};
use sky_runtime::crime::CrimeKind;
use sky_runtime::{DialogueText, Runtime, ScriptedSay};

const VOICE: u32 = 0x0100_0810;
const NPC: u32 = 0x0100_0820;
const Q: u32 = 0x0100_0D30;
const FIRST_ACTOR: u32 = 0x0100_0A40;
const ACTORS: u32 = 6;
/// A crime faction that keeps a bounty with the game settings' values.
const CRIME_FACTION: u32 = 0x0100_0B00;
/// Packages: every interrupt flag, and none.
const ALL_FLAGS: u32 = 0x0100_0C00;
const NO_FLAGS: u32 = 0x0100_0C01;
/// Two of one faction who are foes of each other; the first is a friend
/// of the player, by relationship alone.
const FRIEND_NPC: u32 = 0x0100_0821;
const FOE_NPC: u32 = 0x0100_0822;
const FRIEND: u32 = 0x0100_0A50;
const FOE: u32 = 0x0100_0A51;

fn own(local: u32) -> GlobalFormId {
    GlobalFormId::new(1, local & 0xFF_FFFF)
}

fn u32b(x: u32) -> Vec<u8> {
    x.to_le_bytes().to_vec()
}

fn topic(id: u32, subtype: &[u8; 4], line: &str) -> Vec<u8> {
    topic_if(id, subtype, line, &[])
}

/// A topic whose response has the `conditions`.
fn topic_if(id: u32, subtype: &[u8; 4], line: &str, conditions: &[u8]) -> Vec<u8> {
    let b = [
        sub(b"EDID", &zstr(&format!("Topic{id:X}"))),
        sub(b"PNAM", &50.0f32.to_le_bytes()),
        sub(b"QNAM", &u32b(Q)),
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
        conditions.to_vec(),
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

fn plugin_with_actors() -> Vec<u8> {
    let sge = sky_records::quest::QUEST_START_GAME_ENABLED;
    let mut f = tes4(0, 0, &["Test.esm"], None);
    f.extend(group(
        *b"VTYP",
        0,
        &record(b"VTYP", 0, VOICE, &sub(b"EDID", &zstr("MaleNord"))),
    ));
    let citizen = [sub(b"EDID", &zstr("Citizen")), sub(b"VTCK", &u32b(VOICE))].concat();
    let member = sub(b"SNAM", &[u32b(CRIME_FACTION), vec![0; 4]].concat());
    let member = [member, citizen.clone()].concat();
    let npcs = [
        record(b"NPC_", 0, NPC, &citizen),
        record(b"NPC_", 0, FRIEND_NPC, &member),
        record(b"NPC_", 0, FOE_NPC, &member),
    ];
    f.extend(group(*b"NPC_", 0, &npcs.concat()));
    // `RELA` ranks: 3 friend, 6 foe.
    let rela = |id, a, b, rank: u8| {
        let data = [u32b(a), u32b(b), vec![rank, 0, 0, 0], u32b(0)].concat();
        record(b"RELA", 0, id, &sub(b"DATA", &data))
    };
    let relations = [
        rela(0x0100_0C10, FRIEND_NPC, 0x7, 3),
        rela(0x0100_0C11, FOE_NPC, FRIEND_NPC, 6),
    ];
    f.extend(group(*b"RELA", 0, &relations.concat()));
    let mut q = sub(b"EDID", &zstr("Ambient"));
    q.extend(sub(b"DNAM", &dnam(sge)));
    q.extend(sub(b"NEXT", &[]));
    let mut idx = 10u16.to_le_bytes().to_vec();
    idx.extend([0, 0]);
    q.extend(sub(b"INDX", &idx));
    f.extend(group(*b"QUST", 0, &record(b"QUST", 0, Q, &q)));
    let mut topics = topic(0x0100_1300, b"HELO", "Well met.");
    topics.extend(topic(0x0100_1301, b"IDLE", "Quiet day."));
    topics.extend(topic(0x0100_1302, b"NOTC", "To arms!"));
    topics.extend(topic(0x0100_1303, b"COTN", "That is over."));
    topics.extend(topic(0x0100_1304, b"ATCK", "Die!"));
    topics.extend(topic(0x0100_1305, b"TAUT", "Coward."));
    topics.extend(topic(0x0100_1306, b"HIT_", "Ow!"));
    topics.extend(topic(0x0100_1307, b"BLOC", "Not today."));
    topics.extend(topic(0x0100_1308, b"POAT", "Take this!"));
    topics.extend(topic(0x0100_1309, b"BLED", "I yield..."));
    topics.extend(topic(0x0100_130A, b"DETH", "Argh!"));
    topics.extend(topic(0x0100_130B, b"STEA", "Thief!"));
    topics.extend(topic(0x0100_130C, b"ASSA", "Guards!"));
    topics.extend(topic(0x0100_130D, b"BASH", "Hunh!"));
    topics.extend(topic(0x0100_130E, b"FLEE", "Leave me alone!"));
    topics.extend(topic(0x0100_130F, b"NOTA", "Did you hear something?"));
    topics.extend(topic(0x0100_1310, b"ALIL", "Anybody there?"));
    topics.extend(topic(0x0100_1311, b"ALTC", "Now you're mine!"));
    topics.extend(topic(0x0100_1312, b"ALTN", "Must have been nothing."));
    topics.extend(topic(0x0100_1313, b"COLO", "Where'd you go?"));
    topics.extend(topic(0x0100_1314, b"LOIL", "I know you're here."));
    topics.extend(topic(0x0100_1315, b"LOTC", "There you are!"));
    topics.extend(topic(0x0100_1316, b"LOTN", "Must have run off."));
    topics.extend(topic(0x0100_1317, b"ASNC", "What have I done?"));
    // `GetRandomPercent <= 49`.
    let half = ctda(0xA0, 49.0, 77, 0, 0);
    topics.extend(topic_if(0x0100_1318, b"ACAC", "Watch it.", &half));
    f.extend(group(*b"DIAL", 0, &topics));
    f.extend(group(
        *b"FACT",
        0,
        &sky_world::perk_fixture::crime_faction(CRIME_FACTION, "TownCrime", 0x1040, None),
    ));
    let refs: Vec<u8> = (0..ACTORS)
        .map(|i| (FIRST_ACTOR + i, NPC, i as f32 * 40.0))
        .chain([(FRIEND, FRIEND_NPC, 400.0), (FOE, FOE_NPC, 440.0)])
        .flat_map(|(id, base, x)| placed(b"ACHR", id, 0x400, base, [x, 0.0, 0.0], None, None))
        .collect();
    let packages = [(ALL_FLAGS, 0x2FFu16), (NO_FLAGS, 0)]
        .map(|(id, flags)| {
            let pkdt = [
                &[0, 0, 0, 0, 18, 0, 0, 0][..],
                &flags.to_le_bytes(),
                &[0, 0],
            ]
            .concat();
            record(b"PACK", 0, id, &sub(b"PKDT", &pkdt))
        })
        .concat();
    f.extend(group(*b"PACK", 0, &packages));
    let label = 0x0100_0900u32.to_le_bytes();
    let mut contents = record(b"CELL", 0, 0x0100_0900, &sub(b"EDID", &zstr("Square")));
    contents.extend(group(label, 6, &group(label, 8, &refs)));
    let subblock = group(0i32.to_le_bytes(), 3, &contents);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    f
}

fn fresh() -> Runtime {
    let world = world_of(vec![
        ("Test.esm", plugin()),
        ("Ambient.esp", plugin_with_actors()),
    ]);
    let mut src = MemorySource::default();
    for s in library().iter().chain(game_scripts().iter()) {
        src.insert(s.name(), s.build());
    }
    let mut rt = Runtime::new(world, src, MemoryLog::default());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt
}

fn crime_faction() -> GlobalFormId {
    own(CRIME_FACTION)
}

fn actor(i: u32) -> GlobalFormId {
    own(FIRST_ACTOR + i)
}

fn near(i: u32, distance: f32, mood: Mood) -> Nearby {
    Nearby {
        actor: actor(i),
        distance,
        sees_player: true,
        mood,
        at: [distance, 0.0, 0.0],
        overrides: Default::default(),
    }
}

fn text(s: &ScriptedSay) -> String {
    match &s.lines[0].responses[0].text {
        Some(DialogueText::Inline(t)) => t.clone(),
        other => format!("{other:?}"),
    }
}

/// The lines asked for, as (speaker, text).
fn heard(rt: &mut Runtime) -> Vec<(GlobalFormId, String)> {
    let lines = rt.take_say_requests();
    let out = lines
        .iter()
        .map(|s| (s.lines[0].speaker, text(s)))
        .collect();
    for s in lines {
        rt.say_finished(s.id);
    }
    out
}

#[test]
fn an_actor_near_the_player_says_hello_once_through_the_say_path() {
    let mut rt = fresh();
    rt.ambient_update(0.25, &[near(0, 200.0, Mood::Calm)]);
    assert_eq!(heard(&mut rt), [(actor(0), "Well met.".to_owned())]);
    // It stays near: no second hello.
    for _ in 0..8 {
        rt.ambient_update(0.25, &[near(0, 200.0, Mood::Calm)]);
    }
    assert!(heard(&mut rt).is_empty());
}

#[test]
fn an_actor_out_of_range_or_not_seeing_the_player_does_not_greet() {
    let mut rt = fresh();
    rt.ambient_update(0.25, &[near(0, 900.0, Mood::Calm)]);
    let blind = Nearby {
        sees_player: false,
        ..near(1, 100.0, Mood::Calm)
    };
    rt.ambient_update(0.25, &[blind]);
    assert!(heard(&mut rt).is_empty());
}

#[test]
fn a_bump_line_rolls_its_chance_once() {
    let mut rt = fresh();
    let blind = |distance: f32| Nearby {
        sees_player: false,
        at: [0.0; 3],
        ..near(0, distance, Mood::Calm)
    };
    let mut said = 0;
    for _ in 0..100 {
        // Away for longer than `fCommentOnPlayerActionsTimer`.
        for _ in 0..5 {
            rt.ambient_update(5.0, &[blind(600.0)]);
        }
        rt.ambient_update(0.25, &[blind(40.0)]);
        said += heard(&mut rt).len();
    }
    // Each further roll would halve it.
    assert!((35..=65).contains(&said), "{said} of 100");
}

#[test]
fn idle_comments_come_after_the_settings_interval_and_not_before() {
    let mut rt = fresh();
    // Not greeting (no sight), within the idle range.
    let calm = Nearby {
        sees_player: false,
        ..near(0, 400.0, Mood::Calm)
    };
    // The masters' settings: 10 to 20 seconds.
    for _ in 0..39 {
        rt.ambient_update(0.25, &[calm]);
    }
    assert!(heard(&mut rt).is_empty(), "before ten seconds");
    for _ in 0..41 {
        rt.ambient_update(0.25, &[calm]);
    }
    assert_eq!(heard(&mut rt), [(actor(0), "Quiet day.".to_owned())]);
}

#[test]
fn a_fight_says_its_combat_lines_and_back_to_normal_when_it_ends() {
    let mut rt = fresh();
    rt.ambient_update(0.25, &[near(0, 50.0, Mood::Combat)]);
    // The first tick of a fight: the to-combat line (and no hello).
    assert_eq!(heard(&mut rt), [(actor(0), "To arms!".to_owned())]);
    let mut all = Vec::new();
    for _ in 0..160 {
        rt.ambient_update(0.25, &[near(0, 50.0, Mood::Combat)]);
        all.extend(heard(&mut rt).into_iter().map(|h| h.1));
    }
    assert!(all.iter().any(|l| l == "Die!"), "{all:?}");
    assert!(all.iter().any(|l| l == "Coward."), "{all:?}");
    rt.ambient_update(0.25, &[near(0, 50.0, Mood::Calm)]);
    assert_eq!(heard(&mut rt), [(actor(0), "That is over.".to_owned())]);
}

#[test]
fn nobody_speaks_while_the_player_talks_to_someone() {
    let mut rt = fresh();
    rt.dialogue_start(actor(5));
    rt.ambient_update(0.25, &[near(0, 100.0, Mood::Calm)]);
    assert!(heard(&mut rt).is_empty());
    rt.dialogue_end(actor(5));
    rt.ambient_update(0.25, &[near(0, 100.0, Mood::Calm)]);
    assert_eq!(heard(&mut rt).len(), 1);
}

#[test]
fn only_a_few_lines_are_said_at_once_and_the_rest_wait_for_room() {
    let mut rt = fresh();
    let all: Vec<_> = (0..ACTORS).map(|i| near(i, 100.0, Mood::Calm)).collect();
    rt.ambient_update(0.25, &all);
    // The host has not reported the lines over: no more than the limit.
    let lines = rt.take_say_requests();
    assert_eq!(lines.len(), MAX_LINES);
    rt.ambient_update(0.25, &all);
    assert!(rt.take_say_requests().is_empty());
    // As they end, the actors waiting greet.
    for s in lines {
        rt.say_finished(s.id);
    }
    rt.ambient_update(0.25, &all);
    let more = rt.take_say_requests();
    assert_eq!(more.len(), MAX_LINES.min(ACTORS as usize - MAX_LINES));
    let mut who: Vec<_> = more.iter().map(|s| s.lines[0].speaker).collect();
    who.sort();
    who.dedup();
    assert_eq!(who.len(), more.len(), "an actor greets once");
}

#[test]
fn an_actor_that_is_no_longer_listed_loses_its_timers() {
    let mut rt = fresh();
    rt.ambient_update(
        0.25,
        &[near(0, 100.0, Mood::Calm), near(1, 100.0, Mood::Calm)],
    );
    assert_eq!(rt.ambient_tracked(), 2);
    heard(&mut rt);
    // The player moved away: only one is around.
    rt.ambient_update(0.25, &[near(1, 100.0, Mood::Calm)]);
    assert_eq!(rt.ambient_tracked(), 1);
    // Back, it greets again.
    rt.ambient_update(
        0.25,
        &[near(0, 100.0, Mood::Calm), near(1, 100.0, Mood::Calm)],
    );
    assert_eq!(heard(&mut rt), [(actor(0), "Well met.".to_owned())]);
    rt.ambient_update(0.0, &[]);
    assert_eq!(rt.ambient_tracked(), 0);
}

#[test]
fn the_number_of_tracked_actors_is_bounded() {
    let mut rt = fresh();
    let many: Vec<_> = (0..MAX_ACTORS as u32 * 3)
        .map(|i| Nearby {
            actor: own(0x0100_7000 + i),
            distance: 900.0,
            sees_player: false,
            mood: Mood::Calm,
            at: [900.0, 0.0, 0.0],
            overrides: Default::default(),
        })
        .collect();
    rt.ambient_update(0.25, &many);
    assert_eq!(rt.ambient_tracked(), MAX_ACTORS);
}

#[test]
fn a_load_starts_the_timers_over_and_hostile_values_do_nothing() {
    let mut rt = fresh();
    rt.ambient_update(0.25, &[near(0, 100.0, Mood::Calm)]);
    assert_eq!(rt.take_say_requests().len(), 1);
    let snap = rt.snapshot();
    rt.restore(&snap);
    assert_eq!(rt.ambient_tracked(), 0);
    // Greets again after the load, since nothing of it was kept.
    rt.ambient_update(0.25, &[near(0, 100.0, Mood::Calm)]);
    assert_eq!(heard(&mut rt).len(), 1);
    // NaN and infinite numbers from the host are ignored, not stored.
    rt.ambient_update(f32::NAN, &[near(1, f32::NAN, Mood::Calm)]);
    rt.ambient_update(f32::INFINITY, &[near(1, f32::INFINITY, Mood::Calm)]);
    rt.ambient_update(-5.0, &[near(1, -1.0, Mood::Calm)]);
    rt.advance_time(Duration::from_millis(10), false, 0.0);
}

// ------------------------------------------------------ barks of events

fn runs(rt: &mut Runtime, i: u32, package: u32) {
    rt.package_changed(actor(i), None, Some(own(package)));
}

#[test]
fn a_package_without_the_flags_keeps_its_actor_from_greeting_and_chattering() {
    let mut rt = fresh();
    runs(&mut rt, 0, NO_FLAGS);
    runs(&mut rt, 1, ALL_FLAGS);
    let both = [near(0, 100.0, Mood::Calm), near(1, 100.0, Mood::Calm)];
    let mut all = Vec::new();
    for _ in 0..120 {
        rt.ambient_update(0.25, &both);
        all.extend(heard(&mut rt));
    }
    assert!(all.iter().all(|(a, _)| *a == actor(1)), "{all:?}");
    assert!(all.iter().any(|(_, t)| t == "Well met."), "{all:?}");
    assert!(all.iter().any(|(_, t)| t == "Quiet day."), "{all:?}");
    // The package changes: no greeting for a player already there, and
    // the next idle comment waits out a new timer.
    rt.package_changed(actor(0), Some(own(NO_FLAGS)), Some(own(ALL_FLAGS)));
    rt.ambient_update(0.25, &[near(0, 100.0, Mood::Calm)]);
    assert!(heard(&mut rt).is_empty());
}

#[test]
fn the_running_procedures_override_wins_over_the_package() {
    let mut rt = fresh();
    runs(&mut rt, 0, NO_FLAGS);
    runs(&mut rt, 1, ALL_FLAGS);
    let set = InterruptOverride {
        set: interrupt::HELLOS_TO_PLAYER,
        clear: 0,
    };
    let clear = InterruptOverride {
        set: 0,
        clear: interrupt::HELLOS_TO_PLAYER,
    };
    rt.ambient_update(
        0.25,
        &[
            Nearby {
                overrides: set,
                ..near(0, 100.0, Mood::Calm)
            },
            Nearby {
                overrides: clear,
                ..near(1, 100.0, Mood::Calm)
            },
        ],
    );
    assert_eq!(heard(&mut rt), [(actor(0), "Well met.".to_owned())]);
}

#[test]
fn a_load_keeps_the_rule_of_the_package_and_drops_the_override() {
    let mut rt = fresh();
    runs(&mut rt, 0, NO_FLAGS);
    let snap = rt.snapshot();
    rt.package_changed(actor(0), Some(own(NO_FLAGS)), Some(own(ALL_FLAGS)));
    rt.restore(&snap);
    rt.ambient_update(0.25, &[near(0, 100.0, Mood::Calm)]);
    assert!(heard(&mut rt).is_empty());
}

#[test]
fn a_friends_blow_is_commented_only_as_the_package_allows() {
    for (package, said) in [(NO_FLAGS, false), (ALL_FLAGS, true)] {
        let mut rt = fresh();
        runs(&mut rt, 0, package);
        rt.set_player_teammate(actor(0), true);
        rt.hit(blow(&rt, 0, 0.1));
        let lines = heard(&mut rt);
        assert_eq!(
            lines.contains(&(actor(0), "Ow!".to_owned())),
            said,
            "{lines:?}"
        );
    }
    // One who is no friend says it whatever the package.
    let mut rt = fresh();
    runs(&mut rt, 0, NO_FLAGS);
    rt.hit(blow(&rt, 0, 0.1));
    assert_eq!(heard(&mut rt), [(actor(0), "Ow!".to_owned())]);
}

#[test]
fn a_relationship_makes_a_friend_and_wins_over_a_shared_faction() {
    let blow_of = |attacker: Option<GlobalFormId>| {
        let mut rt = fresh();
        rt.package_changed(own(FRIEND), None, Some(own(NO_FLAGS)));
        let h = Hit {
            target: own(FRIEND),
            attacker: Some(attacker.unwrap_or(rt.player())),
            ..blow(&rt, 0, 0.1)
        };
        rt.hit(h);
        heard(&mut rt)
    };
    // The player, a friend by `RELA` and no teammate: the package forbids.
    assert_eq!(blow_of(None), []);
    // A foe of the same faction is no friend.
    assert_eq!(blow_of(Some(own(FOE))), [(own(FRIEND), "Ow!".to_owned())]);
}

#[test]
fn world_interactions_are_answered_from_the_package() {
    let mut rt = fresh();
    let asks = |rt: &Runtime, i, value: f32| {
        let c = Cond {
            function: 503,
            operator: Some(Operator::Equal),
            or: false,
            swap_subject_target: false,
            against: Against::Float(value),
            params: [Param::Number(0), Param::Number(0)],
            run_on: RunOn::Subject,
            reference: None,
            param3: -1,
            link_keyword: None,
        };
        rt.conditions_pass(actor(i), &[c])
    };
    runs(&mut rt, 0, NO_FLAGS);
    runs(&mut rt, 1, ALL_FLAGS);
    assert!(asks(&rt, 0, 0.0) && !asks(&rt, 0, 1.0));
    assert!(asks(&rt, 1, 1.0) && !asks(&rt, 1, 0.0));
    // The player has no package to allow them.
    let c = |value| Cond {
        function: 503,
        operator: Some(Operator::Equal),
        or: false,
        swap_subject_target: false,
        against: Against::Float(value),
        params: [Param::Number(0), Param::Number(0)],
        run_on: RunOn::Subject,
        reference: None,
        param3: -1,
        link_keyword: None,
    };
    assert!(rt.conditions_pass(rt.player(), &[c(0.0)]));
    assert!(!rt.conditions_pass(rt.player(), &[c(1.0)]));
}

fn blow(rt: &Runtime, target: u32, damage: f32) -> Hit {
    Hit {
        target: actor(target),
        attacker: Some(rt.player()),
        source: None,
        damage,
        power: false,
        blocked: false,
    }
}

#[test]
fn a_blow_that_hurts_makes_its_victim_say_so_and_not_again_at_once() {
    let mut rt = fresh();
    let h = blow(&rt, 0, 0.1);
    assert!(matches!(rt.hit(h), HitOutcome::Damaged(_)));
    assert_eq!(heard(&mut rt), [(actor(0), "Ow!".to_owned())]);
    // The next blow, a moment later, is not commented on...
    rt.hit(h);
    assert!(heard(&mut rt).is_empty());
    // ... but one after the pause (`fCombatDialogueAttackMinElapsedTime`,
    // five seconds) is.
    rt.ambient_update(6.0, &[]);
    rt.hit(h);
    assert_eq!(heard(&mut rt), [(actor(0), "Ow!".to_owned())]);
}

#[test]
fn a_blocked_blow_is_a_block_and_a_power_attack_is_the_attackers_line() {
    let mut rt = fresh();
    let h = Hit {
        blocked: true,
        power: true,
        attacker: Some(actor(1)),
        ..blow(&rt, 0, 0.1)
    };
    rt.hit(h);
    let mut lines = heard(&mut rt);
    lines.sort();
    assert_eq!(
        lines,
        [
            (actor(0), "Not today.".to_owned()),
            (actor(1), "Take this!".to_owned())
        ]
    );
}

#[test]
fn a_blow_that_kills_is_heard_though_the_speaker_is_dead() {
    let mut rt = fresh();
    assert_eq!(rt.hit(blow(&rt, 0, 1.0e6)), HitOutcome::Killed);
    let said = rt.take_say_requests();
    assert_eq!(said.len(), 1);
    assert_eq!(said[0].lines[0].speaker, actor(0));
    assert_eq!(text(&said[0]), "Argh!");
    assert!(said[0].stage.dying, "the host must not cut the line");
    // The dead are not hit again, and say nothing.
    let h = blow(&rt, 0, 1.0);
    assert_eq!(rt.hit(h), HitOutcome::Ignored);
    for s in said {
        rt.say_finished(s.id);
    }
    assert!(heard(&mut rt).is_empty());
}

#[test]
fn the_player_and_a_blow_that_does_nothing_make_no_bark() {
    let mut rt = fresh();
    let hurt_player = Hit {
        target: rt.player(),
        attacker: Some(actor(0)),
        ..blow(&rt, 0, 0.1)
    };
    rt.hit(hurt_player);
    assert!(heard(&mut rt).is_empty());
}

#[test]
fn witnesses_of_a_crime_say_what_they_saw_three_at_most() {
    let mut rt = fresh();
    let witnesses: Vec<_> = (0..5).map(actor).collect();
    let faction = crime_faction();
    rt.commit_crime_with(CrimeKind::Theft(50.0), faction, None, &witnesses);
    let lines = heard(&mut rt);
    assert_eq!(lines.len(), 3, "{lines:?}");
    assert!(lines.iter().all(|(_, t)| t == "Thief!"));
    // An assault has its own line; one nobody saw has none.
    rt.ambient_update(6.0, &[]);
    rt.commit_crime_with(CrimeKind::Assault, faction, None, &[actor(4)]);
    assert_eq!(heard(&mut rt), [(actor(4), "Guards!".to_owned())]);
    rt.ambient_update(6.0, &[]);
    rt.commit_crime_with(CrimeKind::Assault, faction, None, &[]);
    assert!(heard(&mut rt).is_empty());
}

#[test]
fn a_load_forgets_who_has_barked() {
    let mut rt = fresh();
    let h = blow(&rt, 0, 0.1);
    rt.hit(h);
    heard(&mut rt);
    // Within the pause: nothing.
    rt.hit(h);
    assert!(heard(&mut rt).is_empty());
    let snap = rt.snapshot();
    rt.restore(&snap);
    // The load started the barks over: the actor has no pause left.
    rt.hit(h);
    assert_eq!(heard(&mut rt), [(actor(0), "Ow!".to_owned())]);
}

#[test]
fn a_crime_that_costs_no_bounty_makes_the_victim_and_the_witnesses_say_the_no_crime_line() {
    let mut rt = fresh();
    // The victim has no crime faction: nothing is added to any bounty, and
    // the lines are the `...NC` ones, the victim's first.
    assert_eq!(
        rt.commit_crime(CrimeKind::Assault, actor(0), &[actor(1), actor(0)]),
        None
    );
    let mut lines = heard(&mut rt);
    lines.sort();
    assert_eq!(
        lines,
        [
            (actor(0), "What have I done?".to_owned()),
            (actor(1), "What have I done?".to_owned())
        ]
    );
    // A theft from what an actor owns has no `STFN` line in these
    // records: the witness says the plain one.
    rt.ambient_update(6.0, &[]);
    assert_eq!(rt.report_theft(actor(0), 5.0, &[actor(2)]), None);
    assert_eq!(heard(&mut rt), [(actor(2), "Thief!".to_owned())]);
}

#[test]
fn a_victim_that_saw_nothing_says_nothing() {
    let mut rt = fresh();
    assert_eq!(rt.report_theft(actor(0), 5.0, &[]), None);
    assert_eq!(rt.commit_crime(CrimeKind::Assault, actor(0), &[]), None);
    assert!(heard(&mut rt).is_empty());
    rt.commit_crime(CrimeKind::Assault, actor(0), &[actor(1)]);
    assert_eq!(heard(&mut rt), [(actor(1), "What have I done?".to_owned())]);
}

#[test]
fn the_victims_no_crime_line_takes_the_place_of_its_cry_of_pain() {
    let mut rt = fresh();
    rt.hit(blow(&rt, 0, 0.1));
    rt.note_assaulted(actor(0));
    rt.commit_crime(CrimeKind::Assault, actor(0), &[actor(0)]);
    assert_eq!(heard(&mut rt), [(actor(0), "What have I done?".to_owned())]);
    // A crime that costs a bounty leaves the cry of pain.
    rt.ambient_update(6.0, &[]);
    rt.hit(blow(&rt, 1, 0.1));
    rt.commit_crime_with(
        CrimeKind::Assault,
        crime_faction(),
        Some(actor(1)),
        &[actor(1)],
    );
    assert_eq!(heard(&mut rt), [(actor(1), "Ow!".to_owned())]);
}

#[test]
fn those_that_fight_the_player_or_would_say_no_no_crime_line() {
    let mut rt = fresh();
    let player = rt.player();
    rt.set_combat_target(actor(1), Some(player));
    rt.set_actor_value(actor(2), "Aggression", 2.0);
    rt.commit_crime(
        CrimeKind::Assault,
        actor(0),
        &[actor(1), actor(2), actor(3)],
    );
    let mut lines = heard(&mut rt);
    lines.sort();
    assert_eq!(
        lines,
        [
            (actor(1), "Guards!".to_owned()),
            (actor(2), "Guards!".to_owned()),
            (actor(3), "What have I done?".to_owned())
        ]
    );
}

#[test]
fn a_crime_that_costs_a_bounty_keeps_the_plain_line() {
    let mut rt = fresh();
    let (faction, victim) = (crime_faction(), Some(actor(0)));
    assert!(
        rt.commit_crime_with(CrimeKind::Assault, faction, victim, &[actor(1)])
            .is_some()
    );
    // The witness, not the victim, and the line of a crime.
    assert_eq!(heard(&mut rt), [(actor(1), "Guards!".to_owned())]);
}

#[test]
fn an_actor_with_no_line_for_what_it_saw_waits_before_looking_again() {
    let mut rt = fresh();
    let faction = crime_faction();
    // Nobody says anything of a pickpocketing in these records.
    rt.commit_crime_with(CrimeKind::Pickpocket, faction, None, &[actor(3)]);
    assert!(heard(&mut rt).is_empty());
    // Within the pause it does not look again, not even for a line it has.
    rt.commit_crime_with(CrimeKind::Assault, faction, None, &[actor(3)]);
    assert!(heard(&mut rt).is_empty());
    rt.ambient_update(6.0, &[]);
    rt.commit_crime_with(CrimeKind::Assault, faction, None, &[actor(3)]);
    assert_eq!(heard(&mut rt), [(actor(3), "Guards!".to_owned())]);
}

// ------------------------------------------- bash, flee and detection

#[test]
fn an_actor_that_bashes_or_flees_says_so_and_then_waits() {
    let mut rt = fresh();
    assert!(rt.bash_bark(actor(0)));
    assert!(rt.flee_bark(actor(1)));
    let mut lines = heard(&mut rt);
    lines.sort();
    assert_eq!(
        lines,
        [
            (actor(0), "Hunh!".to_owned()),
            (actor(1), "Leave me alone!".to_owned())
        ]
    );
    // Not again at once, and the player does not bark.
    assert!(!rt.bash_bark(actor(0)));
    let player = rt.player();
    assert!(!rt.flee_bark(player));
    rt.ambient_update(6.0, &[]);
    assert!(rt.bash_bark(actor(0)));
    assert_eq!(heard(&mut rt), [(actor(0), "Hunh!".to_owned())]);
}

#[test]
fn a_dead_actor_does_not_flee_aloud() {
    let mut rt = fresh();
    rt.hit(blow(&rt, 0, 1.0e6));
    heard(&mut rt);
    rt.ambient_update(6.0, &[]);
    assert!(!rt.flee_bark(actor(0)));
}

#[test]
fn the_blow_that_drives_an_actor_off_does_not_silence_its_flight() {
    let mut rt = fresh();
    // Its `HIT_` line is not said yet: the cry takes its place.
    rt.hit(blow(&rt, 0, 0.1));
    assert!(rt.flee_bark(actor(0)));
    assert_eq!(heard(&mut rt), [(actor(0), "Leave me alone!".to_owned())]);
    // The line is over and the pause still runs.
    rt.hit(blow(&rt, 1, 0.1));
    assert_eq!(heard(&mut rt), [(actor(1), "Ow!".to_owned())]);
    assert!(rt.flee_bark(actor(1)));
    assert_eq!(heard(&mut rt), [(actor(1), "Leave me alone!".to_owned())]);
}

#[test]
fn a_flight_during_a_line_cries_out_when_it_ends() {
    let mut rt = fresh();
    rt.hit(blow(&rt, 0, 0.1));
    // The host voices the `HIT_` line: it is not cut off.
    let hit = rt.take_say_requests();
    assert_eq!(text(&hit[0]), "Ow!");
    assert!(!rt.flee_bark(actor(0)));
    assert!(heard(&mut rt).is_empty());
    // Not listed as nearby meanwhile: the cry is still owed.
    rt.ambient_update(0.25, &[]);
    rt.say_finished(hit[0].id);
    assert_eq!(heard(&mut rt), [(actor(0), "Leave me alone!".to_owned())]);
    // Once.
    assert!(heard(&mut rt).is_empty());
}

#[test]
fn noticing_the_player_and_losing_it_are_said_through_the_states() {
    let mut rt = fresh();
    let blind = |i, mood| Nearby {
        sees_player: false,
        ..near(i, 400.0, mood)
    };
    // It was calm; it notices, then fights.
    rt.ambient_update(0.25, &[blind(0, Mood::Calm)]);
    heard(&mut rt);
    rt.ambient_update(0.25, &[blind(0, Mood::Alert)]);
    assert_eq!(
        heard(&mut rt),
        [(actor(0), "Did you hear something?".to_owned())]
    );
    // Alert for long enough, it calls out (10 to 25 s).
    let mut idle = Vec::new();
    for _ in 0..100 {
        rt.ambient_update(0.25, &[blind(0, Mood::Alert)]);
        idle.extend(heard(&mut rt));
    }
    assert!(
        idle.iter().all(|(_, t)| t == "Anybody there?") && !idle.is_empty(),
        "{idle:?}"
    );
    rt.ambient_update(0.25, &[blind(0, Mood::Combat)]);
    assert_eq!(heard(&mut rt), [(actor(0), "Now you're mine!".to_owned())]);
    // The player sneaks away: lost, idle, found again.
    rt.ambient_update(0.25, &[blind(0, Mood::Lost)]);
    assert_eq!(heard(&mut rt), [(actor(0), "Where'd you go?".to_owned())]);
    let mut idle = Vec::new();
    for _ in 0..110 {
        rt.ambient_update(0.25, &[blind(0, Mood::Lost)]);
        idle.extend(heard(&mut rt));
    }
    assert!(
        idle.iter().all(|(_, t)| t == "I know you're here.") && !idle.is_empty(),
        "{idle:?}"
    );
    rt.ambient_update(0.25, &[blind(0, Mood::Combat)]);
    assert_eq!(heard(&mut rt), [(actor(0), "There you are!".to_owned())]);
    // Lost again and given up.
    rt.ambient_update(0.25, &[blind(0, Mood::Lost)]);
    heard(&mut rt);
    rt.ambient_update(0.25, &[blind(0, Mood::Calm)]);
    assert_eq!(
        heard(&mut rt),
        [(actor(0), "Must have run off.".to_owned())]
    );
}

#[test]
fn an_alert_actor_calming_down_says_it_was_nothing() {
    let mut rt = fresh();
    rt.ambient_update(0.25, &[near(0, 400.0, Mood::Calm)]);
    heard(&mut rt);
    rt.ambient_update(0.25, &[near(0, 400.0, Mood::Alert)]);
    heard(&mut rt);
    // Within the ten seconds it does not say it (the meter flickers).
    rt.ambient_update(0.25, &[near(0, 400.0, Mood::Calm)]);
    assert!(heard(&mut rt).is_empty());
    for _ in 0..3 {
        rt.ambient_update(5.0, &[near(0, 400.0, Mood::Calm)]);
    }
    heard(&mut rt);
    rt.ambient_update(0.25, &[near(0, 400.0, Mood::Alert)]);
    heard(&mut rt);
    for _ in 0..3 {
        rt.ambient_update(5.0, &[near(0, 400.0, Mood::Alert)]);
    }
    heard(&mut rt);
    rt.ambient_update(0.25, &[near(0, 400.0, Mood::Calm)]);
    assert_eq!(
        heard(&mut rt),
        [(actor(0), "Must have been nothing.".to_owned())]
    );
}

#[test]
fn a_load_starts_the_detection_states_over() {
    let mut rt = fresh();
    rt.ambient_update(0.25, &[near(0, 400.0, Mood::Calm)]);
    heard(&mut rt);
    rt.ambient_update(0.25, &[near(0, 400.0, Mood::Alert)]);
    heard(&mut rt);
    let snap = rt.snapshot();
    rt.restore(&snap);
    assert_eq!(rt.ambient_tracked(), 0);
    // An actor already alert when it is first seen is a new notice.
    rt.ambient_update(0.25, &[near(0, 400.0, Mood::Alert)]);
    assert_eq!(
        heard(&mut rt),
        [(actor(0), "Did you hear something?".to_owned())]
    );
}
