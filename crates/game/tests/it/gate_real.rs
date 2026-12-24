//! The guard at Whiterun's gate (issue #514), a temporary actor who
//! persists with Whiterun: he stands at the gate for a player who never
//! saw the city, and his lines open it.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it gate_real:: -- --ignored --nocapture --test-threads 1
//! ```

use std::f32::consts::{PI, TAU};
use std::path::PathBuf;
use std::time::Duration;

use glam::Vec3;
use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::exterior::open_worldspace;
use sky_game::session::{Input, Pointer, Session, SessionConfig};
use sky_game::sink::{RecordingScene, UiTarget};
use sky_game::travel::SpaceKey;
use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

use crate::common::Headless;

const GUARD: GlobalFormId = GlobalFormId(0x000D_C9E4);
const PERSUADE: GlobalFormId = GlobalFormId(0x000D_1978);
const GATE: GlobalFormId = GlobalFormId(0x0001_B1F1);
/// The player's start: on the road, west of the gate.
const ROAD: Vec3 = Vec3::new(17500.0, -7000.0, -3500.0);
/// Where the guard meets those who come (`WhiterunGateGuard`).
const POST: Vec3 = Vec3::new(19138.0, -7147.0, -3584.0);
/// `SittingAngleLimit`: a global nothing writes during play.
const MARK: GlobalFormId = GlobalFormId(0x0007_F8F0);

/// A new game, the player on the road before the gate, the city never
/// loaded, with the game's menus.
fn on_the_road() -> Option<Headless> {
    let Ok(data) = std::env::var("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return None;
    };
    let setup = open_worldspace(&data, None, None, "Tamriel", (4, -2)).expect("Tamriel");
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(|_| FakeAudio::default()));
    config.ui.data_dir = data;
    config.lod = false;
    config.start_pos = Some(ROAD);
    let mut r = Headless {
        session: Session::exterior(setup, config),
        scene: RecordingScene::default(),
        dir,
    };
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    r.session.start_ui(UiTarget {
        gpu: sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue),
        format: wgpu::TextureFormat::Rgba8Unorm,
        size: (1280, 720),
    });
    r.until("the start", 180, |s, _| s.runtime().is_some() && s.stands());
    Some(r)
}

fn wait(r: &mut Headless, input: &Input, frames: usize) {
    for _ in 0..frames {
        r.step(input);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Turns the player's eye to `point` with the mouse.
fn face(r: &mut Headless, point: Vec3) {
    for _ in 0..8 {
        let eye = r.session.camera();
        let to = point - eye.position;
        let turn = (to.y.atan2(to.x) - eye.yaw + PI).rem_euclid(TAU) - PI;
        let tilt = to.z.atan2(to.truncate().length()) - eye.pitch;
        let motion = Pointer::Motion {
            dx: -turn / 0.002,
            dy: -tilt / 0.002,
        };
        wait(
            r,
            &Input {
                pointer: vec![motion],
                ..Input::default()
            },
            1,
        );
    }
}

/// Walks toward `to` until within `near` of it, flat.
fn walk(r: &mut Headless, to: Vec3, near: f32) {
    r.step(&Input::press(KeyCode::KeyW));
    for _ in 0..900 {
        let at = r.session.camera().position;
        if at.truncate().distance(to.truncate()) < near {
            break;
        }
        face(r, to.truncate().extend(at.z));
    }
    r.step(&Input::release(KeyCode::KeyW));
    let at = r.session.camera().position;
    assert!(
        at.truncate().distance(to.truncate()) < near,
        "stopped at {at}"
    );
}

/// Quickloads, and returns once the saved game is in: the mark set
/// after the save is gone.
fn load(r: &mut Headless) {
    let rt = r.session.runtime_mut().expect("runtime");
    let saved = rt.global(MARK);
    rt.set_global(MARK, 12_345.0);
    r.step(&Input::press(KeyCode::F9));
    wait(r, &Input::release(KeyCode::F9), 1);
    r.until("the load", 180, |s, _| {
        s.runtime().is_some_and(|rt| rt.global(MARK) == saved) && s.stands()
    });
}

/// The guard stands at his post, alive and drawn, and the gate is locked
/// or not as `locked` says.
fn at_the_gate(r: &mut Headless, locked: bool) {
    r.until("the guard", 120, |s, _| {
        s.ai()
            .is_some_and(|ai| ai.pending() == 0 && ai.driver.ai.actor(GUARD).is_some())
    });
    let rt = r.session.runtime_mut().expect("runtime");
    let at = Vec3::from(rt.position(GUARD).expect("placed"));
    assert!(at.distance(POST) < 128.0, "{at}");
    assert!(!rt.is_dead(GUARD) && !rt.is_disabled(GUARD));
    assert_eq!(rt.lock_level_of(GATE).is_some(), locked);
    let ai = r.session.ai().expect("ai");
    let guards = (ai.driver.ai.actors().iter()).filter(|a| a.reference == GUARD);
    assert_eq!(guards.count(), 1);
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn the_guard_stands_at_the_gate_and_his_lines_open_it() {
    let Some(mut r) = on_the_road() else { return };
    let city = r
        .session
        .world()
        .worldspace_id("WhiterunWorld")
        .expect("city");
    walk(&mut r, POST, 250.0);
    at_the_gate(&mut r, true);
    // Saved and loaded at the gate: he is there again.
    r.step(&Input::press(KeyCode::F5));
    let save = r.save_path();
    r.until("the quicksave", 60, |_, _| save.exists());
    wait(&mut r, &Input::default(), 30);
    load(&mut r);
    at_the_gate(&mut r, true);

    assert!(r.session.talk_to(GUARD));
    // The greeting is skipped, and his first topic (Persuade) chosen.
    wait(&mut r, &Input::default(), 30);
    r.step(&Input::press(KeyCode::Enter));
    wait(&mut r, &Input::release(KeyCode::Enter), 120);
    let rt = r.session.runtime_mut().expect("runtime");
    let topics = rt.dialogue_topics(GUARD);
    assert_eq!(topics[0].topic, PERSUADE, "{topics:?}");
    assert!(r.session.menu_open(), "talking");
    r.step(&Input::press(KeyCode::Enter));
    wait(&mut r, &Input::release(KeyCode::Enter), 30);
    // His answer, skipped too: the gate opens at its end.
    r.step(&Input::press(KeyCode::Enter));
    wait(&mut r, &Input::release(KeyCode::Enter), 30);
    r.until("the gate unlocked", 60, |s, _| {
        s.runtime_mut()
            .expect("runtime")
            .lock_level_of(GATE)
            .is_none()
    });
    for _ in 0..20 {
        if !r.session.menu_open() {
            break;
        }
        r.step(&Input::press(KeyCode::Tab));
        wait(&mut r, &Input::release(KeyCode::Tab), 60);
    }
    assert!(!r.session.menu_open(), "still talking");

    // Saved and loaded with it open: it stays so, and leads in.
    r.step(&Input::press(KeyCode::F5));
    wait(&mut r, &Input::release(KeyCode::F5), 60);
    load(&mut r);
    at_the_gate(&mut r, false);
    let door = Vec3::new(19312.0, -7424.0, -3470.0);
    walk(&mut r, door, 200.0);
    face(&mut r, door);
    for _ in 0..20 {
        r.step(&Input::press(KeyCode::KeyE));
        wait(&mut r, &Input::release(KeyCode::KeyE), 30);
        if r.session.space() == SpaceKey::Exterior(city) {
            break;
        }
    }
    r.until("inside", 180, |s, _| {
        s.space() == SpaceKey::Exterior(city) && s.stands()
    });
    r.until("the city's people", 120, |s, _| {
        s.ai().is_some_and(|ai| ai.pending() == 0)
    });
    // Gone out of the city's cells to his post: once, not also there.
    let ai = r.session.ai().expect("ai");
    assert!(ai.driver.ai.actor(GUARD).is_none(), "inside too");
}
