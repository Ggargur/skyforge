//! The main menu ([`sky_game::main_menu`]) with the game's `startmenu.swf`
//! and data, headless, and the sessions it starts. Needs SKYRIM_DATA.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::exterior::open_worldspace_from;
use sky_game::load::Sources;
use sky_game::main_menu::{Choice, MainMenuScreen, mount, open};
use sky_game::session::{Input, Key, Pointer, Session, SessionConfig, UiConfig};
use sky_game::sink::{NoRender, RecordingScene};
use sky_ui::{SaveRow, UiKey, UiLayer, Value};
use sky_world::World;
use winit::keyboard::KeyCode;

const DT: f32 = 1.0 / 30.0;

fn sources() -> Sources {
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    Sources::from_data(&data, None, None).expect("sources")
}

fn ui_config() -> UiConfig {
    UiConfig {
        data_dir: sources().data,
        ..UiConfig::default()
    }
}

fn screen(dir: &Path) -> MainMenuScreen<FakeAudio> {
    let audio: sky_game::session::AudioStart<FakeAudio> = Box::new(|_| FakeAudio::default());
    let mut s = open(
        mount(&sources()).expect("mount"),
        &ui_config(),
        dir.to_path_buf(),
        None,
        Some(audio),
    )
    .expect("menu");
    let end = Instant::now() + Duration::from_secs(60);
    while !s.listed() {
        assert!(Instant::now() < end, "the saves are not listed");
        std::thread::sleep(Duration::from_millis(2));
        s.step(DT, &Input::default(), None);
    }
    steps(&mut s, None, 90);
    s
}

/// Steps the screen, to its first choice.
fn steps(
    s: &mut MainMenuScreen<FakeAudio>,
    world: Option<&Arc<World<'static>>>,
    frames: u32,
) -> Option<Choice> {
    (0..frames).find_map(|_| s.step(DT, &Input::default(), world))
}

fn tap(s: &mut MainMenuScreen<FakeAudio>, key: UiKey) {
    s.ui_mut().key(key, true);
    s.ui_mut().key(key, false);
    steps(s, None, 30);
}

fn entries(s: &mut MainMenuScreen<FakeAudio>) -> Vec<(String, bool)> {
    s.ui_mut().main_menu().expect("menu").entries()
}

/// The choice, once the workers are done.
fn choice(s: &mut MainMenuScreen<FakeAudio>, world: &Arc<World<'static>>) -> Option<Choice> {
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        if let Some(c) = steps(s, Some(world), 30) {
            return Some(c);
        }
        if !s.waiting() || Instant::now() > end {
            return None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn session(dir: &Path) -> (Session<FakeAudio>, RecordingScene) {
    let setup = open_worldspace_from(&sources(), "Tamriel", (0, 0)).expect("world");
    let mut config = SessionConfig::<FakeAudio> {
        scripts: Some(GameLog::new(None).expect("log")),
        ui: UiConfig {
            on: false,
            ..ui_config()
        },
        lod: false,
        ..SessionConfig::default()
    };
    config.saves.dir = dir.to_path_buf();
    config.saves.autosave = false;
    (Session::exterior(setup, config), RecordingScene::default())
}

fn until(
    s: &mut (Session<FakeAudio>, RecordingScene),
    what: &str,
    mut done: impl FnMut(&mut Session<FakeAudio>) -> bool,
) {
    let end = Instant::now() + Duration::from_secs(120);
    loop {
        s.0.step(DT, &Input::default(), &mut s.1, &mut NoRender);
        if done(&mut s.0) {
            return;
        }
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
#[ignore = "needs the game (SKYRIM_DATA)"]
fn without_a_save_neither_continue_nor_load_is_offered_and_new_waits_for_the_world() {
    let dir = tempfile::tempdir().expect("dir");
    let mut s = screen(dir.path());
    let list = entries(&mut s);
    let texts: Vec<&str> = list.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(texts, ["$NEW", "$LOAD", "$QUIT"], "{list:?}");
    assert_eq!(
        list.iter().map(|e| e.1).collect::<Vec<_>>(),
        [false, true, false]
    );
    tap(&mut s, UiKey::Enter);
    assert!(s.waiting(), "New waits: the world is not read");
    let world = session(dir.path()).0.world().clone();
    assert_eq!(choice(&mut s, &world), Some(Choice::New));
}

#[test]
#[ignore = "needs the game (SKYRIM_DATA)"]
fn a_save_is_loaded_again_after_going_back_to_the_menu() {
    let dir = tempfile::tempdir().expect("dir");
    let mut first = session(dir.path());
    until(&mut first, "the scripts", |s| s.runtime().is_some());
    let world = first.0.world().clone();
    first
        .0
        .step(DT, &Input::press(KeyCode::F5), &mut first.1, &mut NoRender);
    let saved = first.0.camera().position;
    first.0.ask_main_menu();
    let path = sky_game::saves::quicksave_path(dir.path());
    until(&mut first, "the menu", |s| {
        s.step(
            DT,
            &Input::default(),
            &mut RecordingScene::default(),
            &mut NoRender,
        )
        .main_menu
    });
    assert!(path.exists(), "the game is left only once it is written");
    drop(first);

    let mut loaded = Vec::new();
    // Continue, then Load: the same save, over a fresh session each time.
    for keys in [
        vec![UiKey::Enter],
        vec![UiKey::Down, UiKey::Down, UiKey::Enter],
    ] {
        let mut s = screen(dir.path());
        assert_eq!(entries(&mut s)[0], ("$CONTINUE".to_owned(), false));
        let load = keys.len() > 1;
        for k in keys {
            tap(&mut s, k);
        }
        if load {
            // The save in the list, then "Load this game?".
            tap(&mut s, UiKey::Enter);
            tap(&mut s, UiKey::Enter);
        }
        assert_eq!(choice(&mut s, &world), Some(Choice::Load(path.clone())));
        let mut game = session(dir.path());
        game.0.load_when_ready(path.clone());
        until(&mut game, "the load", |s| !s.menu_load_pending());
        loaded.push((game.0.camera().position, game.0.camera().yaw));
    }
    assert_eq!(loaded[0], loaded[1]);
    assert!(
        (loaded[0].0 - saved).truncate().length() < 1.0,
        "{loaded:?} {saved}"
    );
}

#[test]
#[ignore = "needs the game (SKYRIM_DATA)"]
fn the_card_in_the_load_list_shows_the_saves_picture() {
    let dir = tempfile::tempdir().expect("dir");
    let mut game = session(dir.path());
    until(&mut game, "the scripts", |s| s.runtime().is_some());
    let path = sky_game::saves::quicksave_path(dir.path());
    let mut shutters = Vec::new();
    let mut input = Input::press(KeyCode::F5);
    until(&mut game, "the save", |s| {
        let view = s.step(DT, &input, &mut RecordingScene::default(), &mut NoRender);
        input = Input::default();
        shutters.extend(view.shutters);
        !shutters.is_empty()
    });
    let (w, h) = sky_game::saves::PICTURE_SIZE;
    for s in &shutters {
        s.take(vec![90; (w * h * 3) as usize]);
    }
    until(&mut game, "the file", |_| path.exists());

    let mut s = screen(dir.path());
    // Load, then the list with its first save selected.
    for k in [UiKey::Down, UiKey::Down, UiKey::Enter] {
        tap(&mut s, k);
    }
    let picture =
        "_root.MenuHolder.Menu_mc.SaveLoadListHolder.ScreenshotHolder.ScreenshotRect._width";
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        steps(&mut s, None, 1);
        let width = s
            .ui_mut()
            .main_menu()
            .expect("menu")
            .menu_mut()
            .get(picture);
        if matches!(width, Value::Number(w) if w > 1.0) {
            break;
        }
        assert!(Instant::now() < end, "no picture: {width:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
#[ignore = "needs the game (SKYRIM_DATA)"]
fn a_save_that_cannot_be_read_says_so_and_the_menu_stays() {
    let dir = tempfile::tempdir().expect("dir");
    std::fs::write(dir.path().join("save-1.skysave"), b"broken").expect("write");
    let mut s = screen(dir.path());
    let world = session(dir.path()).0.world().clone();
    tap(&mut s, UiKey::Enter);
    assert_eq!(choice(&mut s, &world), None);
    assert!(s.ui_mut().message_open(), "said in a message box");
    tap(&mut s, UiKey::Enter);
    assert!(!s.ui_mut().message_open());
    // The list is still there to choose from.
    tap(&mut s, UiKey::Down);
    tap(&mut s, UiKey::Enter);
    assert_eq!(choice(&mut s, &world), Some(Choice::New));
}

#[test]
#[ignore = "needs the game (SKYRIM_DATA)"]
fn the_keys_still_work_after_a_question_is_declined_and_a_held_one_answers_nothing() {
    let dir = tempfile::tempdir().expect("dir");
    let mut s = screen(dir.path());
    // A key held since the game was left: only its repeats come.
    let mut held = Input::press(KeyCode::Enter);
    held.keys[0].repeat = true;
    for _ in 0..30 {
        s.step(DT, &held, None);
    }
    assert!(!s.waiting(), "a repeat chose an entry");
    // Quit, and no to its question; then up to New.
    tap(&mut s, UiKey::Down);
    tap(&mut s, UiKey::Down);
    tap(&mut s, UiKey::Enter);
    tap(&mut s, UiKey::Escape);
    tap(&mut s, UiKey::Up);
    tap(&mut s, UiKey::Up);
    tap(&mut s, UiKey::Enter);
    assert!(s.waiting(), "New is chosen");
}

/// The wheel through the screen's own input: the list of saves takes it,
/// and none of it while a message box is over the menu.
#[test]
#[ignore = "needs the game (SKYRIM_DATA)"]
fn the_wheel_scrolls_the_list_of_saves() {
    const LIST: &str = "_root.MenuHolder.Menu_mc.SaveLoadListHolder.List_mc";
    let dir = tempfile::tempdir().expect("dir");
    let mut s = screen(dir.path());
    s.ui_mut().main_menu().expect("menu").show(true);
    steps(&mut s, None, 30);
    // Continue, New, Load.
    for key in [UiKey::Down, UiKey::Down, UiKey::Enter] {
        tap(&mut s, key);
    }
    let rows: Vec<SaveRow> = (0..60)
        .map(|n| SaveRow {
            text: format!("save {n}"),
            ..Default::default()
        })
        .collect();
    let menu = s.ui_mut().main_menu().expect("menu");
    menu.set_saves(&rows);
    steps(&mut s, None, 30);
    let menu = s.ui_mut().main_menu().expect("menu").menu_mut();
    let (x, y) = menu.clip_center(LIST).expect("list");
    let at = |s: &mut MainMenuScreen<FakeAudio>| {
        let menu = s.ui_mut().main_menu().expect("menu").menu_mut();
        match menu.get(&format!("{LIST}.scrollPosition")) {
            Value::Number(n) => n,
            v => panic!("not a number: {v:?}"),
        }
    };
    let point = |s: &mut MainMenuScreen<FakeAudio>, p: Pointer| {
        let pointer = vec![p];
        s.step(
            DT,
            &Input {
                pointer,
                ..Input::default()
            },
            None,
        );
        steps(s, None, 20);
    };
    point(&mut s, Pointer::Cursor { x, y });
    let start = at(&mut s);
    point(&mut s, Pointer::Wheel { notches: -3.0 });
    assert_eq!(at(&mut s) - start, 3.0);
    point(&mut s, Pointer::Wheel { notches: 1.0 });
    assert_eq!(at(&mut s) - start, 2.0);
    s.ui_mut().message("A question", &["Ok"]);
    steps(&mut s, None, 30);
    point(&mut s, Pointer::Wheel { notches: -3.0 });
    assert_eq!(at(&mut s) - start, 2.0);
}

/// The game's `loadingmenu.swf` through [`UiLayer`]: it takes the tip and
/// the level, and the other menus load behind it one at a time.
#[test]
#[ignore = "needs the game (SKYRIM_DATA)"]
fn the_loading_screen_shows_its_tip_while_the_other_menus_load() {
    let (vfs, _) = mount(&sources()).expect("mount");
    let assets = sky_ui::UiAssets::from_vfs(vfs);
    let mut ui = UiLayer::stepped(assets, None, (1280, 720), Default::default());
    let screen = ui.loading().expect("the movie loads");
    screen.open();
    screen.set("Alchemists can be found in most cities.", Some((5, 0.5)));
    screen.update(Duration::from_secs(1));
    assert_eq!(
        screen.shown_text(),
        "Alchemists can be found in most cities."
    );
    let mut steps = 1;
    while !ui.load_next() {
        steps += 1;
    }
    assert!(ui.complete() && ui.loading_open() && ui.hud().is_some());
    assert!(steps > 10, "{steps}");
    ui.loading().expect("menu").close();
    assert!(!ui.loading_open());
}

/// A new game over the game's data: the screen comes while it waits, with a
/// tip once the scripts are up.
#[test]
#[ignore = "needs the game (SKYRIM_DATA)"]
fn a_long_wait_over_the_game_has_a_tip_of_its_records() {
    let dir = tempfile::tempdir().expect("dir");
    let mut game = session(dir.path());
    let (vfs, _) = mount(&sources()).expect("mount");
    let assets = sky_ui::UiAssets::from_vfs(vfs);
    let ui = UiLayer::stepped(assets, None, (1280, 720), Default::default());
    game.0.set_ui(ui);
    until(&mut game, "the tip", |s| {
        s.loading_tip().is_some_and(|t| !t.is_empty())
    });
    assert!(game.0.loading_screen_up());
    let world = game.0.world().clone();
    let (vfs, _) = mount(&sources()).expect("mount");
    let names = sky_game::names::Names::load(&world, &vfs, "english").0;
    let screens = sky_runtime::load_screens::load_screens(&world);
    let without: Vec<_> = screens
        .iter()
        .filter(|s| names.loading_tip(&world, s.id).is_none())
        .collect();
    assert!(screens.len() > 300 && without.is_empty(), "{without:?}");
    let tip = game.0.loading_tip().expect("tip").to_owned();
    let ui = game.0.ui_mut().expect("ui");
    assert_eq!(ui.loading().expect("menu").shown_text(), tip);
}

/// A fast travel within the worldspace moves the camera at once: the
/// picture is black until the ground there is loaded.
#[test]
#[ignore = "needs the game (SKYRIM_DATA)"]
fn a_far_arrival_is_black_until_its_ground_is_there() {
    let dir = tempfile::tempdir().expect("dir");
    let mut game = session(dir.path());
    until(&mut game, "the scripts", |s| s.runtime().is_some());
    let from = game.0.camera().position;
    // A map marker far from where the session starts.
    game.0
        .fast_travel_when_ready(sky_loadorder::GlobalFormId(0x000F_5EB1));
    let end = Instant::now() + Duration::from_secs(120);
    let mut black = false;
    loop {
        let view = game
            .0
            .step(DT, &Input::default(), &mut game.1, &mut NoRender);
        if black && view.fade == 0.0 {
            break;
        }
        black |= view.fade >= 1.0;
        assert!(Instant::now() < end, "no far arrival, black: {black}");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!((game.0.camera().position - from).truncate().length() > 20_000.0);
    assert_eq!(game.0.fast_travels().0, 1);
}

/// The console opens over the main menu, where only `help` has a game to
/// answer from, and its keys are not the menu's.
#[test]
#[ignore = "needs the game's data (SKYRIM_DATA)"]
fn the_console_opens_over_the_main_menu() {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut s = screen(dir.path());
    let key = |s: &mut MainMenuScreen<FakeAudio>, code, text: Option<char>| {
        for pressed in [true, false] {
            let keys = vec![Key {
                code,
                pressed,
                repeat: false,
                text: text.filter(|_| pressed),
            }];
            let input = Input {
                keys,
                ..Input::default()
            };
            assert_eq!(s.step(DT, &input, None), None);
        }
    };
    key(&mut s, KeyCode::Backquote, Some('`'));
    assert!(s.ui_mut().console_open());
    for line in ["help", "coc Riverwood"] {
        for c in line.chars() {
            key(&mut s, KeyCode::KeyW, Some(c));
        }
        key(&mut s, KeyCode::Enter, None);
    }
    let said = s.ui_mut().console().expect("the console").history();
    assert!(said.contains("getstage <quest>"), "{said}");
    assert!(said.contains("no game is running"), "{said}");
    key(&mut s, KeyCode::Escape, None);
    steps(&mut s, None, 60);
    assert!(!s.ui_mut().console_open());
    assert!(!s.waiting(), "no key reached the menu");
}
