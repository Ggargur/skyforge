//! The world map in a session, on the game's data.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::exterior::open_worldspace;
use sky_game::keys::KeyAction;
use sky_game::session::{Input, Session, SessionConfig};
use sky_game::sink::RecordingScene;
use sky_ui::{UiAssets, UiLayer, UiOptions};
use sky_vfs::Vfs;
use winit::keyboard::KeyCode;

use crate::common::Headless;

fn tap(r: &mut Headless, code: KeyCode) {
    r.step(&Input::press(code));
    r.step(&Input::release(code));
}

/// M in Whiterun shows Tamriel's map with Riverwood on it, again and
/// again; the tween menu's Map entry opens it too, and a load takes it
/// down.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_map_in_whiterun_shows_riverwood() {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let setup = open_worldspace(Path::new(&dir), None, None, "WhiterunWorld", (4, -2))
        .expect("WhiterunWorld");
    let saves = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = saves.path().to_path_buf();
    config.saves.autosave = false;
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
    let vfs = Vfs::builder()
        .archive(dir.join("Skyrim - Interface.bsa"))
        .build()
        .expect("vfs");
    let assets = UiAssets::from_vfs(Arc::new(vfs));
    let size = (1280, 720);
    r.session
        .set_ui(UiLayer::new(assets, None, size, UiOptions::default()));

    let riverwood = sky_loadorder::GlobalFormId::new(0, 0x162A4);
    let rt = r.session.runtime_mut().expect("runtime");
    let flags = rt.map_marker(riverwood).expect("a marker");
    rt.discover_map_marker(riverwood, flags);
    let shown = |r: &mut Headless| {
        r.until("the markers", 60, |s, _| {
            s.map_marker_on_screen(riverwood).is_some()
        });
        assert!(r.session.world_paused());
    };
    for round in 0..3 {
        tap(&mut r, KeyCode::KeyM);
        shown(&mut r);
        tap(&mut r, KeyCode::KeyM);
        assert!(!r.session.world_paused(), "round {round}: closed");
    }

    // The tween menu's entry: Tab, down, Enter.
    tap(&mut r, KeyCode::Tab);
    for code in [KeyCode::ArrowDown, KeyCode::Enter] {
        for _ in 0..20 {
            r.step(&Input::default());
        }
        tap(&mut r, code);
    }
    shown(&mut r);
    tap(&mut r, KeyCode::Escape);
    for _ in 0..5 {
        r.step(&Input::default());
    }
    // Back in the tween menu.
    assert!(r.session.world_paused());
    tap(&mut r, KeyCode::Tab);
    r.until("the tween menu to close", 30, |s, _| !s.world_paused());

    let act = |r: &mut Headless, action| {
        r.step(&Input {
            actions: vec![action],
            ..Input::default()
        });
    };
    act(&mut r, KeyAction::QuickSave);
    let path = r.save_path();
    r.until("the save", 30, |_, _| path.exists());
    tap(&mut r, KeyCode::KeyM);
    shown(&mut r);
    act(&mut r, KeyAction::QuickLoad);
    r.until("the load", 60, |s, _| {
        s.map_marker_on_screen(riverwood).is_none() && !s.world_paused()
    });
}
