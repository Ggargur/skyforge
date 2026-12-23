//! Character creation in a running game, headless: the script's call opens
//! the movie, the keys choose, the body is made again, the mouse turns it,
//! and a load takes the menu down.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it race_menu_real:: -- --ignored --nocapture
//! ```

use std::path::PathBuf;

use crate::common::Headless;

use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::keys::KeyAction;
use sky_game::player_body::PLAYER_KEY;
use sky_game::session::{Input, Key, Pointer, PointerButton, Session, SessionConfig};
use sky_game::sink::{RecordingScene, UiTarget};
use winit::keyboard::KeyCode;

/// A key that types `c`, pressed (`repeat` for the system's) or let go.
fn typed(code: KeyCode, c: char, pressed: bool, repeat: bool) -> Input {
    Input {
        keys: vec![Key {
            code,
            pressed,
            repeat,
            text: pressed.then_some(c),
        }],
        ..Input::default()
    }
}

fn run(r: &mut Headless, frames: usize) {
    for _ in 0..frames {
        r.step(&Input::default());
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn press(r: &mut Headless, code: KeyCode) {
    r.step(&Input::press(code));
    r.step(&Input::release(code));
    run(r, 60);
}

fn race(r: &mut Headless) -> Option<sky_loadorder::GlobalFormId> {
    let rt = r.session.runtime_mut().expect("runtime");
    rt.player_look().map(|l| l.race)
}

fn target(gpu: &sky_render::Gpu) -> UiTarget {
    UiTarget {
        gpu: sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue),
        format: wgpu::TextureFormat::Rgba8Unorm,
        size: (1280, 720),
    }
}

/// The player in the Bannered Mare, with no menus yet.
fn in_the_mare() -> Option<Headless> {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return None;
    };
    let dir = tempfile::tempdir().expect("temp dir");
    let cell =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("the Mare");
    let mut c = SessionConfig::<FakeAudio>::default();
    c.saves.dir = dir.path().to_path_buf();
    c.saves.autosave = false;
    c.scripts = Some(GameLog::new(None).expect("log"));
    c.audio = Some(Box::new(|_| FakeAudio::default()));
    c.ui.data_dir = data.clone();
    c.lod = false;
    let r = Headless {
        session: Session::interior(cell, c),
        scene: RecordingScene::default(),
        dir,
    };
    Some(r)
}

/// `--race-menu` asks before the movies are in, which the window reads one
/// a frame: the menu waits for its own.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn the_menu_asked_before_its_movie_is_in_opens_later() {
    let Some(mut r) = in_the_mare() else { return };
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    r.until("the scripts to start", 120, |s, _| s.runtime().is_some());
    r.session.ask_race_menu();
    r.until("the menu", 60, |s, _| {
        s.step_ui(target(&gpu));
        s.menu_open()
    });
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn the_scripts_call_makes_a_character_and_a_load_takes_the_menu_down() {
    let Some(mut r) = in_the_mare() else { return };
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    r.session.start_ui(target(&gpu));
    r.until("the scripts to start", 120, |s, _| s.runtime().is_some());
    run(&mut r, 200);
    r.step(&Input::action(KeyAction::QuickSave));
    run(&mut r, 60);
    let was = race(&mut r);

    // As the opening's stage 75 does.
    let rt = r.session.runtime_mut().expect("runtime");
    rt.vm_mut()
        .call_static("Game", "ShowRaceMenu", Vec::new())
        .expect("the native");
    r.until("the menu", 120, |s, _| s.menu_open());
    run(&mut r, 60);

    // Another race: the script hears of it and the body is made again.
    let body = |r: &Headless| {
        let player = r.scene.instances.iter().find(|i| i.model == PLAYER_KEY);
        format!("{:?}", player.and_then(|i| i.actor.as_ref()))
    };
    let shown = body(&r);
    press(&mut r, KeyCode::ArrowUp);
    assert_ne!(race(&mut r), was);
    assert_ne!(body(&r), shown, "the body was not made again");

    // Dragging with the right button turns the figure, not the camera.
    let button = |pressed| Input {
        pointer: vec![Pointer::Button {
            button: PointerButton::Right,
            pressed,
        }],
        ..Input::default()
    };
    let cursor = |x| Input {
        pointer: vec![Pointer::Cursor { x, y: 360.0 }],
        ..Input::default()
    };
    r.step(&cursor(900.0));
    let before = r.step(&Input::default());
    let facing = r.scene.motions.get(PLAYER_KEY).map(|m| m.0);
    r.step(&button(true));
    r.step(&cursor(1000.0));
    r.step(&button(false));
    let after = r.step(&cursor(1100.0));
    assert_eq!(before.camera.position, after.camera.position);
    let turned = r.scene.motions.get(PLAYER_KEY).map(|m| m.0);
    let angle = |m: Option<glam::Mat4>| m.expect("shown").transform_vector3(glam::Vec3::X);
    let by = angle(facing).angle_between(angle(turned));
    assert!((by - 1.0).abs() < 0.05, "100 pixels turned it by {by}");

    // R asks the name; held on, it types nothing.
    r.step(&typed(KeyCode::KeyR, 'r', true, false));
    run(&mut r, 30);
    for _ in 0..3 {
        r.step(&typed(KeyCode::KeyR, 'r', true, true));
    }
    r.step(&typed(KeyCode::KeyR, 'r', false, false));
    for (code, c) in [(KeyCode::KeyA, 'A'), (KeyCode::KeyL, 'l')] {
        r.step(&typed(code, c, true, false));
        r.step(&typed(code, c, false, false));
    }
    press(&mut r, KeyCode::Enter);
    assert!(!r.session.menu_open());
    let rt = r.session.runtime_mut().expect("runtime");
    assert_eq!(rt.character().name, "Al");

    // A load with the menu up takes it down, and the choice with it.
    r.session.ask_race_menu();
    r.until("the menu again", 120, |s, _| s.menu_open());
    r.step(&Input::action(KeyAction::QuickLoad));
    r.until("the load", 600, |s, _| {
        !s.menu_open()
            && s.runtime()
                .is_some_and(|rt| rt.character() == Default::default())
    });
    assert_eq!(race(&mut r), was);
}
