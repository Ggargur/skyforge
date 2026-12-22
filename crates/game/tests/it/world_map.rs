//! The world map in a session, on the game's data.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::exterior::open_worldspace;
use sky_game::keys::KeyAction;
use sky_game::session::{Input, Pointer, PointerButton, Session, SessionConfig};
use sky_game::setup::load_cell;
use sky_game::sink::RecordingScene;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_records::world::MAP_MARKER_VISIBLE;
use sky_runtime::form_handle;
use sky_ui::{UiAssets, UiLayer, UiOptions};
use sky_vfs::Vfs;
use winit::keyboard::KeyCode;

use crate::common::Headless;

const RIVERWOOD: u32 = 0x162A4;

fn tap(r: &mut Headless, code: KeyCode) {
    r.step(&Input::press(code));
    r.step(&Input::release(code));
}

const SIZE: (u32, u32) = (1280, 720);

fn data() -> PathBuf {
    PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"))
}

fn config(saves: &Path) -> SessionConfig<FakeAudio> {
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = saves.to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(|_| FakeAudio::default()));
    config.ui.on = false;
    config.lod = false;
    config
}

/// The game's menus on `r`, once its scripts are up.
fn give_menus(r: &mut Headless) {
    r.until("the start", 120, |s, _| s.runtime().is_some());
    let vfs = Vfs::builder()
        .archive(data().join("Skyrim - Interface.bsa"))
        .build()
        .expect("vfs");
    let assets = UiAssets::from_vfs(Arc::new(vfs));
    r.session
        .set_ui(UiLayer::new(assets, None, SIZE, UiOptions::default()));
}

/// A session standing in Whiterun.
fn whiterun() -> Headless {
    let setup =
        open_worldspace(&data(), None, None, "WhiterunWorld", (4, -2)).expect("WhiterunWorld");
    let saves = tempfile::tempdir().expect("temp dir");
    let mut r = Headless {
        session: Session::exterior(setup, config(saves.path())),
        scene: RecordingScene::default(),
        dir: saves,
    };
    give_menus(&mut r);
    r.until("the ground", 120, |s, _| s.stands());
    r
}

fn discover(r: &mut Headless, marker: GlobalFormId) {
    let rt = r.session.runtime_mut().expect("runtime");
    let flags = rt.map_marker(marker).expect("a marker");
    rt.discover_map_marker(marker, flags);
}

fn pointer(r: &mut Headless, p: Pointer) {
    r.step(&Input {
        pointer: vec![p],
        ..Input::default()
    });
}

fn button(r: &mut Headless, button: PointerButton, pressed: bool) {
    pointer(r, Pointer::Button { button, pressed });
}

/// Where `marker` is once the map has placed it.
fn placed(r: &mut Headless, marker: GlobalFormId) -> [f32; 2] {
    r.until("the markers", 60, |s, _| {
        s.map_marker_on_screen(marker).is_some()
    });
    r.step(&Input::default());
    r.session.map_marker_on_screen(marker).expect("placed")
}

/// Zooms out until `marker` is on screen, and clicks it.
fn click(r: &mut Headless, marker: GlobalFormId) {
    placed(r, marker);
    pointer(r, Pointer::Wheel { notches: -10.0 });
    let at = placed(r, marker);
    assert!(at.iter().all(|v| (0.0..=1.0).contains(v)), "{at:?}");
    let (x, y) = (
        f64::from(at[0] * SIZE.0 as f32),
        f64::from(at[1] * SIZE.1 as f32),
    );
    pointer(r, Pointer::Cursor { x, y });
    r.step(&Input::default());
    button(r, PointerButton::Left, true);
    button(r, PointerButton::Left, false);
    r.step(&Input::default());
}

/// The message box's text, if one is up.
fn asked(r: &mut Headless) -> Option<String> {
    let ui = r.session.ui_mut()?;
    let open = ui.message_open();
    let text = ui.message_box()?.current()?.text.clone();
    open.then_some(text)
}

fn wait(r: &mut Headless, frames: u32) {
    for _ in 0..frames {
        r.step(&Input::default());
    }
}

/// The tween menu's Map entry: Tab, down, Enter.
fn map_from_tween_menu(r: &mut Headless) {
    tap(r, KeyCode::Tab);
    for code in [KeyCode::ArrowDown, KeyCode::Enter] {
        wait(r, 20);
        tap(r, code);
    }
}

/// M in Whiterun shows Tamriel's map with Riverwood on it, again and
/// again; the tween menu's Map entry opens it too, and a load takes it
/// down.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_map_in_whiterun_shows_riverwood() {
    let mut r = whiterun();
    let riverwood = GlobalFormId::new(0, RIVERWOOD);
    discover(&mut r, riverwood);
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

    map_from_tween_menu(&mut r);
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

/// A click on Riverwood asks; no leaves the player where they are, yes
/// takes them there, with every menu closed.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_click_on_riverwood_asks_and_yes_travels_there() {
    let mut r = whiterun();
    let riverwood = GlobalFormId::new(0, RIVERWOOD);
    discover(&mut r, riverwood);
    map_from_tween_menu(&mut r);
    let home = r.session.camera().position;
    let days = r.session.game_days();
    click(&mut r, riverwood);
    let question = asked(&mut r).expect("asked");
    assert_eq!(question, "Fast travel to Riverwood?");
    // Escape is the last button: No.
    tap(&mut r, KeyCode::Escape);
    wait(&mut r, 5);
    assert_eq!(asked(&mut r), None);
    assert!(r.session.map_marker_on_screen(riverwood).is_some());
    assert_eq!(r.session.fast_travels().0, 0);
    assert_eq!(r.session.camera().position, home);

    click(&mut r, riverwood);
    assert!(asked(&mut r).is_some());
    tap(&mut r, KeyCode::Enter);
    r.until("the arrival", 120, |s, _| {
        s.fast_travels().0 == 1 && s.stands()
    });
    wait(&mut r, 5);
    assert!(!r.session.world_paused(), "no menu is left open");
    assert!(!r.session.menu_open());
    assert_eq!(r.session.map_marker_on_screen(riverwood), None);
    assert!(r.session.game_days() > days);
    let there = r.session.runtime().and_then(|rt| rt.placement(riverwood));
    let there = there.expect("the marker's place").position;
    let at = r.session.camera().position;
    assert!(
        at.truncate().distance(glam::Vec3::from(there).truncate()) < 4096.0,
        "{at}"
    );
}

/// An unfound marker says so, with no question.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_unfound_marker_is_not_asked_about() {
    let mut r = whiterun();
    let riverwood = GlobalFormId::new(0, RIVERWOOD);
    let rt = r.session.runtime_mut().expect("runtime");
    // `AddToMap(false)`: seen on the map, not to be travelled to.
    let marker = ObjRef::new(form_handle(riverwood), "ObjectReference");
    rt.vm_mut()
        .call_method(marker, "AddToMap", vec![Value::Bool(false)]);
    r.until("the script's call", 10, |s, _| {
        s.runtime()
            .and_then(|rt| rt.map_marker(riverwood))
            .is_some_and(|f| f & MAP_MARKER_VISIBLE != 0)
    });
    tap(&mut r, KeyCode::KeyM);
    click(&mut r, riverwood);
    let said = asked(&mut r).expect("told");
    assert!(said.contains("not discovered"), "{said}");
    tap(&mut r, KeyCode::Enter);
    wait(&mut r, 5);
    assert_eq!(asked(&mut r), None);
    assert!(r.session.map_marker_on_screen(riverwood).is_some());
    assert_eq!(r.session.fast_travels().0, 0);
}

/// The wheel zooms, the right button turns, and a lost focus lets go of
/// it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_wheel_zooms_and_the_right_button_turns_until_the_focus_is_lost() {
    let mut r = whiterun();
    let riverwood = GlobalFormId::new(0, RIVERWOOD);
    discover(&mut r, riverwood);
    tap(&mut r, KeyCode::KeyM);
    let first = placed(&mut r, riverwood);
    pointer(&mut r, Pointer::Wheel { notches: -2.0 });
    let zoomed = placed(&mut r, riverwood);
    assert_ne!(zoomed, first);
    let motion = Pointer::Motion { dx: 40.0, dy: 0.0 };
    pointer(&mut r, motion);
    assert_eq!(placed(&mut r, riverwood), zoomed, "no button held");
    button(&mut r, PointerButton::Right, true);
    pointer(&mut r, motion);
    let turned = placed(&mut r, riverwood);
    assert_ne!(turned, zoomed);
    pointer(&mut r, Pointer::FocusLost);
    pointer(&mut r, motion);
    assert_eq!(placed(&mut r, riverwood), turned);
}

/// Indoors the map shows the world outside, and a trip is refused.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn indoors_the_map_opens_and_refuses_the_trip() {
    let mare = load_cell(&data(), None, None, "WhiterunBanneredMare").expect("the Mare");
    let saves = tempfile::tempdir().expect("temp dir");
    let mut r = Headless {
        session: Session::interior(mare, config(saves.path())),
        scene: RecordingScene::default(),
        dir: saves,
    };
    give_menus(&mut r);
    let riverwood = GlobalFormId::new(0, RIVERWOOD);
    discover(&mut r, riverwood);
    tap(&mut r, KeyCode::KeyM);
    click(&mut r, riverwood);
    let said = asked(&mut r).expect("told");
    assert!(said.contains("from this location"), "{said}");
    tap(&mut r, KeyCode::Enter);
    wait(&mut r, 5);
    assert!(r.session.map_marker_on_screen(riverwood).is_some());
    assert_eq!(r.session.fast_travels().0, 0);
}
