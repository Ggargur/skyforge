//! Fast travel over the synthetic `marker_fixture`, and on the game's
//! data.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use glam::Vec3;
use sky_game::adapt::{EYE_HEIGHT, Spawn};
use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::exterior::{ExteriorSetup, open_worldspace};
use sky_game::keys::KeyAction;
use sky_game::session::{Input, Session, SessionConfig};
use sky_game::sink::RecordingScene;
use sky_game::travel::SpaceKey;
use sky_papyrus::{ObjRef, Value};
use sky_records::world::{MAP_MARKER_CAN_TRAVEL, MAP_MARKER_VISIBLE};
use sky_runtime::form_handle;
use sky_vfs::Vfs;
use sky_world::marker_fixture::*;
use winit::keyboard::KeyCode;

use crate::common::Headless;

/// A booted session over the fixture's worldspace `ws`, the player near
/// [`TOWN`], flying unless `walk`.
fn boot(ws: u32, walk: bool) -> Headless {
    let world = marker_world().expect("world");
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(|_| FakeAudio::default()));
    config.ui.on = false;
    config.lod = false;
    config.fly = !walk;
    config.threads = 1;
    let setup = ExteriorSetup {
        physics: sky_game::physics::PhysicsData::read(&world),
        worldspace: gid(ws),
        edid: "Fixture".into(),
        vfs: Arc::new(Vfs::builder().build().expect("vfs")),
        mesh_water: None,
        water_types: Vec::new(),
        spawn: Spawn {
            position: Vec3::from(TOWN_AT) + Vec3::Z * EYE_HEIGHT,
            yaw: 0.0,
            from_marker: true,
        },
        elapsed: Duration::ZERO,
        world,
    };
    let mut r = Headless {
        session: Session::exterior(setup, config),
        scene: RecordingScene::default(),
        dir,
    };
    r.until("the scripts", 30, |s, _| s.runtime().is_some());
    r
}

fn travel(r: &mut Headless, marker: u32) -> Result<(), String> {
    r.session.fast_travel(gid(marker), &mut r.scene)
}

fn refused(r: &mut Headless, marker: u32, with: &str) {
    let days = r.session.game_days();
    let at = r.session.camera().position;
    let message = travel(r, marker).expect_err("refused");
    assert!(message.contains(with), "{message}");
    assert_eq!(r.session.camera().position, at);
    assert_eq!(r.session.game_days(), days);
}

#[test]
fn a_trip_takes_the_way_s_hours_and_ends_at_the_marker_s_heading() {
    let mut r = boot(SKYRIM, false);
    let days = r.session.game_days();
    travel(&mut r, CITY).expect("travels");
    assert_eq!(r.session.fast_travels().0, 1);
    // 60,300 units at 80.1 a second and a TimeScale of 20: 4.18 hours.
    let way = (HEADING_AT[0] - TOWN_AT[0]).hypot(HEADING_AT[1] - TOWN_AT[1]);
    let hours = f64::from(way / 80.1) * 20.0 / 3600.0;
    let passed = (r.session.game_days() - days) * 24.0;
    assert!((passed - hours).abs() < 0.01, "{passed} {hours}");
    let camera = r.session.camera();
    let eye = Vec3::from(HEADING_AT) + Vec3::Z * EYE_HEIGHT;
    assert!(camera.position.distance(eye) < 1.0, "{}", camera.position);
    let yaw = std::f32::consts::FRAC_PI_2 - HEADING_TURN;
    assert!((camera.yaw - yaw).abs() < 1e-4, "{}", camera.yaw);
}

/// Within one worldspace too: what the first frames there draw may not be
/// asked for yet.
#[test]
fn a_save_on_arriving_waits_some_frames_for_its_picture() {
    let mut r = boot(SKYRIM, false);
    r.wait(20);
    travel(&mut r, CITY).expect("travels");
    let mut frames = 1;
    let mut view = r.step(&Input::press(KeyCode::F5));
    while view.shutters.is_empty() {
        assert!(frames < 5000, "no picture is asked for");
        view = r.step(&Input::default());
        frames += 1;
    }
    assert!(frames > 10, "asked for in frame {frames}");
}

#[test]
fn a_marker_that_is_no_way_to_go_is_refused() {
    let mut r = boot(SKYRIM, false);
    // The town, where the player stands, is discovered as soon as the
    // markers are read, on a thread; the cave is far away.
    r.until("the town's discovery", 30, |s, _| {
        s.runtime()
            .and_then(|rt| rt.map_marker(gid(TOWN)))
            .is_some_and(|flags| flags & MAP_MARKER_CAN_TRAVEL != 0)
    });
    refused(&mut r, CAVE, "discovered");
    // On the map is not discovered: the cave as `AddToMap(false)` leaves
    // it (the fixture has no scripts).
    let rt = r.session.runtime_mut().expect("runtime");
    let mut snap = rt.snapshot();
    snap.markers.entries.push((gid(CAVE), MAP_MARKER_VISIBLE));
    snap.markers.entries.sort_unstable();
    rt.restore(&snap);
    assert_eq!(rt.map_marker(gid(CAVE)), Some(MAP_MARKER_VISIBLE));
    refused(&mut r, CAVE, "discovered");
    refused(&mut r, RUIN, "at this time");
    refused(&mut r, ROCK, "at this time");
}

#[test]
fn a_heading_that_is_nowhere_is_refused() {
    let mut r = boot(SKYRIM, false);
    let nowhere = [
        ([f32::NAN, 0.0, 0.0], [0.0; 3]),
        ([1.0e30, 0.0, 0.0], [0.0; 3]),
        (HEADING_AT, [0.0, 0.0, f32::INFINITY]),
    ];
    for (position, angle) in nowhere {
        let rt = r.session.runtime_mut().expect("runtime");
        rt.set_reference_placement(gid(HEADING), position, angle);
        refused(&mut r, CITY, "at this time");
        // The cells around the player are looked for: no overflow.
        r.step(&Input::default());
    }
}

#[test]
fn a_worldspace_that_forbids_it_and_a_player_in_the_air_refuse() {
    refused(&mut boot(APART_WORLD, false), CITY, "from this location");
    refused(&mut boot(SKYRIM, true), CITY, "in the air");
}

#[test]
fn the_scripts_switch_refuses_and_is_saved() {
    let mut r = boot(SKYRIM, false);
    // As `Game.EnableFastTravel` leaves it (the fixture has no scripts).
    let switch = |r: &mut Headless, off| {
        let rt = r.session.runtime_mut().expect("runtime");
        let mut snap = rt.snapshot();
        snap.markers.travel_off = off;
        rt.restore(&snap);
    };
    switch(&mut r, true);
    refused(&mut r, CITY, "right now");

    let quick = |r: &mut Headless, action| {
        r.step(&Input {
            actions: vec![action],
            ..Input::default()
        });
    };
    quick(&mut r, KeyAction::QuickSave);
    let path = r.save_path();
    r.until("the save", 30, |_, _| path.exists());
    switch(&mut r, false);
    travel(&mut r, CITY).expect("travels");
    quick(&mut r, KeyAction::QuickLoad);
    r.until("the load", 30, |s, _| {
        s.runtime().is_some_and(|rt| !rt.fast_travel_enabled())
    });
    assert_eq!(r.session.space(), SpaceKey::Exterior(gid(SKYRIM)));
}

/// From Whiterun's worldspace to Riverwood (Tamriel, another space) and
/// back to Dragonsreach's side, on the ground both times.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn from_whiterun_to_riverwood_and_back_on_the_ground() {
    let Ok(dir) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    // Whiterun's marker in `WhiterunWorld`, Riverwood's in `Tamriel`.
    let skyrim = |id| sky_loadorder::GlobalFormId::new(0, id);
    let (whiterun, riverwood) = (skyrim(0x162CE), skyrim(0x162A4));
    let setup = open_worldspace(Path::new(&dir), None, None, "WhiterunWorld", (4, -2))
        .expect("WhiterunWorld");
    let city = setup.worldspace;
    let saves = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = saves.path().to_path_buf();
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(|_| FakeAudio::default()));
    config.ui.on = false;
    config.lod = false;
    let mut r = Headless {
        session: Session::exterior(setup, config),
        scene: RecordingScene::default(),
        dir: saves,
    };
    r.until("the start", 120, |s, _| s.runtime().is_some() && s.stands());

    let go = |r: &mut Headless, marker, trips| {
        let days = r.session.game_days();
        let rt = r.session.runtime_mut().expect("runtime");
        let flags = rt.map_marker(marker).expect("a marker");
        rt.discover_map_marker(marker, flags);
        r.session
            .fast_travel(marker, &mut r.scene)
            .expect("travels");
        r.until("the arrival", 120, |s, _| {
            s.fast_travels().0 == trips && s.stands()
        });
        let hours = r.session.fast_travels().1;
        assert!(hours > 0.0 && hours < 12.0, "{hours}");
        assert!((r.session.game_days() - days) * 24.0 >= hours - 0.01);
        // Sent once: nothing more while the world runs on.
        for _ in 0..30 {
            r.step(&Input::default());
        }
        assert_eq!(r.session.fast_travels().0, trips);
        r.session.camera().position
    };
    let there = go(&mut r, riverwood, 1);
    let tamriel = r.session.space();
    assert_ne!(tamriel, SpaceKey::Exterior(city));
    // The heading marker linked to Riverwood's.
    let heading = Vec3::new(19344.6, -46707.4, -132.75);
    assert!(
        there.truncate().distance(heading.truncate()) < 64.0,
        "{there}"
    );
    let back = go(&mut r, whiterun, 2);
    assert_eq!(r.session.space(), SpaceKey::Exterior(city));
    assert!(back.distance(there) > 10_000.0);

    // A script's trip goes though a script turned the player's off.
    let mut game = |f: &str, arg| {
        let rt = r.session.runtime_mut().expect("runtime");
        rt.vm_mut().call_static("Game", f, vec![arg]).expect(f);
        r.step(&Input::default());
    };
    game("EnableFastTravel", Value::Bool(false));
    let to = ObjRef::new(form_handle(riverwood), "ObjectReference");
    game("FastTravel", Value::Object(to));
    r.until("the script's trip", 120, |s, _| {
        s.fast_travels().0 == 3 && s.stands()
    });
    assert_eq!(r.session.space(), tamriel);
    let own = r.session.fast_travel(whiterun, &mut r.scene);
    assert!(own.is_err(), "the player's own is off");

    // The arrival autosaved there.
    let autosave = sky_game::saves::autosave_path(r.dir.path());
    r.until("the autosave", 30, |_, _| autosave.exists());
}
