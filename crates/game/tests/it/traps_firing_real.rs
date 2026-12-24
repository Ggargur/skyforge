//! Traps that fire a weapon: the dart ports of Bleak Falls Barrow's pillar
//! puzzle, which its lever sets off while the pillars are wrong.
//! `SKYRIM_DATA=... cargo test -p sky-game --test it traps_firing_real::
//! -- --ignored --nocapture`.

use glam::Vec3;
use sky_game::combat::Difficulty;
use sky_loadorder::GlobalFormId;

use crate::live_real::data_dir;
use crate::traps_real::Walker;

const LEVER: GlobalFormId = GlobalFormId(0x000a_a8c3);
/// Before the lever.
const AT: Vec3 = Vec3::new(5050.0, -900.0, -760.0);

/// The player before the lever, not healing, so that each dart shows.
fn before_the_lever(fps: u32) -> Option<Walker> {
    let data = data_dir()?;
    let adept = Difficulty::Adept;
    let mut w = Walker::cell(&data, "BleakFallsBarrow01", AT, 270.0, fps, adept);
    let rt = w.r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.set_actor_value(me, "HealRate", 0.0);
    let start = w.health();
    w.run(3.0);
    assert_eq!(w.health(), start, "a rigged trap waits to be set off");
    Some(w)
}

fn pull(w: &mut Walker) {
    let rt = w.r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.activate(LEVER, Some(me));
}

/// What the darts and their poison take in all, and that it then ends.
fn darts(fps: u32) {
    let Some(mut w) = before_the_lever(fps) else {
        return;
    };
    let start = w.health();
    pull(&mut w);
    w.run(20.0);
    let took = start - w.health();
    eprintln!("{fps} fps: {took}");
    // The ports fire at random (`DartTrap` picks one for each dart), five
    // or six of the darts reach this spot: 1 each, and their poison.
    assert!((20.0..45.0).contains(&took), "{fps}: {took}");
    w.run(5.0);
    assert_eq!(start - w.health(), took, "it ends");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn darts_hurt_and_poison_at_30_frames_a_second() {
    darts(30);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn darts_hurt_and_poison_at_60_frames_a_second() {
    darts(60);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn darts_hurt_and_poison_at_144_frames_a_second() {
    darts(144);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_load_while_the_darts_fly_leaves_nothing_firing_for_ever() {
    let Some(mut w) = before_the_lever(60) else {
        return;
    };
    pull(&mut w);
    w.run(0.8);
    w.save();
    w.run(1.0);
    w.load();
    w.run(20.0);
    let after = w.health();
    w.run(5.0);
    assert_eq!(w.health(), after);
}
