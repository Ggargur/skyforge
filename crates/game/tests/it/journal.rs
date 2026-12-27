//! The journal over a session, on the game's own movie and a synthetic
//! cell: opening and closing it by its keys, the world standing still
//! under it, and saving and loading from the system page. Needs
//! SKYRIM_DATA (a Skyrim SE Data dir) for the movie.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_game::session::{FrameView, Input};
use sky_ui::{ItemMenuKind, UiAssets, UiLayer, UiOptions, Value};
use sky_vfs::Vfs;
use winit::keyboard::KeyCode;

use crate::common::{Headless, boot, boot_from};

const PAGE: &str = "_root.QuestJournalFader.Menu_mc.SystemFader.Page_mc";

fn with_menus() -> Headless {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    add_menus(&mut r);
    r
}

fn add_menus(r: &mut Headless) {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = Vfs::builder()
        .archive(dir.join("Skyrim - Interface.bsa"))
        .build()
        .expect("vfs");
    r.session.set_ui(UiLayer::new(
        UiAssets::from_vfs(Arc::new(vfs)),
        None,
        (1280, 720),
        UiOptions::default(),
    ));
}

/// A session on the saves in `dir` whose scripts are still starting: `menu`
/// is pressed, then F9, and the frames go on until the scripts are up and a
/// while longer. The item menu that is open then.
fn pressed_while_starting(dir: PathBuf, menu: KeyCode) -> Option<ItemMenuKind> {
    sky_game::boot::TEST_DELAY_MS.with(|d| d.set(3000));
    let mut r = boot_from(0, |c| c.saves.dir = dir);
    add_menus(&mut r);
    assert!(r.session.runtime().is_none(), "still starting");
    r.step(&Input::press(menu));
    r.step(&Input::press(KeyCode::F9));
    r.until("the scripts or the save", 60, |s, _| s.runtime().is_some());
    for _ in 0..200 {
        r.step(&Input::default());
        std::thread::sleep(Duration::from_millis(2));
    }
    r.session.ui_mut().and_then(|u| u.open_item_menu())
}

/// The quickload brings in another game, which did not ask for the menu.
/// With no quicksave there is no load, and the menu opens as asked.
fn pressed_before_a_load_opens_nothing(menu: KeyCode, kind: ItemMenuKind) {
    let mut first = with_menus();
    let dir = first.dir.path().to_path_buf();
    assert_eq!(pressed_while_starting(dir.clone(), menu), Some(kind));
    let quick = first.save_path();
    first.step(&Input::press(KeyCode::F5));
    first.until("the quicksave", 60, |_, _| quick.exists());
    assert_eq!(pressed_while_starting(dir, menu), None);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn i_pressed_before_a_load_opens_nothing_over_the_loaded_game() {
    pressed_before_a_load_opens_nothing(KeyCode::KeyI, ItemMenuKind::Inventory);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn p_pressed_before_a_load_opens_nothing_over_the_loaded_game() {
    pressed_before_a_load_opens_nothing(KeyCode::KeyP, ItemMenuKind::Magic);
}

/// Frames for the movie's transitions.
fn settle(r: &mut Headless) -> FrameView {
    let mut last = r.step(&Input::default());
    for _ in 0..60 {
        last = r.step(&Input::default());
    }
    last
}

/// A key pressed and let go, then the movie's transition.
fn tap(r: &mut Headless, code: KeyCode) {
    r.step(&Input::press(code));
    r.step(&Input::release(code));
    settle(r);
}

fn get(r: &mut Headless, path: &str) -> Value {
    let j = r.session.ui_mut().and_then(|u| u.journal()).expect("open");
    j.menu_mut().get(path)
}

fn number(r: &mut Headless, path: &str) -> f64 {
    match get(r, path) {
        Value::Number(n) => n,
        other => panic!("{path}: {other:?}"),
    }
}

fn health(r: &mut Headless) -> f32 {
    let rt = r.session.runtime().expect("runtime");
    rt.actor_value(rt.player(), "Health").expect("health")
}

fn set_health(r: &mut Headless, h: f32) {
    let rt = r.session.runtime_mut().expect("runtime");
    let me = rt.player();
    rt.set_actor_value(me, "Health", h);
}

/// Opens the system page and picks its entry `down` rows from the top
/// (0 quicksave, 1 save, 2 load).
fn system_entry(r: &mut Headless, down: usize) {
    tap(r, KeyCode::Escape);
    assert!(r.session.journal_open(), "Escape opens the journal");
    for _ in 0..down {
        tap(r, KeyCode::ArrowDown);
    }
    tap(r, KeyCode::Enter);
}

/// Waits for the save list the system page asked for, and its transition.
fn listed(r: &mut Headless, rows: usize) {
    let path = format!("{PAGE}.SaveLoadListHolder.List_mc.EntriesA.length");
    r.until("the save list", 60, |s, _| {
        let j = s.ui_mut().and_then(|u| u.journal()).expect("open");
        j.menu_mut().get(&path) == Value::Number(rows as f64)
    });
    settle(r);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_journal_opens_and_closes_by_its_keys_and_holds_the_world() {
    let mut r = with_menus();
    for (open, close) in [
        (KeyCode::KeyJ, KeyCode::KeyJ),
        (KeyCode::KeyJ, KeyCode::Tab),
        (KeyCode::KeyJ, KeyCode::Escape),
        (KeyCode::Escape, KeyCode::Escape),
        (KeyCode::Escape, KeyCode::Tab),
        (KeyCode::Escape, KeyCode::KeyJ),
    ] {
        tap(&mut r, open);
        assert!(r.session.journal_open(), "{open:?} opens");
        let a = r.step(&Input::default());
        let b = r.step(&Input::default());
        assert_eq!(a.anim_time, b.anim_time, "the world stands still");
        assert_eq!(b.dt, 0.0);
        tap(&mut r, close);
        assert!(!r.session.journal_open(), "{close:?} closes after {open:?}");
        assert!(!r.session.menu_open());
        assert!(!r.step(&Input::default()).quit);
        assert!(r.step(&Input::default()).dt > 0.0);
    }
    // A movement key held into the journal and let go under it does not
    // walk on after; nor does the key that closed it stick.
    r.step(&Input::press(KeyCode::F1));
    r.step(&Input::press(KeyCode::KeyW));
    tap(&mut r, KeyCode::KeyJ);
    r.step(&Input::release(KeyCode::KeyW));
    tap(&mut r, KeyCode::KeyJ);
    let at = r.step(&Input::default()).camera.position;
    let after = settle(&mut r).camera.position;
    assert_eq!(at, after, "no key held");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_system_page_saves_and_loads_like_the_quick_keys() {
    let mut r = with_menus();
    set_health(&mut r, 321.0);
    // Quicksave closes the journal and writes the file F5 writes.
    system_entry(&mut r, 0);
    assert!(!r.session.journal_open());
    let quick = r.save_path();
    r.until("the quicksave", 60, |_, _| quick.exists());

    // A new save, then over it.
    set_health(&mut r, 222.0);
    // A save's time is kept to the second: the new one gets a later one
    // than the quicksave, whose copies below would else tie with it.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    system_entry(&mut r, 1);
    // "New save" and the quicksave.
    listed(&mut r, 2);
    tap(&mut r, KeyCode::Enter);
    let first = r.dir.path().join("save-1.skysave");
    r.until("the new save", 60, |_, _| first.exists());
    assert!(!r.session.journal_open(), "saving closes the journal");

    // Many saves and a damaged one, the newest.
    let bytes = std::fs::read(&quick).expect("quicksave");
    for n in 2..200 {
        std::fs::write(r.dir.path().join(format!("save-{n}.skysave")), &bytes).expect("copy");
    }
    let damaged = r.dir.path().join("save-900.skysave");
    std::thread::sleep(std::time::Duration::from_millis(1100));
    std::fs::write(&damaged, b"not a save").expect("damaged");
    // save-1..199, the quicksave and the damaged one.
    set_health(&mut r, 55.0);
    system_entry(&mut r, 2);
    listed(&mut r, 201);
    let text = format!("{PAGE}.SaveLoadListHolder.List_mc.EntriesA.0.text");
    assert_eq!(
        get(&mut r, &text),
        Value::String("save-900 (damaged)".into())
    );
    tap(&mut r, KeyCode::Enter);
    tap(&mut r, KeyCode::Enter);
    r.until("the refusal", 60, |s, _| {
        s.ui_mut().is_some_and(|u| u.message_open())
    });
    assert!(r.session.journal_open(), "a failed load keeps the journal");
    assert_eq!(health(&mut r), 55.0);
    // The box answered, the list is left and the journal closed.
    tap(&mut r, KeyCode::Enter);
    assert!(r.session.ui_mut().is_some_and(|u| !u.message_open()));
    tap(&mut r, KeyCode::KeyJ);
    assert!(!r.session.journal_open());

    // A good one loads, and the journal goes with the old game.
    std::fs::remove_file(&damaged).expect("remove");
    system_entry(&mut r, 2);
    listed(&mut r, 200);
    // The new save was written after the copies of the quicksave.
    let first_row = number(&mut r, &format!("{PAGE}.SaveLoadListHolder.selectedIndex"));
    assert_eq!(first_row, 0.0);
    tap(&mut r, KeyCode::Enter);
    r.step(&Input::press(KeyCode::Enter));
    r.until("the load", 60, |s, _| {
        !s.journal_open()
            && s.runtime()
                .and_then(|rt| rt.actor_value(rt.player(), "Health"))
                .is_some_and(|h| h == 222.0)
    });
    r.step(&Input::release(KeyCode::Enter));
    assert!(!r.session.menu_open(), "no menu is left");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_system_page_quits_to_the_desktop() {
    let mut r = with_menus();
    system_entry(&mut r, 7);
    // Main menu, then desktop.
    tap(&mut r, KeyCode::ArrowDown);
    tap(&mut r, KeyCode::Enter);
    r.step(&Input::press(KeyCode::Enter));
    let mut quit = false;
    for _ in 0..90 {
        quit |= r.step(&Input::default()).quit;
    }
    assert!(quit);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn saving_over_the_autosave_makes_a_new_file_and_x_deletes_it() {
    let mut r = with_menus();
    r.step(&Input::press(KeyCode::F5));
    let quick = r.save_path();
    r.until("the quicksave", 60, |_, _| quick.exists());
    let auto = r.dir.path().join("autosave.skysave");
    std::fs::rename(&quick, &auto).expect("rename");
    let bytes = std::fs::read(&auto).expect("read");
    // "New save", then the autosave's row, and yes to writing over it.
    system_entry(&mut r, 1);
    listed(&mut r, 2);
    tap(&mut r, KeyCode::ArrowDown);
    tap(&mut r, KeyCode::Enter);
    tap(&mut r, KeyCode::Enter);
    let new = r.dir.path().join("save-1.skysave");
    r.until("the new save", 60, |_, _| new.exists());
    assert_eq!(std::fs::read(&auto).expect("read"), bytes, "untouched");

    // The newest row is the one just made.
    system_entry(&mut r, 2);
    listed(&mut r, 2);
    tap(&mut r, KeyCode::KeyX);
    tap(&mut r, KeyCode::Enter);
    r.until("the delete", 60, |_, _| !new.exists());
    assert!(auto.exists());
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn escape_does_not_quit_while_a_load_is_under_way() {
    let mut r = with_menus();
    r.step(&Input::press(KeyCode::F5));
    let quick = r.save_path();
    r.until("the quicksave", 60, |_, _| quick.exists());
    // In the load's own frame, where the journal cannot open.
    let mut input = Input::press(KeyCode::F9);
    for _ in 0..2 {
        input.keys.extend(Input::press(KeyCode::Escape).keys);
        input.keys.extend(Input::release(KeyCode::Escape).keys);
    }
    assert!(!r.step(&input).quit);
    assert!(!r.session.journal_open());
}
