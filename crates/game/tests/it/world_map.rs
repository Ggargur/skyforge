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
use sky_ui::{QUEST_DOOR_ICON, QUEST_ICON, UiAssets, UiLayer, UiOptions};
use sky_vfs::Vfs;
use winit::keyboard::KeyCode;

use crate::common::Headless;

const RIVERWOOD: u32 = 0x162A4;
/// "Before the Storm" and its objective "Talk to the Jarl of Whiterun".
const MQ102: GlobalFormId = GlobalFormId(0x4E50D);
const JARL: u16 = 30;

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

/// Starts "Before the Storm" at its Jarl objective, tracked or not.
fn seek_the_jarl(r: &mut Headless, tracked: bool) {
    let rt = r.session.runtime_mut().expect("runtime");
    rt.start_quest(MQ102);
    let quest = ObjRef::new(form_handle(MQ102), "Quest");
    let args = vec![Value::Int(JARL.into()), Value::Bool(true)];
    rt.vm_mut()
        .call_method(quest, "SetObjectiveDisplayed", args);
    r.until("the Jarl's alias", 120, |s, _| {
        !s.runtime_mut()
            .expect("runtime")
            .objective_targets(MQ102, JARL)
            .is_empty()
    });
    if tracked {
        let rt = r.session.runtime_mut().expect("runtime");
        assert!(rt.set_quest_active(MQ102, true));
    }
}

/// The map's quest markers once it has them: each one's icon and whether
/// it is on the screen.
fn quest_markers(r: &mut Headless) -> Vec<(u8, bool)> {
    r.until("the quest markers", 120, |s, _| {
        !s.map_quest_markers().is_empty()
    });
    let marked = r.session.map_quest_markers();
    marked
        .iter()
        .map(|(of, icon, at)| {
            assert!(of.contains(&(MQ102, JARL)), "{of:?}");
            let on = at.is_some_and(|a| a.iter().all(|v| (0.0..=1.0).contains(v)));
            (*icon, on)
        })
        .collect()
}

/// A tracked target indoors is marked at the way to it, one outdoors at
/// its place; an untracked quest's is not marked.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_map_marks_a_target_indoors_at_its_door_and_outdoors_at_its_place() {
    let mut r = whiterun();
    seek_the_jarl(&mut r, false);
    tap(&mut r, KeyCode::KeyM);
    r.until("the map", 60, |s, _| s.world_paused());
    wait(&mut r, 30);
    assert!(r.session.map_quest_markers().is_empty(), "not tracked");
    tap(&mut r, KeyCode::KeyM);
    wait(&mut r, 5);

    let rt = r.session.runtime_mut().expect("runtime");
    assert!(rt.set_quest_active(MQ102, true));
    tap(&mut r, KeyCode::KeyM);
    let marked = quest_markers(&mut r);
    assert_eq!(marked.len(), 1);
    assert_eq!(marked[0].0, QUEST_DOOR_ICON, "Whiterun's gate");
    tap(&mut r, KeyCode::KeyM);
    wait(&mut r, 5);

    // The Jarl goes to Riverwood's marker.
    let rt = r.session.runtime_mut().expect("runtime");
    let jarl = rt.objective_targets(MQ102, JARL)[0].reference;
    let jarl = ObjRef::new(form_handle(jarl), "ObjectReference");
    let riverwood = GlobalFormId::new(0, RIVERWOOD);
    let to = ObjRef::new(form_handle(riverwood), "ObjectReference");
    let args = vec![
        Value::Object(to),
        Value::Float(0.0),
        Value::Float(0.0),
        Value::Float(0.0),
        Value::Bool(false),
    ];
    rt.vm_mut().call_method(jarl, "MoveTo", args);
    wait(&mut r, 30);
    discover(&mut r, riverwood);
    tap(&mut r, KeyCode::KeyM);
    let marked = quest_markers(&mut r);
    assert_eq!(marked.len(), 1);
    assert_eq!(marked[0].0, QUEST_ICON);
    // Pointing there names the quest; a click is for the marker under it.
    click(&mut r, riverwood);
    let menu = r.session.ui_mut().and_then(|u| u.map()).expect("map");
    let text = |path: &str| {
        let path = format!("_root.WorldMap.MarkerDescriptionObj.{path}.text");
        format!("{:?}", menu.menu_mut().get(&path))
    };
    let mut text = text;
    assert!(
        text("Title").contains("Before the Storm"),
        "{}",
        text("Title")
    );
    let line = text("DescriptionList.0.Value");
    assert!(line.contains("Talk to the Jarl"), "{line}");
    assert_eq!(asked(&mut r).as_deref(), Some("Fast travel to Riverwood?"));
}

/// The journal's "Show on Map" opens the map on the target of a quest not
/// even tracked; the map's journal button opens the journal over it, and
/// closing that goes back to the map.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn show_on_map_from_the_journal_and_the_journal_from_the_map() {
    let mut r = whiterun();
    seek_the_jarl(&mut r, false);
    tap(&mut r, KeyCode::KeyJ);
    assert!(r.session.journal_open());
    wait(&mut r, 30);
    // The movie's key for it.
    tap(&mut r, KeyCode::KeyM);
    r.until("the journal to close", 30, |s, _| !s.journal_open());
    let marked = quest_markers(&mut r);
    assert_eq!(marked, [(QUEST_DOOR_ICON, true)]);
    let at = r.session.map_quest_markers()[0].2.expect("on screen");
    assert!((at[0] - 0.5).abs() < 0.1, "the map is on it: {at:?}");

    // The bar's button, as the movie's click on it.
    let menu = r.session.ui_mut().and_then(|u| u.map()).expect("map");
    menu.menu_mut()
        .invoke("_root.WorldMap.OnJournalButtonClick", &[]);
    r.until("the journal", 30, |s, _| s.journal_open());
    wait(&mut r, 20);
    tap(&mut r, KeyCode::KeyJ);
    r.until("the journal to close", 30, |s, _| !s.journal_open());
    assert!(r.session.world_paused(), "back on the map");
    assert_eq!(quest_markers(&mut r).len(), 1);
    // The bar's key for it.
    tap(&mut r, KeyCode::KeyJ);
    r.until("the journal", 30, |s, _| s.journal_open());
    tap(&mut r, KeyCode::KeyJ);
    r.until("the journal to close", 30, |s, _| !s.journal_open());
    wait(&mut r, 5);
    tap(&mut r, KeyCode::KeyM);
    wait(&mut r, 5);
    assert!(!r.session.world_paused());
}

/// A load drops the ways to quest targets found before it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_load_drops_the_ways_to_the_targets() {
    let mut r = whiterun();
    let act = |r: &mut Headless, action| {
        r.step(&Input {
            actions: vec![action],
            ..Input::default()
        });
    };
    act(&mut r, KeyAction::QuickSave);
    let path = r.save_path();
    r.until("the save", 30, |_, _| path.exists());
    seek_the_jarl(&mut r, true);
    r.until("the way", 60, |s, _| s.quest_ways_known() == 1);
    act(&mut r, KeyAction::QuickLoad);
    // The save is from before the quest: nothing is looked for again.
    r.until("the load", 60, |s, _| s.quest_ways_known() == 0);
}

/// A "Show on Map" where no map opens is over: the next map, opened
/// somewhere else by its key, is on the player and marks no untracked
/// quest.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_refused_show_on_map_is_not_kept_for_the_next_map() {
    // A cell with no door to the outside.
    let hall = load_cell(&data(), None, None, "QASmoke").expect("QASmoke");
    let saves = tempfile::tempdir().expect("temp dir");
    let mut r = Headless {
        session: Session::interior(hall, config(saves.path())),
        scene: RecordingScene::default(),
        dir: saves,
    };
    give_menus(&mut r);
    seek_the_jarl(&mut r, false);
    tap(&mut r, KeyCode::KeyJ);
    wait(&mut r, 30);
    tap(&mut r, KeyCode::KeyM);
    r.until("the journal to close", 30, |s, _| !s.journal_open());
    wait(&mut r, 5);
    assert!(!r.session.world_paused(), "no map from here");

    let riverwood = GlobalFormId::new(0, RIVERWOOD);
    let to = ObjRef::new(form_handle(riverwood), "ObjectReference");
    let rt = r.session.runtime_mut().expect("runtime");
    let player = ObjRef::new(form_handle(rt.player()), "ObjectReference");
    let mut args = vec![Value::Object(to)];
    args.extend([Value::Float(0.0), Value::Float(0.0), Value::Float(0.0)]);
    args.push(Value::Bool(false));
    rt.vm_mut().call_method(player, "MoveTo", args);
    let from = r.session.space();
    r.until("Riverwood", 120, |s, _| s.space() != from && s.stands());
    discover(&mut r, riverwood);
    tap(&mut r, KeyCode::KeyM);
    placed(&mut r, riverwood);
    assert!(r.session.map_quest_markers().is_empty());
}
