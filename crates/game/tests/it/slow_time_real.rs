//! Slow Time over the game's data; never run in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it slow_time_real:: -- --ignored --nocapture`

use glam::Vec2;
use sky_game::session::Input;
use sky_loadorder::GlobalFormId;
use sky_runtime::magic::Cast;
use winit::keyboard::KeyCode;

use super::common::Headless;
use super::common::real::{Place, start};

/// `VoiceSlowTime1`: 0.3 for 8 seconds.
const SLOW_TIME: u32 = 0x0004_8AD0;
const GAME_DAYS_PASSED: u32 = 0x39;

/// The game hours and the units walked in `frames` with W held.
fn walk(r: &mut Headless, frames: usize) -> (f32, f32) {
    let days = |r: &Headless| {
        let rt = r.session.runtime().expect("a runtime");
        rt.global(GlobalFormId::new(0, GAME_DAYS_PASSED))
            .expect("GameDaysPassed")
    };
    let (from, since) = (r.feet(), days(r));
    r.step(&Input::press(KeyCode::KeyW));
    r.wait(frames - 2);
    r.step(&Input::release(KeyCode::KeyW));
    let went = Vec2::distance(from.truncate(), r.feet().truncate());
    ((days(r) - since) * 24.0, went)
}

/// The world runs at 0.3 and the player at 0.72 of it, for 8 seconds by
/// the clock, across a quicksave.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn slow_time_slows_the_world_more_than_the_player_and_ends() {
    let Some(mut r) = start(Place::Cell("QASmoke"), |c| c.fly = false) else {
        return;
    };
    r.wait(60);
    r.quicksave();
    let (hours, went) = walk(&mut r, 60);
    // The same ground again.
    r.quickload();
    r.wait(60);
    let rt = r.session.runtime_mut().expect("a runtime");
    let me = rt.player();
    let item = rt
        .magic_item(GlobalFormId::new(0, SLOW_TIME))
        .expect("Slow Time");
    rt.apply_magic(Cast {
        item: &item,
        target: me,
        caster: Some(me),
        seconds: None,
        splash: false,
    });
    assert_eq!(rt.time_rate(), 0.3);
    r.wait(2);
    let (slow_hours, slow_went) = walk(&mut r, 60);
    eprintln!("game hours {hours} -> {slow_hours}, walked {went} -> {slow_went}");
    assert!((slow_hours / hours - 0.3).abs() < 0.05);
    assert!((slow_went / went - 0.72).abs() < 0.1);
    r.quicksave();
    r.quickload();
    assert_eq!(r.session.runtime().expect("a runtime").time_rate(), 0.3);
    let rate = |r: &Headless| r.session.runtime().expect("a runtime").time_rate();
    r.wait(300);
    assert_eq!(rate(&r), 0.3, "not over before its time");
    r.wait(150);
    assert_eq!(rate(&r), 1.0, "over after 8 seconds");
}
