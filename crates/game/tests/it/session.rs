//! The running game ([`sky_game::session::Session`]) driven the way the
//! viewer drives it, without a window: a synthetic cell
//! ([`sky_world::testutil::doors_world`]), a [`RecordingScene`], no
//! renderer and the audio fake. No game data, no GPU, but for the one
//! ignored test of the harness's quickload.

use crate::common;

use std::time::{Duration, Instant};

use common::{DT, boot, boot_from, boot_in};
use std::sync::Arc;

use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::controls::ControlSettings;
use sky_game::player::Act;
use sky_game::session::{Input, Pointer, Session, SessionConfig};
use sky_game::setup::{CellSetup, assemble_interior};
use sky_game::travel::SpaceKey;
use sky_game::water::WaterOptions;
use sky_loadorder::GlobalFormId;
use sky_runtime::SaveRequest;
use sky_runtime::magic::Cast;
use sky_runtime::player_controls::{JOURNAL_TABS, MOVEMENT, NO_SAVING, PlayerControls};
use sky_world::magic_fixture as mx;
use sky_world::testutil::{self as fx, doors_plugin, world_of};
use winit::keyboard::KeyCode;

fn key(code: KeyCode) -> Input {
    Input::press(code)
}

/// Steps until the walking player falls. It is held in place until the
/// collision around it is there, which workers build; the inn of the
/// fixture has no floor. One lower frame is not a fall: the camera
/// settles at the player's eye first.
fn let_the_player_go(r: &mut common::Headless) {
    let end = Instant::now() + Duration::from_secs(60);
    let mut last = r.step(&Input::default()).camera.position.z;
    let mut lower = 0;
    while lower < 3 {
        assert!(Instant::now() < end, "the player is held in place");
        let z = r.step(&Input::default()).camera.position.z;
        lower = if z < last { lower + 1 } else { 0 };
        last = z;
        if lower == 0 {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

#[test]
fn a_session_boots_over_a_synthetic_cell_and_steps_without_a_window() {
    let mut r = boot();
    let first = r.step(&Input::default());
    assert_eq!(first.fade, 0.0, "no trip under way");
    assert!(!first.quit);
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    // The host shows the cell's references in the scene it was lent.
    r.until("the cell's references", 30, |_, scene| {
        !scene.instances.is_empty()
    });
    assert!(r.session.frame() > 2, "presented frames are counted");
    assert!(r.session.audio().is_some(), "the fake audio is open");
}

/// A script's and a condition's idea of where the player is: his feet, as
/// an actor's position is its feet, not the camera at his eye.
#[test]
fn scripts_see_the_player_at_his_feet_not_at_the_camera() {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    let camera = r.step(&Input::default()).camera.position;
    let rt = r.session.runtime().expect("scripts run");
    let at = rt.position(rt.player()).expect("the player is a reference");
    assert_eq!(
        at,
        (camera - glam::Vec3::Z * sky_game::adapt::EYE_HEIGHT).to_array()
    );
}

#[test]
fn keys_in_the_input_toggle_the_torch_light() {
    let mut r = boot();
    let before = r.step(&Input::default());
    assert!(before.lighting.points.is_empty());
    let on = r.step(&key(KeyCode::F2));
    assert_eq!(on.lighting.points.len(), 1, "the torch lights the player");
    let eye = on.camera.position;
    assert_eq!(on.lighting.points[0].position, eye);
    let off = r.step(&key(KeyCode::F2));
    assert!(off.lighting.points.is_empty());
}

#[test]
fn the_movement_keys_fly_the_camera() {
    let mut r = boot();
    let at = r.step(&key(KeyCode::F1)).camera;
    let mut held = key(KeyCode::KeyW);
    let mut last = at;
    for _ in 0..10 {
        last = r.step(&held).camera;
        held = Input::default();
    }
    let moved = last.position - at.position;
    assert!(
        moved.dot(at.forward()) > 1.0,
        "flying forward moves along the view: {moved:?}"
    );
}

#[test]
fn a_quicksave_and_a_quickload_put_the_game_back() {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    let me = r.session.runtime().expect("runtime").player();
    r.session
        .runtime_mut()
        .expect("runtime")
        .set_actor_value(me, "Health", 321.0);
    r.step(&key(KeyCode::F5));
    let path = r.save_path();
    r.until("the save to be written", 30, |_, _| path.exists());
    r.session
        .runtime_mut()
        .expect("runtime")
        .set_actor_value(me, "Health", 55.0);
    r.step(&key(KeyCode::F9));
    r.until("the save to load", 60, |s, _| {
        s.runtime()
            .and_then(|rt| rt.actor_value(me, "Health"))
            .is_some_and(|h| (h - 321.0).abs() < 1e-3)
    });
}

/// The header of the save at `path`, once it is written.
fn saved_info(r: &mut common::Headless, path: &std::path::Path) -> sky_save::SaveInfo {
    r.until("the save to be written", 30, |_, _| path.exists());
    sky_save::read_info(&std::fs::read(path).expect("read")).expect("info")
}

/// The window takes a save's picture from the frame it is handed with, and
/// the save waits for it.
#[test]
fn a_save_holds_the_picture_taken_and_the_time_played() {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    // Four seconds of play and more.
    for _ in 0..(4.0 / DT) as u32 {
        r.step(&Input::default());
    }
    let shutters = r.step(&key(KeyCode::F5)).shutters;
    r.step(&Input::release(KeyCode::F5));
    let [shutter] = shutters.as_slice() else {
        panic!("one save waits for a picture: {shutters:?}");
    };
    let path = r.save_path();
    assert!(!path.exists(), "written without waiting for its picture");
    let (w, h) = sky_game::saves::PICTURE_SIZE;
    let rgb = vec![7; (w * h * 3) as usize];
    shutter.take(rgb.clone());
    let info = saved_info(&mut r, &path);
    assert_eq!(info.screenshot.expect("a picture").rgb, rgb);
    let played = info.play_seconds;
    assert!(played >= 3, "{played}");

    // Play on, load: the time is the save's, and goes on from it.
    for _ in 0..200 {
        r.step(&Input::default());
    }
    r.step(&key(KeyCode::F9));
    r.until("the load", 60, |s, _| s.runtime().is_some());
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(5));
        r.step(&Input::default());
    }
    std::fs::remove_file(&path).expect("remove");
    drop(r.step(&key(KeyCode::F5)));
    let again = saved_info(&mut r, &path);
    assert!(
        (played..played + 3).contains(&again.play_seconds),
        "{played} then {}",
        again.play_seconds
    );
    // A shutter dropped leaves the save without a picture.
    assert_eq!(again.screenshot, None);
}

/// Right after a load the scene has not been seen whole: a save made then
/// waits for its picture, and a load asked for takes it as it is.
#[test]
fn a_save_still_waiting_for_its_picture_is_written_when_a_load_is_asked() {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    let path = r.save_path();
    drop(r.step(&key(KeyCode::F5)));
    r.until("the save to be written", 30, |_, _| path.exists());
    r.step(&key(KeyCode::F9));
    let other = r.dir.path().join("save-1.skysave");
    std::fs::rename(&path, &other).expect("rename");
    let end = Instant::now() + Duration::from_secs(60);
    r.session.load_when_ready(other);
    while r.session.menu_load_pending() {
        assert!(Instant::now() < end, "the load never comes");
        std::thread::sleep(Duration::from_millis(2));
        r.step(&Input::default());
    }
    r.step(&Input::release(KeyCode::F5));
    let asked = Instant::now();
    assert!(r.step(&key(KeyCode::F5)).shutters.is_empty(), "too soon");
    assert!(!path.exists());
    r.step(&Input::release(KeyCode::F9));
    r.step(&key(KeyCode::F9));
    assert_eq!(saved_info(&mut r, &path).screenshot, None);
    assert!(asked.elapsed() < Duration::from_secs(8), "it waited out");
}

/// A quickload takes the quicksave asked for before it, also one still
/// waiting for its picture, over an older file or none.
#[test]
fn a_quickload_takes_the_quicksave_still_waiting_for_its_picture() {
    // A frame with something still loading: no picture is taken.
    let frame = |r: &mut common::Headless, input: &Input| {
        let mut render = sky_game::sink::NoRender;
        r.session.step(DT, input, &mut r.scene, &mut render);
        r.session.presented(sky_game::sink::LoadStats {
            drawn_pending: 1,
            ..Default::default()
        });
        std::thread::sleep(Duration::from_millis(2));
    };
    for older in [true, false] {
        let mut r = boot();
        r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
        let me = r.session.runtime().expect("runtime").player();
        if older {
            r.quicksave();
        }
        frame(&mut r, &Input::default());
        for (health, code) in [(222.0, KeyCode::F5), (55.0, KeyCode::F9)] {
            let rt = r.session.runtime_mut().expect("runtime");
            rt.set_actor_value(me, "Health", health);
            frame(&mut r, &key(code));
        }
        let asked = Instant::now();
        let health = loop {
            // Under the time a save waits for its picture.
            assert!(asked.elapsed() < Duration::from_secs(8), "no load");
            frame(&mut r, &Input::default());
            let rt = r.session.runtime().expect("runtime");
            match rt.actor_value(me, "Health") {
                Some(55.0) => {}
                h => break h,
            }
        };
        assert_eq!(health, Some(222.0), "older file: {older}");
    }
}

/// The harness's acts over the mouse and the movement keys. The player
/// flies, the fixture's inn having no floor.
#[test]
fn the_player_faces_a_point_and_walks_to_it() {
    let mut r = boot_from(0, |c| c.fly = true);
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    let way = r.session.camera().forward();
    let aside = way.cross(glam::Vec3::Z).normalize();
    for off in [
        way * 200.0,
        aside * 200.0,
        way * 200.0 + glam::Vec3::Z * 150.0,
    ] {
        let eye = r.session.camera().position;
        r.face(eye + off);
        let cos = r.session.camera().forward().dot(off.normalize());
        assert!(cos > 0.9999, "{cos} facing {off}");
    }
    let to = r.session.camera().position + glam::Vec3::new(300.0, -200.0, 0.0);
    let left = |r: &common::Headless| {
        let at = r.session.camera().position;
        at.truncate().distance(to.truncate())
    };
    r.walk_to(to, 40.0);
    let near = left(&r);
    assert!(near < 40.0, "{near} short");
    r.wait(10);
    assert_eq!(left(&r), near, "W is let go");
    r.hold(KeyCode::KeyS, 30);
    let back = left(&r);
    assert!(back > near + 40.0, "{near} then {back}");
    r.wait(10);
    assert_eq!(left(&r), back, "S is let go");
}

/// A quicksave over an older one returns once the new one is written.
#[test]
fn a_second_quicksave_is_the_one_waited_for() {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    let me = r.session.runtime().expect("runtime").player();
    let health = |r: &mut common::Headless, value: f32| {
        let rt = r.session.runtime_mut().expect("runtime");
        rt.set_actor_value(me, "Health", value);
    };
    health(&mut r, 321.0);
    r.quicksave();
    let first = std::fs::read(r.save_path()).expect("the first save");
    health(&mut r, 222.0);
    r.quicksave();
    let second = std::fs::read(r.save_path()).expect("the second save");
    assert_ne!(first, second, "the older save was waited for");
    health(&mut r, 55.0);
    r.tap(KeyCode::F9);
    r.until("the second save back", 60, |s, _| {
        s.runtime()
            .and_then(|rt| rt.actor_value(me, "Health"))
            .is_some_and(|h| (h - 222.0).abs() < 1e-3)
    });
}

/// Saved in the Bannered Mare and loaded from another place: the runtime
/// is in while the way back is still a fade, and `quickload` outlasts it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_quickload_from_another_place_returns_there() {
    let inn = common::real::Place::Cell("WhiterunBanneredMare");
    let Some(mut r) = common::real::start(inn, |_| {}) else {
        return;
    };
    let (inn, at) = (r.session.space(), r.feet());
    r.quicksave();
    // Beside Adrianne, who is elsewhere, as a script's `MoveTo`.
    let rt = r.session.runtime_mut().expect("runtime");
    let object = |id| sky_papyrus::ObjRef::new(sky_runtime::form_handle(id), "ObjectReference");
    let mut args = vec![sky_papyrus::Value::Object(object(GlobalFormId(0x1A67C)))];
    args.extend([60.0, 0.0, 0.0].map(sky_papyrus::Value::Float));
    args.push(sky_papyrus::Value::Bool(true));
    let me = object(rt.player());
    rt.vm_mut().call_method(me, "MoveTo", args);
    r.until("away", 120, |s, _| s.space() != inn && s.stands());
    r.quickload();
    assert_eq!(r.session.space(), inn);
    assert!(r.feet().distance(at) < 16.0, "{} for {at}", r.feet());
}

/// Before character creation the character is the `Player` record, and a
/// save names it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_save_over_the_game_names_the_player_and_the_race() {
    use common::real::{Place, start};
    let Some(mut r) = start(Place::Cell("RiverwoodSleepingGiantInn"), |_| {}) else {
        return;
    };
    let path = r.save_path();
    drop(r.step(&key(KeyCode::F5)));
    let info = saved_info(&mut r, &path);
    assert_eq!(
        (info.name.as_str(), info.race.as_str()),
        ("Prisoner", "Nord")
    );
}

/// Asks for a save beside the quicksave and keeps it waiting for its
/// picture: the shutter, which holds it until dropped.
fn a_save_held_for_its_picture(r: &mut common::Headless) -> sky_game::saves::Shutter {
    let rt = r.session.runtime_mut().expect("runtime");
    rt.request_save(SaveRequest::Save);
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        assert!(Instant::now() < end, "no picture is asked for");
        if let Some(shutter) = r.step(&Input::default()).shutters.pop() {
            return shutter;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn f9_with_no_quicksave_says_so_while_another_save_is_written() {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    let _held = a_save_held_for_its_picture(&mut r);
    r.step(&key(KeyCode::F9));
    assert_eq!(
        r.session.last_notice(),
        Some("The game could not be loaded: there is no quicksave")
    );
}

#[test]
fn death_waits_for_the_save_still_being_written() {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    let me = r.session.runtime().expect("runtime").player();
    let rt = r.session.runtime_mut().expect("runtime");
    rt.set_actor_value(me, "Health", 321.0);
    let _held = a_save_held_for_its_picture(&mut r);
    r.session.runtime_mut().expect("runtime").kill(me, None);
    r.until("the held save to load", 120, |s, _| {
        s.runtime().is_some_and(|rt| {
            !rt.is_dead(me)
                && rt
                    .actor_value(me, "Health")
                    .is_some_and(|h| (h - 321.0).abs() < 1e-3)
        })
    });
}

#[test]
fn a_save_made_while_the_window_is_hidden_does_not_wait_for_a_picture() {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    drop(r.step(&key(KeyCode::F5)));
    let asked = Instant::now();
    let mut render = sky_game::sink::NoRender;
    let path = r.save_path();
    while !path.exists() {
        assert!(asked.elapsed() < Duration::from_secs(8), "it waited");
        r.session
            .step_hidden(DT, &Input::default(), &mut r.scene, &mut render);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(saved_info(&mut r, &path).screenshot, None);
}

/// The window's loop makes a hidden frame after any slow one, such as those
/// on arriving through a door.
#[test]
fn a_hidden_frame_between_two_seen_ones_keeps_a_saves_picture() {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    let mut render = sky_game::sink::NoRender;
    let f5 = key(KeyCode::F5);
    r.session.step_hidden(DT, &f5, &mut r.scene, &mut render);
    let asked = Instant::now();
    while r.step(&Input::default()).shutters.is_empty() {
        assert!(asked.elapsed() < Duration::from_secs(8), "no picture");
        r.session
            .step_hidden(DT, &Input::default(), &mut r.scene, &mut render);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// A script sends the player off and asks for a save in one go.
#[test]
fn a_save_asked_for_on_the_way_holds_the_place_arrived_at() {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    // The door is known once it is shown.
    r.step(&Input::default());
    let rt = r.session.runtime_mut().expect("runtime");
    rt.request_save(SaveRequest::Save);
    r.session.use_nearest_door();
    let path = r.dir.path().join("save-1.skysave");
    // Its picture is asked for only where it was made, once that is seen.
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        assert!(Instant::now() < end, "no picture is asked for");
        let view = r.step(&Input::default());
        if !view.shutters.is_empty() {
            assert_eq!(view.fade, 0.0);
            assert!(matches!(r.session.space(), SpaceKey::Exterior(_)));
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    r.until("the save", 60, |_, _| path.exists());
    let bytes = std::fs::read(&path).expect("save");
    let order = r.session.world().load_order().clone();
    let (save, _) = sky_save::read(&bytes, &order).expect("decodes");
    let space = save.player.expect("a player").space;
    // The nearest door leads outdoors.
    let SpaceKey::Exterior(outdoors) = r.session.space() else {
        panic!("still in {:?}", r.session.space());
    };
    assert_eq!(space, sky_save::Space::Exterior(outdoors));
}

#[test]
fn a_load_from_the_main_menu_of_another_cell_stays_black_until_the_arrival() {
    let world = fx::doors_world().expect("door fixture");
    let mut cellar = boot_in(world, fx::gid(fx::CELLAR), 0, |_| {});
    cellar.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    cellar.step(&key(KeyCode::F5));
    let path = cellar.save_path();
    cellar.until("the save to be written", 30, |_, _| path.exists());

    let mut r = boot();
    r.session.load_when_ready(path);
    let end = Instant::now() + Duration::from_secs(60);
    while r.session.menu_load_pending() {
        assert!(Instant::now() < end, "the save never loaded");
        let fade = r.step(&Input::default()).fade;
        assert!(fade >= 1.0, "the inn shows before the cellar: {fade}");
        std::thread::sleep(Duration::from_millis(2));
    }
    while r.step(&Input::default()).fade > 0.0 {
        assert!(Instant::now() < end, "the cellar never shows");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// F9 before the main menu's load is in, on a quicksave that cannot be
/// read: the menu's choice still loads.
#[test]
fn a_failed_quickload_leaves_the_main_menus_load_to_come() {
    let world = fx::doors_world().expect("door fixture");
    let mut cellar = boot_in(world, fx::gid(fx::CELLAR), 0, |_| {});
    cellar.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    cellar.step(&key(KeyCode::F5));
    let path = cellar.save_path();
    cellar.until("the save to be written", 30, |_, _| path.exists());

    let mut r = boot();
    std::fs::write(r.save_path(), b"broken").expect("write");
    r.session.load_when_ready(path);
    r.step(&key(KeyCode::F9));
    let cellar = SpaceKey::Interior(fx::gid(fx::CELLAR));
    r.until("the menu's save to load", 60, |s, _| s.space() == cellar);
}

/// What the opening takes stays in the game it was taken in: the main menu
/// is reached without waiting for a save that is refused, and the next
/// game's load has none of it.
#[test]
fn the_main_menu_in_the_middle_of_the_opening_leaves_none_of_it_to_the_next_game() {
    let mut opening = boot();
    opening.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    opening.step(&key(KeyCode::F5));
    let path = opening.save_path();
    opening.until("the save to be written", 30, |_, _| path.exists());
    let rt = opening.session.runtime_mut().expect("scripts");
    rt.edit_controls(|c| {
        c.disabled = MOVEMENT | JOURNAL_TABS;
        c.chargen = NO_SAVING;
    });
    rt.hold_black();
    assert_eq!(opening.step(&key(KeyCode::F5)).fade, 1.0);
    assert_eq!(
        opening.session.last_notice(),
        Some("The game could not be saved: saving is turned off for now")
    );
    opening.session.ask_main_menu();
    assert!(opening.step(&Input::default()).main_menu);

    let mut next = boot();
    next.session.load_when_ready(path.clone());
    next.until("the save to load", 60, |s, _| !s.menu_load_pending());
    next.until("the picture", 30, |s, _| {
        s.runtime().is_some_and(|rt| rt.fade_level() == 0.0)
    });
    assert_eq!(next.session.player_controls(), PlayerControls::default());
    let view = next.step(&Input::default());
    assert_eq!((view.fade, view.main_menu), (0.0, false));
}

#[test]
fn the_players_death_loads_the_last_save() {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    let me = r.session.runtime().expect("runtime").player();
    r.step(&key(KeyCode::F5));
    let path = r.save_path();
    r.until("the save to be written", 30, |_, _| path.exists());
    r.session.runtime_mut().expect("runtime").kill(me, None);
    r.until("the player to be dead", 10, |s, _| s.is_dead());
    // After fPlayerDeathReloadTime the newest save loads, and the player
    // lives again.
    let mut dead_for = 0.0;
    while r.session.is_dead() {
        r.step(&Input::default());
        dead_for += DT;
        assert!(dead_for < 120.0, "the reload never came");
        std::thread::sleep(Duration::from_micros(500));
    }
    assert!(dead_for >= sky_game::player::DEATH_RELOAD_TIME - 0.1);
    assert!(!r.session.runtime().expect("runtime").is_dead(me));
}

#[test]
fn death_loads_a_newer_save_made_beside_the_quicksave() {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    let me = r.session.runtime().expect("runtime").player();
    let quick = r.save_path();
    let held = r.dir.path().join("held");
    let journal = r.dir.path().join("save-1.skysave");
    for (health, to) in [(321.0, &held), (222.0, &journal)] {
        let rt = r.session.runtime_mut().expect("runtime");
        rt.set_actor_value(me, "Health", health);
        r.step(&key(KeyCode::F5));
        r.until("the save to be written", 30, |_, _| quick.exists());
        r.step(&Input::release(KeyCode::F5));
        std::fs::rename(&quick, to).expect("rename");
        // The files say when they were saved, in seconds.
        std::thread::sleep(Duration::from_millis(1100));
    }
    std::fs::rename(&held, &quick).expect("rename");
    // A damaged file, newer than both, is passed over.
    std::fs::write(r.dir.path().join("save-2.skysave"), b"broken").expect("write");
    r.session.runtime_mut().expect("runtime").kill(me, None);
    r.until("the newer save to load", 120, |s, _| {
        s.runtime()
            .and_then(|rt| rt.actor_value(me, "Health"))
            .is_some_and(|h| (h - 222.0).abs() < 1e-3)
    });
}

#[test]
fn death_passes_over_a_save_whose_body_is_damaged() {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    let me = r.session.runtime().expect("runtime").player();
    let quick = r.save_path();
    r.session
        .runtime_mut()
        .expect("runtime")
        .set_actor_value(me, "Health", 321.0);
    r.step(&key(KeyCode::F5));
    r.until("the save to be written", 30, |_, _| quick.exists());
    // A newer save with a whole header over a changed body.
    std::thread::sleep(Duration::from_millis(1100));
    let mut bytes = std::fs::read(&quick).expect("read");
    *bytes.last_mut().expect("bytes") ^= 0xFF;
    assert!(sky_save::read_info(&bytes).is_ok(), "the header is whole");
    std::fs::write(r.dir.path().join("save-1.skysave"), &bytes).expect("write");
    r.session.runtime_mut().expect("runtime").kill(me, None);
    r.until("the older save to load", 120, |s, _| {
        s.runtime()
            .and_then(|rt| rt.actor_value(me, "Health"))
            .is_some_and(|h| (h - 321.0).abs() < 1e-3)
    });
    assert!(!r.session.is_dead());

    // With nothing older to try, it is said. (A player not yet seen alive
    // after a load is the save's own dead, which no load follows.)
    for _ in 0..10 {
        r.step(&Input::default());
    }
    std::fs::write(&quick, &bytes).expect("write");
    r.session.runtime_mut().expect("runtime").kill(me, None);
    r.until("the failure to be said", 120, |s, _| {
        s.last_notice()
            .is_some_and(|n| n.starts_with("The game could not be loaded"))
    });
    assert!(r.session.is_dead());
}

#[test]
fn a_death_with_no_save_to_load_is_said() {
    // An empty save directory, then one holding only a bad header.
    for (file, why) in [
        (None, "there is no save"),
        (Some(&b"broken"[..]), "no save can be read"),
    ] {
        let mut r = boot();
        r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
        if let Some(bytes) = file {
            std::fs::write(r.dir.path().join("save-1.skysave"), bytes).expect("write");
        }
        let me = r.session.runtime().expect("runtime").player();
        r.session.runtime_mut().expect("runtime").kill(me, None);
        let said = format!("The game could not be loaded: {why}");
        r.until("it to be said", 120, |s, _| {
            s.last_notice() == Some(said.as_str())
        });
        assert!(r.session.is_dead());
    }
}

#[test]
fn quickloading_a_damaged_save_is_said() {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    std::fs::write(r.save_path(), b"broken").expect("write");
    r.step(&key(KeyCode::F9));
    r.until("the failure", 60, |s, _| {
        s.last_notice()
            .is_some_and(|n| n.starts_with("The game could not be loaded"))
    });
}

#[test]
fn quickloading_with_no_quicksave_is_said() {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    r.step(&key(KeyCode::F9));
    assert_eq!(
        r.session.last_notice(),
        Some("The game could not be loaded: there is no quicksave")
    );
}

#[test]
fn a_save_that_cannot_be_written_is_said() {
    // The save directory is a file: nothing can be written in it.
    let dir = tempfile::NamedTempFile::new().expect("file");
    let path = dir.path().to_path_buf();
    let mut r = boot_from(0, |c| c.saves.dir = path);
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    r.step(&key(KeyCode::F5));
    r.until("the failure", 30, |s, _| {
        s.last_notice()
            .is_some_and(|n| n.starts_with("The game could not be saved"))
    });
}

#[test]
fn a_session_started_at_a_frame_counts_from_it() {
    // The frames the window presented while the session loaded: its clock
    // is the window's (what `--screenshot-at` and the scripted input read).
    let mut r = boot_from(1000, |_| {});
    assert_eq!(r.session.frame(), 1000);
    r.step(&Input::default());
    assert_eq!(r.session.frame(), 1001);
}

#[test]
fn escape_quits_only_on_a_second_press_soon_after() {
    let mut r = boot();
    assert!(!r.step(&key(KeyCode::Escape)).quit, "it asks first");
    r.step(&Input::release(KeyCode::Escape));
    // Long after, it asks again.
    for _ in 0..(4.0 / DT) as usize {
        r.step(&Input::default());
    }
    assert!(!r.step(&key(KeyCode::Escape)).quit);
    r.step(&Input::release(KeyCode::Escape));
    assert!(r.step(&key(KeyCode::Escape)).quit);
}

#[test]
fn the_mouse_looks_with_no_button_held_and_by_the_settings() {
    let motion = Input {
        pointer: vec![Pointer::Motion {
            dx: 100.0,
            dy: 50.0,
        }],
        ..Input::default()
    };
    let turned = |controls: ControlSettings| {
        let mut r = boot_from(0, |c| c.controls = controls);
        let before = r.step(&Input::default()).camera;
        let after = r.step(&motion).camera;
        (after.yaw - before.yaw, after.pitch - before.pitch)
    };
    let (yaw, pitch) = turned(ControlSettings::default());
    assert!(yaw.abs() > 0.1 && pitch.abs() > 0.05, "{yaw} {pitch}");
    let (fast, inverted) = turned(ControlSettings::from_ini(
        "[Controls]\nfMouseHeadingSensitivity=0.025\nbInvertYValues=1\n",
    ));
    assert!((fast - 2.0 * yaw).abs() < 1e-4, "{fast} {yaw}");
    assert!((inverted + 2.0 * pitch).abs() < 1e-4, "{inverted} {pitch}");
}

#[test]
fn losing_the_focus_lets_go_of_the_movement_keys() {
    let mut r = boot();
    r.step(&key(KeyCode::F1));
    let moved = |r: &mut common::Headless, first: Input| {
        let a = r.step(&first).camera.position;
        let mut b = a;
        for _ in 0..5 {
            b = r.step(&Input::default()).camera.position;
        }
        (b - a).length()
    };
    assert!(moved(&mut r, key(KeyCode::KeyW)) > 1.0);
    let lost = Input {
        pointer: vec![Pointer::FocusLost],
        ..Input::default()
    };
    assert!(moved(&mut r, lost) < 1e-3);
}

#[test]
fn auto_move_walks_on_until_a_movement_key() {
    let mut r = boot();
    let_the_player_go(&mut r);
    let mut travel = |first: Input| {
        let a = r.step(&first).camera.position;
        let mut b = a;
        for _ in 0..5 {
            b = r.step(&Input::default()).camera.position;
        }
        (b - a).truncate().length()
    };
    assert!(travel(key(KeyCode::KeyC)) > 1.0, "walking with no key held");
    travel(Input::release(KeyCode::KeyC));
    travel(key(KeyCode::KeyS));
    travel(Input::release(KeyCode::KeyS));
    for _ in 0..10 {
        travel(Input::default());
    }
    assert!(travel(Input::default()) < 1.0, "a movement key ended it");
}

#[test]
fn losing_the_focus_ends_the_auto_move() {
    let mut r = boot();
    let_the_player_go(&mut r);
    let travel = |r: &mut common::Headless, first: Input| {
        let a = r.step(&first).camera.position;
        let mut b = a;
        for _ in 0..5 {
            b = r.step(&Input::default()).camera.position;
        }
        (b - a).truncate().length()
    };
    assert!(travel(&mut r, key(KeyCode::KeyC)) > 1.0);
    let mut lost = Input::default();
    lost.focus_lost();
    r.step(&lost);
    assert!(travel(&mut r, Input::default()) < 1.0);
}

/// Alt-tabbing while the game loads: everything is queued for the first
/// frame, which takes the focus loss before the keys.
#[test]
fn keys_queued_before_a_lost_focus_do_not_stick() {
    let mut r = boot();
    r.step(&key(KeyCode::F1));
    let mut queued = key(KeyCode::KeyW);
    queued.merge(key(KeyCode::AltLeft));
    queued.pointer.push(Pointer::Motion { dx: 300.0, dy: 0.0 });
    queued.focus_lost();
    let before = r.step(&Input::default()).camera;
    let a = r.step(&queued).camera;
    let mut b = a;
    for _ in 0..5 {
        b = r.step(&Input::default()).camera;
    }
    assert!((b.position - before.position).length() < 1e-3);
    assert_eq!(b.yaw, before.yaw);
}

#[test]
fn a_paused_world_stands_still_and_goes_on_without_a_jump() {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    let me = r.session.runtime().expect("runtime").player();
    let health = |r: &mut crate::common::Headless| {
        let rt = r.session.runtime().expect("runtime");
        rt.actor_value(me, "Health").expect("health")
    };
    // Hurt, walking, and past what regeneration waits for. The fixture's
    // race has no rates of its own.
    r.step(&key(KeyCode::KeyW));
    let rt = r.session.runtime_mut().expect("runtime");
    for (name, value) in [
        ("Health", 1000.0),
        ("HealRate", 1.0),
        ("HealRateMult", 100.0),
    ] {
        rt.set_actor_value(me, name, value);
    }
    rt.damage_actor_value(me, "Health", 900.0);
    for _ in 0..600 {
        r.step(&Input::default());
    }
    let before = r.step(&Input::default());
    let a = health(&mut r);
    let b = r.step(&Input::default());
    let a_next = health(&mut r);
    assert!(a_next > a, "regenerating: {a} {a_next}");
    let walked = (b.camera.position - before.camera.position).length();

    r.session.pause_world(true);
    let held = r.step(&Input::default());
    let h = health(&mut r);
    for _ in 0..120 {
        r.step(&Input::default());
    }
    let still = r.step(&Input::default());
    assert_eq!(health(&mut r), h, "no regeneration");
    assert_eq!(still.camera.position, held.camera.position, "no walking");
    assert_eq!(still.anim_time, held.anim_time, "no animation");
    assert!(still.menu_time > held.menu_time + 1.9);
    assert!(r.session.runtime().expect("runtime").menu_mode());

    r.session.pause_world(false);
    let after = r.step(&Input::default());
    assert!(!r.session.runtime().expect("runtime").menu_mode());
    assert!((after.anim_time - still.anim_time - f64::from(DT)).abs() < 1e-6);
    let jumped = (after.camera.position - still.camera.position).length();
    assert!(jumped <= walked * 2.0 + 1.0, "{jumped} after {walked}");
    let gained = health(&mut r) - h;
    assert!(
        gained >= 0.0 && gained < (a_next - a) * 3.0 + 1e-3,
        "{gained} at once after the menu"
    );
}

/// Hours passing at once move the calendar, a quicksave then keeps them,
/// and sleeping or waiting is refused in the air.
#[test]
fn time_passes_is_saved_and_is_refused_in_the_air() {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    r.step(&Input::default());
    let before = r.session.game_days();
    r.session.pass_time(48.5);
    r.step(&Input::default());
    let after = r.session.game_days();
    assert!(
        (after - before - 48.5 / 24.0).abs() < 1e-3,
        "{before} {after}"
    );
    r.step(&key(KeyCode::F5));
    let path = r.save_path();
    r.until("the save to be written", 30, |_, _| path.exists());
    r.session.pass_time(10.0);
    r.step(&key(KeyCode::F9));
    r.until("the save to load", 60, |s, _| {
        (s.game_days() - after).abs() < 1e-2
    });

    // Falling: no waiting and no sleeping.
    let_the_player_go(&mut r);
    let at = r.session.game_days();
    let refused = r.session.rest(false, 3).expect_err("in the air");
    assert!(refused.contains("cannot wait"), "{refused}");
    let refused = r.session.rest(true, 3).expect_err("in the air");
    assert!(refused.contains("cannot sleep"), "{refused}");
    assert!((r.session.game_days() - at).abs() < 1e-3);
    // Flying (the viewer's camera) is not in the air to the game.
    r.step(&key(KeyCode::F1));
    r.session.rest(false, 3).expect("may wait");
    assert!((r.session.game_days() - at - 3.0 / 24.0).abs() < 1e-2);
}

/// A fortify effect that ends during a rest lowers health and its maximum
/// together: no harm was done, and all the hours pass.
#[test]
fn a_fortify_effect_ending_does_not_break_off_a_rest() {
    let world = world_of(vec![
        ("Doors.esm", doors_plugin()),
        ("Magic.esp", mx::magic_plugin(None)),
    ])
    .expect("fixture");
    let mut r = boot_in(world, GlobalFormId::new(0, fx::INN), 0, |_| {});
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    r.step(&Input::default());
    r.step(&key(KeyCode::F1));
    let rt = r.session.runtime_mut().expect("runtime");
    let me = rt.player();
    let full = rt.actor_value_max(me, "Health").expect("health");
    let item = rt
        .magic_item(GlobalFormId::new(1, mx::FORTIFY))
        .expect("the spell");
    rt.apply_magic(Cast {
        item: &item,
        target: me,
        caster: Some(me),
        seconds: None,
        splash: false,
    });
    assert_eq!(rt.actor_value_max(me, "Health"), Some(full + 50.0));
    let before = r.session.game_days();
    r.session.rest(false, 24).expect("may wait");
    let hours = (r.session.game_days() - before) * 24.0;
    assert!((hours - 24.0).abs() < 0.2, "{hours} hours");
    let rt = r.session.runtime().expect("runtime");
    assert_eq!(rt.actor_value_max(me, "Health"), Some(full));
}

/// The player's health run out between two hours (a script): no more pass.
#[test]
fn a_rest_stops_when_the_players_health_is_gone() {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    r.step(&Input::default());
    r.step(&key(KeyCode::F1));
    let rt = r.session.runtime_mut().expect("runtime");
    let me = rt.player();
    rt.damage_actor_value(me, "Health", 100_000.0);
    let before = r.session.game_days();
    r.session.rest(false, 24).expect("may wait");
    let hours = (r.session.game_days() - before) * 24.0;
    assert!(hours < 1.5, "{hours} hours");
}

/// The inn with water `height` above the player's feet (the fixture has
/// no floor).
fn flooded(height: f32) -> common::Headless {
    let world = fx::doors_world().expect("door fixture");
    let dir = tempfile::tempdir().expect("temp dir");
    let vfs = Arc::new(sky_vfs::Vfs::builder().build().expect("empty vfs"));
    let interior = assemble_interior(&world, fx::gid(fx::INN), WaterOptions::default());
    let mut setup = CellSetup::from_interior(world, vfs, interior.expect("cell"), Duration::ZERO);
    let feet = setup.spawn.position.z - sky_game::adapt::EYE_HEIGHT;
    setup.water = Some(sky_game::water::interior_plane(
        feet + height,
        Arc::new(sky_render::WaterStyle::default()),
        None,
    ));
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(|_| FakeAudio::default()));
    config.ui.on = false;
    config.lod = false;
    config.threads = 1;
    common::Headless {
        session: Session::interior(setup, config),
        scene: Default::default(),
        dir,
    }
}

/// Deep water floats the player with its eye above the surface, and
/// `IsSwimming` and the sneak follow; flying out of it ends both.
#[test]
fn a_session_in_deep_water_swims() {
    let mut h = flooded(1000.0);
    let start = h.step(&Input::default());
    let surface = start.camera.position.z - sky_game::adapt::EYE_HEIGHT + 1000.0;
    h.until("the swim", 20, |s, _| {
        s.runtime().is_some_and(|rt| rt.is_player_swimming())
    });
    for _ in 0..(20.0 / DT) as usize {
        h.step(&Input::default());
    }
    let view = h.step(&Input::act(Act::Sneak));
    let eye = view.camera.position.z - surface;
    assert!((eye - 20.0).abs() < 2.0, "{eye}");
    let rt = h.session.runtime().expect("scripts");
    assert!(!rt.is_sneaking(rt.player()));
    h.step(&key(KeyCode::F1));
    assert!(!h.session.runtime().expect("scripts").is_player_swimming());
}

/// Saved while swimming: the load puts the player back afloat, and nothing
/// of the swim has to be in the save.
#[test]
fn a_save_made_swimming_loads_swimming() {
    let mut h = flooded(1000.0);
    h.until("the swim", 20, |s, _| {
        s.runtime().is_some_and(|rt| rt.is_player_swimming())
    });
    for _ in 0..(20.0 / DT) as usize {
        h.step(&Input::default());
    }
    let at = h.step(&key(KeyCode::F5)).camera.position;
    let path = h.save_path();
    h.until("the save to be written", 30, |_, _| path.exists());
    h.step(&key(KeyCode::F1));
    h.step(&key(KeyCode::F9));
    h.until("the save to load", 60, |s, _| {
        s.runtime().is_some_and(|rt| rt.is_player_swimming())
            && s.camera().position.distance(at) < 2.0
    });
}

/// A dead body does not swim.
#[test]
fn dying_in_the_water_ends_the_swim() {
    let mut h = flooded(1000.0);
    h.until("the swim", 20, |s, _| {
        s.runtime().is_some_and(|rt| rt.is_player_swimming())
    });
    let rt = h.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.set_actor_value(me, "Health", 0.0);
    h.until("the death", 20, |s, _| {
        s.is_dead() && !s.runtime().is_some_and(|rt| rt.is_player_swimming())
    });
}

/// Under deep water the breath runs out, a save keeps what is left of it,
/// and the player drowns before it comes up.
#[test]
fn a_session_under_water_drowns() {
    let mut h = flooded(3000.0);
    h.until("the swim", 20, |s, _| {
        s.runtime().is_some_and(|rt| rt.is_player_swimming())
    });
    let held = |h: &common::Headless| h.session.runtime().expect("scripts").breath_held();
    for _ in 0..(5.0 / DT) as usize {
        h.step(&Input::default());
    }
    let saved = held(&h);
    assert!(saved > 4.0, "{saved}");
    h.step(&key(KeyCode::F5));
    let path = h.save_path();
    h.until("the save to be written", 30, |_, _| path.exists());
    // Three seconds more are held; the load brings the saved ones back.
    for _ in 0..(3.0 / DT) as usize {
        h.step(&Input::default());
    }
    h.step(&key(KeyCode::F9));
    h.until("the save to load", 60, |s, _| {
        s.runtime()
            .is_some_and(|rt| (rt.breath_held() - saved).abs() < 1.0)
    });
    let after = held(&h);
    for _ in 0..(1.0 / DT) as usize {
        h.step(&Input::default());
    }
    assert!(held(&h) > after + 0.5, "{after} {}", held(&h));
    h.until("the drowning", 60, |s, _| s.is_dead());
}
