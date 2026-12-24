//! An ambush of Bleak Falls Barrow woken by its activate parent, the
//! trigger `000383F9`. Run with
//! `SKYRIM_DATA=... cargo test -p sky-game --test it ambush_real:: -- --ignored --nocapture`.
use glam::Vec3;
use sky_game::combat::Difficulty;
use sky_game::player::Act;
use sky_game::session::Input;
use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

use crate::live_real::data_dir;
use crate::traps_real::Walker;

/// Two of the draugr in the alcoves, woken 2 and 4 seconds after the trigger.
const DRAUGR: [GlobalFormId; 2] = [GlobalFormId(0x0003_83EC), GlobalFormId(0x0003_83F7)];

/// Stands the player in the trigger's box, before the alcoves.
fn walker(yaw: f32) -> Option<Walker> {
    let data = data_dir()?;
    let start = Vec3::new(6650.0, -8620.0, -2560.0);
    let cell = "BleakFallsBarrow01";
    Some(Walker::cell(
        &data,
        cell,
        start,
        yaw,
        30,
        Difficulty::Adept,
    ))
}

/// Whether `id` is aggressive, whether its ambush is over, and whether it
/// fights the player.
fn state(b: &Walker, id: GlobalFormId) -> (bool, bool, bool) {
    let rt = b.r.session.runtime().expect("scripts");
    (
        rt.actor_value(id, "Aggression") == Some(2.0),
        rt.actor_value(id, "Variable01") == Some(1.0),
        rt.combat_target(id) == Some(rt.player()),
    )
}

#[test]
#[ignore]
fn the_draugr_wake_leave_their_alcoves_and_attack_also_after_a_load() {
    let Some(mut b) = walker(90.0) else { return };
    // The trigger woke the first and its delay of the second is running.
    b.run(3.0);
    assert!(state(&b, DRAUGR[0]).0);
    assert!(!state(&b, DRAUGR[1]).0);
    b.save();
    // Not `Walker::load`: that expects no hit after it.
    let rt = b.r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.set_actor_value(me, "Health", 5000.0);
    b.r.step(&Input::press(KeyCode::F9));
    b.r.until("the load", 60, |s, _| {
        let rt = s.runtime().expect("scripts");
        rt.actor_value(me, "Health").is_some_and(|h| h <= 1000.0)
    });
    b.r.step(&Input::release(KeyCode::F9));
    b.run(12.0);
    for id in DRAUGR {
        assert_eq!(state(&b, id), (true, true, true), "{:X}", id.0);
    }
    assert!(b.health() < 1000.0, "nobody struck");
}

#[test]
#[ignore]
fn a_sneaking_player_is_not_found_by_all_of_them() {
    let Some(mut b) = walker(90.0) else { return };
    b.r.step(&Input::press(KeyCode::ControlLeft));
    b.r.step(&Input::release(KeyCode::ControlLeft));
    b.run(10.0);
    // Both are aggressive; the one the player crouches behind the back of
    // has not found it and keeps its alcove.
    assert_eq!(state(&b, DRAUGR[0]), (true, false, false));
    assert!(state(&b, DRAUGR[1]).0);
}

#[test]
#[ignore]
fn one_struck_before_its_delay_is_over_wakes_at_once() {
    // Facing the second, whose activation comes 4 seconds in.
    let Some(mut b) = walker(66.0) else { return };
    // The first click raises the fists.
    for _ in 0..3 {
        b.r.step(&Input::act(Act::Attack));
        b.run(1.0);
    }
    let health = b.r.session.runtime().expect("scripts").actor_value(DRAUGR[1], "Health");
    eprintln!("draugr health {health:?}");
    let (_, over, fights) = state(&b, DRAUGR[1]);
    assert!(over && fights, "{over} {fights}");
    // The activation that follows changes nothing.
    b.run(8.0);
    assert_eq!(state(&b, DRAUGR[1]), (true, true, true));
}
