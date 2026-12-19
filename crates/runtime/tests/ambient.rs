//! Ambient lines over a synthetic plugin: hellos, idle comments and combat
//! barks said through the same path as a script's `Say`.
mod common;

use std::time::Duration;

use common::*;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::ambient::{MAX_ACTORS, MAX_LINES, Mood, Nearby};
use sky_runtime::{DialogueText, Runtime, ScriptedSay};

const VOICE: u32 = 0x0100_0810;
const NPC: u32 = 0x0100_0820;
const Q: u32 = 0x0100_0D30;
const FIRST_ACTOR: u32 = 0x0100_0A40;
const ACTORS: u32 = 6;

fn own(local: u32) -> GlobalFormId {
    GlobalFormId::new(1, local & 0xFF_FFFF)
}

fn u32b(x: u32) -> Vec<u8> {
    x.to_le_bytes().to_vec()
}

fn topic(id: u32, subtype: &[u8; 4], line: &str) -> Vec<u8> {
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
    f.extend(group(
        *b"NPC_",
        0,
        &record(
            b"NPC_",
            0,
            NPC,
            &[sub(b"EDID", &zstr("Citizen")), sub(b"VTCK", &u32b(VOICE))].concat(),
        ),
    ));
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
    f.extend(group(*b"DIAL", 0, &topics));
    let refs: Vec<u8> = (0..ACTORS)
        .flat_map(|i| {
            placed(
                b"ACHR",
                FIRST_ACTOR + i,
                0x400,
                NPC,
                [i as f32 * 40.0, 0.0, 0.0],
                None,
                None,
            )
        })
        .collect();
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
