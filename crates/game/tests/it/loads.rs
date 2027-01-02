//! What a load must not lose, or mix with the game left behind, driven as
//! the viewer drives a session ([`crate::common`]).

use std::time::{Duration, Instant};

use sky_game::audio::fake::FakeAudio;
use sky_game::keys::KeyAction;
use sky_game::saves::Flow;
use sky_game::session::{Input, Session};
use sky_game::sink::NoRender;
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
    let mut r = saved_in_the_inn();
    let was = flying(&r);
    r.step(&Input::press(KeyCode::F1));
    let me = r.session.runtime().expect("runtime").player();
    r.session
        .runtime_mut()
        .expect("runtime")
        .set_actor_value(me, "Health", 7.0);
    r.step(&Input::press(KeyCode::F9));
    r.until("the save to load", 60, |s, _| health(s) == Some(321.0));
    std::fs::remove_file(r.save_path()).expect("remove");
    r.step(&Input::press(KeyCode::F5));
    let path = r.save_path();
    r.until("the save to be written", 30, |_, _| path.exists());
    assert_eq!(flying(&r), was);
}

/// Auto-move and the first Escape are of the game being played: the loaded
/// one does not walk on, and its first Escape asks before it quits.
#[test]
fn nothing_asked_of_the_old_game_reaches_the_loaded_one() {
    let mut r = saved_in_the_inn();
    let me = r.session.runtime().expect("runtime").player();
    r.session
        .runtime_mut()
        .expect("runtime")
        .set_actor_value(me, "Health", 7.0);
    // The animation clock stands still, so the second Escape stays in time.
    r.session.pause_world(true);
    let was = r.session.camera().position;
    r.step(&Input::action(KeyAction::AutoMove));
    r.step(&Input::press(KeyCode::Escape));
    r.step(&Input::release(KeyCode::Escape));
    r.step(&Input::press(KeyCode::F9));
    // Steps of no time: a loading screen would end the auto-move itself.
    let end = Instant::now() + Duration::from_secs(60);
    while health(&r.session) != Some(321.0) {
        assert!(Instant::now() < end, "timed out waiting for the load");
        r.session
            .step(0.0, &Input::default(), &mut r.scene, &mut NoRender);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(!r.session.loading_screen_up(), "it would prove nothing");
    r.session.pause_world(false);
    assert!(
        !r.step(&Input::press(KeyCode::Escape)).quit,
        "it asks again"
    );
    r.step(&Input::release(KeyCode::Escape));
    r.let_the_player_go();
    r.wait(30);
    let now = r.session.camera().position;
    assert_eq!(now.truncate(), was.truncate(), "the player walks on");
}

#[test]
fn a_load_brings_the_saves_weapons_and_view() {
    let keys = |r: &mut common::Headless| {
        r.step(&Input::action(KeyAction::Ready));
        r.step(&Input::action(KeyAction::TogglePov));
        r.step(&Input::default());
    };
    let shown = |r: &common::Headless| {
        let bytes = std::fs::read(r.save_path()).expect("save");
        let world = fx::doors_world().expect("world");
        let (s, _) = sky_save::read(&bytes, world.load_order()).expect("reads");
        let p = s.player.expect("player");
        (p.drawn, p.third_person)
    };
    // Saved with the weapons out, from behind; then both are undone.
    let mut r = saved(|r| {
        let me = r.session.runtime().expect("runtime").player();
        let rt = r.session.runtime_mut().expect("runtime");
        rt.set_actor_value(me, "Health", 321.0);
        keys(r);
    });
    assert_eq!(shown(&r), (true, true));
    let me = r.session.runtime().expect("runtime").player();
    let rt = r.session.runtime_mut().expect("runtime");
    rt.set_actor_value(me, "Health", 7.0);
    keys(&mut r);
    r.step(&Input::press(KeyCode::F9));
    r.until("the save to load", 60, |s, _| health(s) == Some(321.0));
    std::fs::remove_file(r.save_path()).expect("remove");
    r.step(&Input::press(KeyCode::F5));
    let path = r.save_path();
    r.until("the save to be written", 30, |_, _| path.exists());
    assert_eq!(shown(&r), (true, true));
}

/// One fled through a door: the arrival's autosave does not have the
/// enemy left behind still fighting the player (#696, entry 4).
#[test]
#[ignore = "needs the game (SKYRIM_DATA)"]
fn an_arrivals_autosave_leaves_the_fight_behind() {
    use crate::common::real::{Place, start};
    const HULDA: sky_loadorder::GlobalFormId = sky_loadorder::GlobalFormId(0x0001_A66E);
    let Some(mut r) = start(Place::Cell("WhiterunBanneredMare"), |c| {
        c.saves.autosave = true;
    }) else {
        return;
    };
    r.wait(120);
    let rt = r.session.runtime_mut().expect("runtime");
    let me = rt.player();
    assert!(rt.set_combat_target(HULDA, Some(me)));
    r.wait(5);
    let rt = r.session.runtime_mut().expect("runtime");
    assert_eq!(rt.attackers_of(me), [HULDA], "she fights him");
    let inn = r.session.space();
    r.session.use_nearest_door();
    r.until("outside", 120, |s, _| s.space() != inn && s.stands());
    let path = r.dir.path().join("autosave.skysave");
    r.until("the autosave", 60, |_, _| path.exists());
    let bytes = std::fs::read(&path).expect("save");
    let order = r.session.world().load_order().clone();
    let (save, _) = sky_save::read(&bytes, &order).expect("decodes");
    let left: Vec<_> = (save.runtime.combat_targets.iter())
        .filter(|&&(_, t)| t == me)
        .collect();
    assert!(left.is_empty(), "{left:?}");
}
