//! `OnLocationChange` (#514): the player and actors are told of another
//! location, once, and not of where they were first.

use sky_esp::testutil::{group, record, sub, zstr};
use sky_papyrus::testutil::Script;
use sky_papyrus::{MemoryLog, MemorySource, Value};
use sky_runtime::{Message, Runtime, form_handle};

use crate::common::*;
use crate::whereabouts::{FARM, FARM_LOC, HOUSE, HOUSE_LOC, MAN, WORLD_LOC, plugin};

const WATCH: u32 = 0xD20;
const PLAYER: u32 = 0x14;
/// Grid cell (1, 0) of the world, with the world's location.
const FIELD: u32 = 0xE03;

/// A handler that traces its owner and the two locations.
fn says(name: &str, who: &str) -> Script {
    let code = format!(
        "Cast ::s a\nCast ::t b\nStrCat ::s \"{who} \" ::s\nStrCat ::s ::s \" > \"\n\
         StrCat ::s ::s ::t\nCallStatic Debug Trace ::NoneVar ::s 0"
    );
    let f = sky_papyrus::testutil::Func::new("None")
        .params(&[("a", "Location"), ("b", "Location")])
        .locals(&[("::NoneVar", "None"), ("::s", "String"), ("::t", "String")])
        .code(&code);
    Script::new(name)
        .extends("ReferenceAlias")
        .func("", "OnLocationChange", f)
}

fn booted() -> (Runtime, MemoryLog) {
    let quest = [
        sub(b"EDID", &zstr("Watch")),
        sub(
            b"VMAD",
            &quest_vmad(
                &[],
                "QF_Watch",
                &[],
                WATCH,
                &[(0, "PlayerWatch"), (1, "ManWatch")],
            ),
        ),
        sub(b"DNAM", &dnam(sky_records::quest::QUEST_START_GAME_ENABLED)),
        alias(0, "Player", b"ALFR", PLAYER),
        alias(1, "Man", b"ALFR", MAN),
    ]
    .concat();
    let mut file = plugin();
    file.extend(group(*b"QUST", 0, &record(b"QUST", 0, WATCH, &quest)));
    let mut src = MemorySource::default();
    let mut scripts = library();
    scripts.push(says("PlayerWatch", "player"));
    scripts.push(says("ManWatch", "man"));
    for s in &scripts {
        src.insert(s.name(), s.build());
    }
    let log = MemoryLog::default();
    let mut rt = Runtime::new(world_of(vec![("Test.esm", file)]), src, log.clone());
    rt.start_new_game().expect("startup");
    heard(&mut rt);
    (rt, log)
}

/// What the handlers traced since the last call, the locations by name.
fn heard(rt: &mut Runtime) -> Vec<String> {
    rt.run_ops(1_000_000);
    let names = [
        (FARM_LOC, "farm"),
        (HOUSE_LOC, "house"),
        (WORLD_LOC, "world"),
    ];
    rt.take_messages()
        .into_iter()
        .filter_map(|m| match m {
            Message::Trace { mut text, .. } => {
                for (id, name) in names {
                    text = text.replace(&format!("[Location < ({:08X})>]", id), name);
                }
                Some(text)
            }
            _ => None,
        })
        .collect()
}

fn walk(rt: &mut Runtime, x: f32) {
    assert!(rt.set_reference_placement(gid(MAN), [x, 100.0, 0.0], [0.0; 3]));
}

#[test]
fn the_player_hears_of_each_change_but_not_of_where_he_was_first() {
    let (mut rt, _) = booted();
    rt.set_player_cell(Some(gid(FARM)));
    assert!(heard(&mut rt).is_empty(), "he was nowhere before");
    rt.set_player_cell(Some(gid(HOUSE)));
    assert_eq!(heard(&mut rt), ["player farm > house"]);
    rt.set_player_cell(Some(gid(HOUSE)));
    assert!(heard(&mut rt).is_empty(), "once a change");
    rt.set_player_cell(Some(gid(FIELD)));
    assert_eq!(heard(&mut rt), ["player house > world"]);
}

#[test]
fn leaving_where_a_new_game_happened_to_put_him_tells_him_nothing() {
    let (mut rt, _) = booted();
    rt.set_player_cell(Some(gid(HOUSE)));
    rt.player_not_placed_yet();
    rt.set_player_cell(Some(gid(HOUSE)));
    rt.set_player_cell(Some(gid(FARM)));
    assert!(heard(&mut rt).is_empty());
    rt.set_player_cell(Some(gid(HOUSE)));
    assert_eq!(heard(&mut rt), ["player farm > house"]);
}

#[test]
fn an_actor_the_host_walks_or_takes_away_hears_of_it() {
    let (mut rt, _) = booted();
    walk(&mut rt, 200.0);
    assert!(heard(&mut rt).is_empty(), "within the farm");
    walk(&mut rt, 4200.0);
    assert_eq!(heard(&mut rt), ["man farm > world"]);
    assert!(rt.set_reference_location(gid(MAN), [0.0; 3], [0.0; 3], gid(HOUSE)));
    assert_eq!(heard(&mut rt), ["man world > house"]);
    // Placed, not moved: nothing to tell.
    assert!(rt.place_reference(gid(MAN), [100.0, 100.0, 0.0], [0.0; 3], Some(gid(FARM))));
    assert!(heard(&mut rt).is_empty());
    // Out and back before the scripts run: nothing happened.
    walk(&mut rt, 4200.0);
    walk(&mut rt, 100.0);
    assert!(heard(&mut rt).is_empty());
}

#[test]
fn a_script_that_moves_an_actor_tells_him() {
    let (mut rt, _) = booted();
    let man = sky_papyrus::ObjRef::new(form_handle(gid(MAN)), "ObjectReference");
    let at = |x: f32| vec![Value::Float(x), Value::Float(100.0), Value::Float(0.0)];
    call(&mut rt, man, "SetPosition", at(4200.0));
    assert_eq!(heard(&mut rt), ["man farm > world"]);
}

#[test]
fn one_in_the_air_hears_of_it_when_he_is_down() {
    let (mut rt, _) = booted();
    rt.set_in_flight(gid(MAN), true);
    walk(&mut rt, 4200.0);
    assert!(rt.set_reference_location(gid(MAN), [0.0; 3], [0.0; 3], gid(HOUSE)));
    assert!(heard(&mut rt).is_empty());
    rt.set_in_flight(gid(MAN), false);
    assert_eq!(heard(&mut rt), ["man farm > house"]);
}

#[test]
fn one_killed_in_the_air_hears_of_it_and_comes_back_on_the_ground() {
    let (mut rt, _) = booted();
    rt.set_in_flight(gid(MAN), true);
    walk(&mut rt, 4200.0);
    assert!(heard(&mut rt).is_empty());
    assert!(rt.kill(gid(MAN), None));
    // The host may still have it in the air on the frame it dies.
    rt.set_in_flight(gid(MAN), true);
    assert_eq!(heard(&mut rt), ["man farm > world"]);
    // Its body is brought home, and it lives again: nothing is left of
    // the flight to tell.
    assert!(rt.place_reference(gid(MAN), [100.0, 100.0, 0.0], [0.0; 3], Some(gid(FARM))));
    let man = sky_papyrus::ObjRef::new(form_handle(gid(MAN)), "Actor");
    call(&mut rt, man, "Resurrect", vec![]);
    assert!(!rt.is_dead(gid(MAN)));
    rt.set_in_flight(gid(MAN), false);
    assert!(heard(&mut rt).is_empty());
    walk(&mut rt, 4200.0);
    assert_eq!(heard(&mut rt), ["man farm > world"]);
}

#[test]
fn a_load_tells_nobody_where_the_game_it_replaces_was() {
    let (mut rt, _) = booted();
    rt.set_player_cell(Some(gid(FARM)));
    assert!(rt.set_reference_location(gid(MAN), [0.0; 3], [0.0; 3], gid(HOUSE)));
    heard(&mut rt);
    let save = rt.snapshot();
    // The game played on, elsewhere.
    rt.set_player_cell(Some(gid(HOUSE)));
    rt.set_in_flight(gid(MAN), true);
    heard(&mut rt);
    rt.restore(&save);
    rt.set_player_cell(Some(gid(FARM)));
    assert!(rt.set_reference_location(gid(MAN), [0.0; 3], [0.0; 3], gid(HOUSE)));
    rt.set_in_flight(gid(MAN), false);
    assert!(heard(&mut rt).is_empty());
    // And it goes on from there.
    assert!(rt.set_reference_location(gid(MAN), [0.0; 3], [0.0; 3], gid(FARM)));
    assert_eq!(heard(&mut rt), ["man house > farm"]);
}

/// The autosave of a door is taken before the runtime hears of the cell
/// arrived in: loaded, it must still tell of the change (#696, entry 5).
#[test]
fn an_arrivals_autosave_still_tells_the_change_of_location() {
    let (mut rt, _) = booted();
    rt.set_player_cell(Some(gid(FARM)));
    assert!(heard(&mut rt).is_empty());
    let save = rt.snapshot();
    let (mut loaded, _) = booted();
    loaded.restore(&save);
    heard(&mut loaded);
    loaded.set_player_cell(Some(gid(HOUSE)));
    assert_eq!(heard(&mut loaded), ["player farm > house"]);
}
