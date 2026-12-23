//! What a load must not lose, or mix with the game left behind, driven as
//! the viewer drives a session ([`crate::common`]).

use std::time::{Duration, Instant};

use sky_game::audio::fake::FakeAudio;
use sky_game::saves::Flow;
use sky_game::session::{Input, Session};
use sky_world::testutil as fx;
use winit::keyboard::KeyCode;

use crate::common::{self, boot, boot_from, boot_in};

fn health(s: &Session<FakeAudio>) -> Option<f32> {
    let rt = s.runtime()?;
    rt.actor_value(rt.player(), "Health")
}

/// Waits for the scripts, then quicksaves `edit`ed.
fn saved(edit: impl FnOnce(&mut common::Headless)) -> common::Headless {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    edit(&mut r);
    r.step(&Input::press(KeyCode::F5));
    let path = r.save_path();
    r.until("the save to be written", 30, |_, _| path.exists());
    r
}

fn saved_in_the_inn() -> common::Headless {
    saved(|r| {
        let me = r.session.runtime().expect("runtime").player();
        r.session
            .runtime_mut()
            .expect("runtime")
            .set_actor_value(me, "Health", 321.0);
    })
}

#[test]
fn a_load_before_the_scripts_start_stays() {
    let first = saved_in_the_inn();
    sky_game::boot::TEST_DELAY_MS.with(|d| d.set(3000));
    let dir = first.dir.path().to_path_buf();
    let mut r = boot_from(0, |c| c.saves.dir = dir);
    assert!(r.session.runtime().is_none(), "still starting");
    r.step(&Input::press(KeyCode::F9));
    r.until("the save to load", 60, |s, _| s.runtime().is_some());
    assert_eq!(health(&r.session), Some(321.0));
    let end = Instant::now() + Duration::from_secs(4);
    while Instant::now() < end {
        r.step(&Input::default());
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(health(&r.session), Some(321.0));
}

#[test]
fn a_save_during_a_loads_trip_keeps_the_place() {
    let first = saved_in_the_inn();
    let dir = first.dir.path().to_path_buf();
    let world = fx::doors_world().expect("world");
    let mut r = boot_in(world.clone(), fx::gid(fx::CELLAR), 0, |c| c.saves.dir = dir);
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    r.step(&Input::press(KeyCode::F9));
    r.until("the save to load", 60, |s, _| health(s) == Some(321.0));
    r.step(&Input::press(KeyCode::F5));
    // Refused or not, give a write the time to land.
    for _ in 0..200 {
        r.step(&Input::default());
        std::thread::sleep(Duration::from_millis(2));
    }
    let bytes = std::fs::read(first.save_path()).expect("save");
    let (s, _) = sky_save::read(&bytes, world.load_order()).expect("reads");
    assert_eq!(
        s.player.map(|p| p.space),
        Some(sky_save::Space::Interior(fx::gid(fx::INN)))
    );
}

/// A load's trip given up leaves the next door's arrival to autosave.
#[test]
fn a_load_trip_given_up_is_forgotten() {
    let mut flow = Flow::<(), ()>::default();
    flow.load_trip_started();
    flow.load_trip_over();
    assert!(flow.arrived());
}

#[test]
fn a_load_puts_the_player_back_to_flying_or_walking() {
    let flying = |r: &common::Headless| {
        let bytes = std::fs::read(r.save_path()).expect("save");
        let world = fx::doors_world().expect("world");
        let (s, _) = sky_save::read(&bytes, world.load_order()).expect("reads");
        s.player.expect("player").flying
    };
    let mut r = saved(|_| {});
    let was = flying(&r);
    r.step(&Input::press(KeyCode::F1));
    r.step(&Input::press(KeyCode::F9));
    // The load clears the runtime's mark below.
    let me = r.session.runtime().expect("runtime").player();
    r.session
        .runtime_mut()
        .expect("runtime")
        .set_actor_value(me, "Health", 7.0);
    r.until("the save to load", 60, |s, _| health(s) != Some(7.0));
    std::fs::remove_file(r.save_path()).expect("remove");
    r.step(&Input::press(KeyCode::F5));
    let path = r.save_path();
    r.until("the save to be written", 30, |_, _| path.exists());
    assert_eq!(flying(&r), was);
}
