//! An actor with nothing to discuss says its line and leaves the player
//! free (issue #525): Vex in the Ragged Flagon on a new game, whose hello
//! is flagged goodbye. Needs a GPU and SKYRIM_DATA.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it free_hello_real:: -- --ignored --nocapture
//! ```

use std::path::PathBuf;
use std::time::Duration;

use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::session::{Input, Pointer, Session, SessionConfig};
use sky_game::sink::{RecordingScene, UiTarget};
use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

use crate::common::Headless;

const VEX: GlobalFormId = GlobalFormId(0x0002_8938);
/// `SittingAngleLimit`: a global nothing writes during play.
const MARK: GlobalFormId = GlobalFormId(0x0007_F8F0);

fn wait(r: &mut Headless, input: &Input, frames: usize) {
    for _ in 0..frames {
        r.step(input);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The voice files played so far (others in the room talk too).
fn voices(r: &Headless) -> Vec<String> {
    let audio = r.session.audio().expect("audio");
    let played = audio.out.played.iter().map(|p| p.1.clone());
    played.filter(|p| p.ends_with(".fuz")).collect()
}

fn times(r: &Headless, voice: &str) -> usize {
    voices(r).iter().filter(|p| *p == voice).count()
}

fn subtitle(r: &mut Headless) -> Option<String> {
    let hud = r.session.ui_mut().and_then(|u| u.hud()).expect("hud");
    hud.shown_subtitle().map(str::to_owned)
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn a_hello_with_nothing_to_discuss_leaves_the_player_free() {
    let Ok(data) = std::env::var("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let cell =
        sky_game::setup::load_cell(&data, None, None, "RiftenRaggedFlagon").expect("the tavern");
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(|_| FakeAudio::default()));
    config.ui.data_dir = data;
    config.lod = false;
    let mut r = Headless {
        session: Session::interior(cell, config),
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
    r.until("the menus", 60, |s, _| s.talk_to(VEX));
    wait(&mut r, &Input::default(), 5);
    assert!(!r.session.menu_open(), "no menu");
    assert_eq!(r.session.runtime().and_then(|r| r.dialogue_with()), None);
    let hers = voices(&r).pop().expect("her voice");
    // No other line of hers over it (an approach hello).
    let folder = &hers[..hers.rfind('/').expect("a folder")];
    let own = voices(&r).iter().filter(|p| p.starts_with(folder)).count();
    assert_eq!(own, 1, "{:?}", voices(&r));
    let said = subtitle(&mut r).expect("a subtitle");
    assert!(said.starts_with("Vex: "), "{said}");

    // Activated again while it speaks: nothing.
    assert!(r.session.talk_to(VEX));
    wait(&mut r, &Input::default(), 5);
    assert_eq!(times(&r, &hers), 1);

    // The player walks and looks about.
    let from = r.session.camera().position;
    let yaw = r.session.camera().yaw;
    r.step(&Input {
        pointer: vec![Pointer::Motion { dx: 200.0, dy: 0.0 }],
        ..Input::default()
    });
    assert!((r.session.camera().yaw - yaw).abs() > 0.01, "look");
    r.step(&Input::press(KeyCode::KeyS));
    wait(&mut r, &Input::default(), 30);
    r.step(&Input::release(KeyCode::KeyS));
    let at = r.session.camera().position;
    assert!(at.distance(from) > 20.0, "moved from {from} to {at}");

    // A save is taken under the line, and loading it leaves none.
    r.step(&Input::press(KeyCode::F5));
    let save = r.save_path();
    r.until("the quicksave", 60, |_, _| save.exists());
    wait(&mut r, &Input::release(KeyCode::F5), 30);
    assert!(subtitle(&mut r).is_some(), "still speaking");
    let rt = r.session.runtime_mut().expect("runtime");
    let saved = rt.global(MARK);
    rt.set_global(MARK, 12_345.0);
    r.step(&Input::press(KeyCode::F9));
    r.step(&Input::release(KeyCode::F9));
    r.until("the save back", 120, |s, _| {
        s.runtime_mut().is_some_and(|rt| rt.global(MARK) == saved) && s.stands()
    });
    wait(&mut r, &Input::default(), 5);
    // Not the line left behind: she may have greeted anew, with another.
    assert!(!r.session.menu_open());

    // An arrest asked for while she says one has its dialogue.
    assert!(r.session.talk_to(VEX));
    wait(&mut r, &Input::default(), 5);
    assert!(!r.session.menu_open(), "no menu");
    let rt = r.session.runtime_mut().expect("runtime");
    rt.set_arresting(Some(VEX));
    assert!(r.session.talk_to(VEX));
    wait(&mut r, &Input::default(), 5);
    assert!(r.session.menu_open(), "the arrest's menu");
}
