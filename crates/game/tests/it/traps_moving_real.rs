//! The other traps with a moving part, each in its own place and walked
//! into: a bear trap, a spear wall, a battering ram, a tentacle and a
//! Dwemer thresher. Their scripts wait for events of the trap's own graph
//! (`WaitForAnimationEvent`) to know when the part strikes.
//! `SKYRIM_DATA=... cargo test -p sky-game --test it traps_moving_real::
//! -- --ignored --nocapture`.

use glam::Vec3;
use sky_game::combat::Difficulty;
use sky_loadorder::GlobalFormId;

use crate::traps_real::Walker;

/// A player of `cell` at `start` (feet), looking along `yaw` degrees.
fn at(cell: &str, start: Vec3, yaw: f32) -> Option<Walker> {
    Walker::cell(cell, start, yaw, 60, Difficulty::Adept)
}

/// A player of Mistwatch's bear traps, with [`BANDITS`] taken out.
fn among_the_traps(start: Vec3) -> Option<Walker> {
    let mut w = at("Mistwatch01", start, 270.0)?;
    let rt = w.r.session.runtime_mut().expect("scripts");
    for bandit in BANDITS {
        assert!(rt.set_disabled(bandit, true));
    }
    Some(w)
}

/// Every hit took `damage`, and there were `count` of them.
fn took(hits: &[f32], count: usize, damage: f32) {
    eprintln!("{hits:?}");
    assert_eq!(hits.len(), count, "{hits:?}");
    assert!(hits.iter().all(|h| (h - damage).abs() < 2.0), "{hits:?}");
}

/// A bear trap of Mistwatch, placed open.
const OPEN_TRAP: Vec3 = Vec3::new(452.0, -735.0, 576.0);
/// The two bandits of the room: they may see the player and come for it,
/// and their blows are not the trap's.
const BANDITS: [GlobalFormId; 2] = [GlobalFormId(0x0004_5ab9), GlobalFormId(0x0004_5b51)];
/// Another placed sprung (`StartOpen` false).
const SPRUNG_TRAP: Vec3 = Vec3::new(157.0, -383.0, 575.0);
const SPRUNG: GlobalFormId = GlobalFormId(0x0010_54a9);

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_bear_trap_snaps_on_who_steps_in_it_and_only_once() {
    let start = OPEN_TRAP + Vec3::new(0.0, 120.0, 10.0);
    let Some(mut w) = among_the_traps(start) else {
        return;
    };
    assert!(w.run(2.0).is_empty(), "loading sets nothing off");
    let mut hits = w.walk(0.8);
    hits.extend(w.run(5.0));
    // `TrapBear`'s damage at this level.
    took(&hits, 1, 20.0);
    // Sprung, it stays shut.
    let mut again = w.walk_back(0.8);
    again.extend(w.run(3.0));
    took(&again, 0, 20.0);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_sprung_bear_trap_is_harmless_until_it_is_set_again() {
    let start = SPRUNG_TRAP + Vec3::new(0.0, 120.0, 10.0);
    let Some(mut w) = among_the_traps(start) else {
        return;
    };
    w.run(2.0);
    let mut hits = w.walk(0.8);
    hits.extend(w.run(2.0));
    hits.extend(w.walk_back(0.8));
    took(&hits, 0, 20.0);
    let rt = w.r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.activate(SPRUNG, Some(me));
    took(&w.run(4.0), 0, 20.0);
    let mut hits = w.walk(0.8);
    hits.extend(w.run(5.0));
    took(&hits, 1, 20.0);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_spears_behind_a_plate_strike_once_each_and_go_back() {
    let start = Vec3::new(-1992.0, 2111.0, -590.0);
    let Some(mut w) = at("RiftenMercerFreyHouse", start, 180.0) else {
        return;
    };
    assert!(w.run(2.0).is_empty());
    let mut hits = w.walk(0.5);
    hits.extend(w.run(8.0));
    // Two of the four spears reach where the player stopped.
    took(&hits, 2, 10.0);
    // Back in their holes: nothing more strikes who stays.
    took(&w.run(5.0), 0, 10.0);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_battering_ram_swings_into_who_stands_on_its_plate() {
    let start = Vec3::new(1347.0, -6475.0, 20.0);
    let Some(mut w) = at("RiftenRatway01", start, 90.0) else {
        return;
    };
    assert!(w.run(2.0).is_empty());
    let mut hits = w.walk(0.57);
    hits.extend(w.run(8.0));
    took(&hits, 1, 50.0);
    took(&w.run(4.0), 0, 50.0);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_apocrypha_tentacle_lashes_who_comes_near_once() {
    let start = Vec3::new(-6983.0, 2182.0, -1050.0);
    let Some(mut w) = at("DLC2Book01Dungeon", start, 0.0) else {
        return;
    };
    // Its own trigger reaches as far as this: it winds up as the game
    // starts, and lashes at who has walked in by then.
    w.run(1.0);
    let mut hits = w.walk(1.0);
    hits.extend(w.run(8.0));
    took(&hits, 1, 100.0);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_dwemer_thresher_cuts_who_walks_into_it() {
    let start = Vec3::new(7936.0, 1483.0, 12900.0);
    let Some(mut w) = at("Irkngthand02", start, 180.0) else {
        return;
    };
    assert!(w.run(2.0).is_empty(), "outside its trigger box");
    let mut hits = w.walk(0.83);
    hits.extend(w.run(1.0));
    // It goes on turning, and whoever it has pushed aside may meet it
    // again.
    assert!((1..=3).contains(&hits.len()), "{hits:?}");
    took(&hits, hits.len(), 100.0);
}
