//! Traps that cast a spell: the flame statue of Dead Men's Respite, set
//! off by the pressure plate before it.
//! `SKYRIM_DATA=... cargo test -p sky-game --test it traps_casting_real::
//! -- --ignored --nocapture`.

use glam::Vec3;
use sky_game::combat::Difficulty;

use crate::live_real::data_dir;
use crate::traps_real::Walker;

/// In the way of the flames, a step short of the plate.
const AT: Vec3 = Vec3::new(-3000.0, 4746.0, -880.0);
/// Toward the plate.
const PLATE_YAW: f32 = 140.0;

/// The player short of the plate, not healing, so that each burn shows.
fn before_the_plate(fps: u32) -> Option<Walker> {
    let data = data_dir()?;
    let adept = Difficulty::Adept;
    let mut w = Walker::cell(&data, "DeadMensRespite01", AT, PLATE_YAW, fps, adept);
    let rt = w.r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.set_actor_value(me, "HealRate", 0.0);
    let start = w.health();
    w.run(2.0);
    assert_eq!(w.health(), start, "a rigged trap waits to be set off");
    Some(w)
}

/// What the flames take from who steps on the plate and back into them,
/// and that they then end.
fn burns(fps: u32) {
    let Some(mut w) = before_the_plate(fps) else {
        return;
    };
    let start = w.health();
    w.walk(0.36);
    w.walk_back(0.55);
    w.run(10.0);
    let took = start - w.health();
    eprintln!("{fps} fps: {took}");
    // Its script casts one stream of flames, 8 a second, and interrupts
    // it after 7 seconds; a little of it passes while the player walks.
    assert!((45.0..60.0).contains(&took), "{fps}: {took}");
    w.run(3.0);
    assert_eq!(start - w.health(), took, "it ends");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_flames_burn_at_30_frames_a_second() {
    burns(30);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_flames_burn_at_60_frames_a_second() {
    burns(60);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_flames_burn_at_144_frames_a_second() {
    burns(144);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn who_walks_on_past_the_plate_is_out_of_the_flames() {
    let Some(mut w) = before_the_plate(60) else {
        return;
    };
    let start = w.health();
    w.walk(0.7);
    w.run(10.0);
    assert_eq!(w.health(), start);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_load_amid_the_flames_leaves_none_behind() {
    let Some(mut w) = before_the_plate(60) else {
        return;
    };
    let start = w.health();
    w.walk(0.36);
    w.walk_back(0.55);
    w.run(2.0);
    assert!(w.health() < start, "burning");
    w.save();
    w.run(1.0);
    w.load();
    let after = w.health();
    w.run(8.0);
    assert_eq!(w.health(), after);
}
