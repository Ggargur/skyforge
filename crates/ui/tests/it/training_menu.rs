//! The vanilla training menu. Needs SKYRIM_DATA (a Skyrim SE Data dir).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ruffle_render::backend::ViewportDimensions;
use ruffle_render::backend::null::NullRenderer;
use sky_ui::{Menu, TrainingEvent, TrainingInfo, TrainingMenu, UiAssets, UiKey, Value};
use sky_vfs::Vfs;

fn assets() -> Arc<UiAssets> {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = Vfs::builder()
        .archive(dir.join("Skyrim - Interface.bsa"))
        .loose_dir(&dir)
        .build()
        .expect("vfs");
    UiAssets::from_vfs(Arc::new(vfs))
}

fn load(path: &str) -> Menu {
    let null = Box::new(NullRenderer::new(ViewportDimensions {
        width: 1280,
        height: 720,
        scale_factor: 1.0,
    }));
    Menu::load(assets(), path, null, (1280, 720)).expect("menu")
}

fn text(m: &mut Menu, path: &str) -> String {
    match m.get(path) {
        Value::String(s) => s,
        other => panic!("{path}: {other:?}"),
    }
}

fn info() -> TrainingInfo {
    TrainingInfo {
        skill: "Archery".into(),
        rank: "Journeyman".into(),
        progress: 0.4,
        trained: 2,
        allowed: 5,
        cost: 160,
        gold: 1234,
    }
}

fn settle(m: &mut TrainingMenu) {
    for _ in 0..10 {
        m.update(Duration::from_millis(33));
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_training_menu_shows_the_card_and_reports_train_and_exit() {
    let mut m = TrainingMenu::new(load(sky_ui::training_menu::PATH));
    m.open(info());
    settle(&mut m);
    let card = "_root.TrainingMenuObj.TrainingCard";
    let log = m.menu_mut().take_log();
    assert!(!log.iter().any(|l| l.contains("Error")), "{log:?}");
    // Each field holds what the game sent (the label fields share
    // `SkillName`'s name in the movie, and must not take its text).
    for (field, want) in [
        ("SkillName", "ARCHERY"),
        ("TrainerSkill", "Journeyman"),
        ("TimesTrained", "2/5"),
        ("TrainCost", "160"),
        ("CurrentGold", "1234"),
    ] {
        assert_eq!(text(m.menu_mut(), &format!("{card}.{field}.text")), want);
    }
    let buttons = text(m.menu_mut(), &format!("{card}.AcceptButton.textField.text"));
    assert!(!buttons.is_empty() && buttons != "$Train", "{buttons:?}");
    // E presses Train through the movie; the menu stays up.
    m.key(UiKey::Letter('e'), true);
    m.key(UiKey::Letter('e'), false);
    settle(&mut m);
    assert_eq!(m.take_events(), [TrainingEvent::Train]);
    assert!(m.is_open());
    // The card is sent again after a training.
    m.set_info(TrainingInfo {
        trained: 3,
        cost: 170,
        gold: 1074,
        ..info()
    });
    assert_eq!(
        text(m.menu_mut(), &format!("{card}.TimesTrained.text")),
        "3/5"
    );
    // Escape presses Exit.
    m.key(UiKey::Escape, true);
    m.key(UiKey::Escape, false);
    settle(&mut m);
    assert_eq!(m.take_events(), [TrainingEvent::Closed]);
    assert!(!m.is_open());
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_tween_menu_plays_in_takes_arrows_and_opens_an_entry() {
    use sky_ui::{TweenEvent, TweenInfo, TweenMenu, TweenSection};
    let mut m = TweenMenu::new(load(sky_ui::tween_menu::PATH));
    let settle = |m: &mut TweenMenu| {
        for _ in 0..40 {
            m.update(Duration::from_millis(33));
        }
    };
    m.open(TweenInfo {
        date: "Morndas, 17th of Last Seed, 4E 201".into(),
        level: 7,
        progress: 0.5,
        level_up: false,
    });
    settle(&mut m);
    let log = m.menu_mut().take_log();
    assert!(!log.iter().any(|l| l.contains("Error")), "{log:?}");
    let bar = "_root.TweenMenu_mc.BottomBarTweener_mc.BottomBar_mc";
    assert_eq!(
        text(m.menu_mut(), &format!("{bar}.DateText.text")),
        "Morndas, 17th of Last Seed, 4E 201"
    );
    assert_eq!(
        text(m.menu_mut(), &format!("{bar}.LevelNumberLabel.text")),
        "7"
    );
    // The right arrow highlights the entry on that side (Items) and
    // Enter opens it, by the number the movie gives it.
    m.key(UiKey::Right, true);
    m.key(UiKey::Right, false);
    m.key(UiKey::Enter, true);
    m.key(UiKey::Enter, false);
    settle(&mut m);
    let events = m.take_events();
    eprintln!("{events:?}");
    assert_eq!(events, [TweenEvent::Open(TweenSection::Items)]);
    // Left is Magic, up Skills.
    m.key(UiKey::Left, true);
    m.key(UiKey::Left, false);
    m.key(UiKey::Enter, true);
    m.key(UiKey::Enter, false);
    settle(&mut m);
    assert_eq!(m.take_events(), [TweenEvent::Open(TweenSection::Magic)]);
    m.key(UiKey::Up, true);
    m.key(UiKey::Up, false);
    m.key(UiKey::Enter, true);
    m.key(UiKey::Enter, false);
    settle(&mut m);
    assert_eq!(m.take_events(), [TweenEvent::Open(TweenSection::Skills)]);
    // While a menu it opened is up it hides, then shows again.
    m.hide();
    m.show();
    // Escape plays it out and closes it.
    m.key(UiKey::Escape, true);
    m.key(UiKey::Escape, false);
    settle(&mut m);
    assert_eq!(m.take_events(), [TweenEvent::Closed]);
    assert!(!m.is_open());
}

/// Each of the four entries opens under a click, at the place the movie
/// itself gives it (the input rectangles' bounds).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_tween_menu_opens_the_entry_that_is_clicked() {
    use sky_ui::{TweenEvent, TweenInfo, TweenMenu, TweenSection, UiMouse};
    let mut m = TweenMenu::new(load(sky_ui::tween_menu::PATH));
    let settle = |m: &mut TweenMenu| {
        for _ in 0..40 {
            m.update(Duration::from_millis(33));
        }
    };
    m.open(TweenInfo {
        date: "Morndas".into(),
        level: 7,
        progress: 0.5,
        level_up: false,
    });
    settle(&mut m);
    for (rect, section) in [
        ("SkillsInputRect", TweenSection::Skills),
        ("MagicInputRect", TweenSection::Magic),
        ("ItemsInputRect", TweenSection::Items),
        ("MapInputRect", TweenSection::Map),
    ] {
        let (x, y) = m
            .menu_mut()
            .clip_center(&format!("_root.TweenMenu_mc.{rect}"))
            .expect(rect);
        m.mouse(UiMouse::Move { x, y });
        settle(&mut m);
        m.mouse(UiMouse::Down { x, y });
        m.mouse(UiMouse::Up { x, y });
        settle(&mut m);
        assert_eq!(
            m.take_events(),
            [TweenEvent::Open(section)],
            "{rect} at {x},{y}"
        );
    }
    // The pointer alone highlights the entry under it: Enter opens it.
    let (x, y) = m
        .menu_mut()
        .clip_center("_root.TweenMenu_mc.MagicInputRect")
        .expect("MagicInputRect");
    m.mouse(UiMouse::Move { x, y });
    settle(&mut m);
    m.key(UiKey::Enter, true);
    m.key(UiKey::Enter, false);
    settle(&mut m);
    assert_eq!(m.take_events(), [TweenEvent::Open(TweenSection::Magic)]);
    // Between the entries nothing opens.
    m.mouse(UiMouse::Move { x: 5.0, y: 5.0 });
    m.mouse(UiMouse::Down { x: 5.0, y: 5.0 });
    m.mouse(UiMouse::Up { x: 5.0, y: 5.0 });
    settle(&mut m);
    assert_eq!(m.take_events(), []);
}
