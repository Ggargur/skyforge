//! The vanilla sleep and wait menu. Needs SKYRIM_DATA (a Skyrim SE Data
//! dir).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ruffle_render::backend::ViewportDimensions;
use ruffle_render::backend::null::NullRenderer;
use sky_ui::{Menu, SleepWaitEvent, SleepWaitMenu, UiAssets, UiKey, Value};
use sky_vfs::Vfs;

fn menu() -> SleepWaitMenu {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = Vfs::builder()
        .archive(dir.join("Skyrim - Interface.bsa"))
        .loose_dir(&dir)
        .build()
        .expect("vfs");
    let null = Box::new(NullRenderer::new(ViewportDimensions {
        width: 1280,
        height: 720,
        scale_factor: 1.0,
    }));
    let assets: Arc<UiAssets> = UiAssets::from_vfs(Arc::new(vfs));
    SleepWaitMenu::new(
        Menu::load(assets, sky_ui::sleep_wait_menu::PATH, null, (1280, 720)).expect("menu"),
    )
}

fn settle(m: &mut SleepWaitMenu) {
    for _ in 0..10 {
        m.update(Duration::from_millis(33));
    }
}

fn press(m: &mut SleepWaitMenu, key: UiKey) {
    m.key(key, true);
    m.key(key, false);
    settle(m);
}

fn text(m: &mut SleepWaitMenu, path: &str) -> String {
    match m.menu_mut().get(&format!("_root.SleepWaitMenu_mc.{path}")) {
        Value::String(s) => s,
        other => panic!("{path}: {other:?}"),
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_menu_asks_shows_the_time_and_reports_ok_and_cancel() {
    let mut m = menu();
    m.open(false, "8:00 AM, Morndas");
    settle(&mut m);
    assert_eq!(text(&mut m, "QuestionInstance.text"), "Wait how long?");
    assert_eq!(text(&mut m, "CurrentTime.text"), "8:00 AM, Morndas");
    assert_eq!(text(&mut m, "HoursText.text"), "1");
    for _ in 0..3 {
        press(&mut m, UiKey::Right);
    }
    assert_eq!(text(&mut m, "HoursText.text"), "4");
    press(&mut m, UiKey::Letter('e'));
    assert_eq!(m.take_events(), [SleepWaitEvent::Start(4)]);
    // The movie holds its own controls now; Cancel still works.
    press(&mut m, UiKey::Right);
    assert_eq!(text(&mut m, "HoursText.text"), "4");
    m.set_hours(3);
    m.set_time("9:00 AM, Morndas");
    settle(&mut m);
    assert_eq!(text(&mut m, "HoursText.text"), "3");
    assert_eq!(text(&mut m, "CurrentTime.text"), "9:00 AM, Morndas");
    press(&mut m, UiKey::Tab);
    assert_eq!(m.take_events(), [SleepWaitEvent::Cancel]);
    m.close();
    assert!(!m.is_open());
    // Opened again for a bed: its controls work again, from one hour.
    m.open(true, "10:00 PM, Morndas");
    settle(&mut m);
    assert_ne!(text(&mut m, "QuestionInstance.text"), "Wait how long?");
    assert_eq!(text(&mut m, "HoursText.text"), "1");
    press(&mut m, UiKey::Right);
    assert_eq!(text(&mut m, "HoursText.text"), "2");
    press(&mut m, UiKey::Enter);
    assert_eq!(m.take_events(), [SleepWaitEvent::Start(2)]);
    m.close();
    // However often it was cancelled, by Tab or by the mouse, Enter starts
    // the hours when it opens again: the focus is not left on Cancel.
    for mouse in [false, false, false, true, true] {
        m.open(false, "8:00 AM, Morndas");
        settle(&mut m);
        if mouse {
            let cancel = "_root.SleepWaitMenu_mc.ButtonRect.CancelMouseButton";
            assert!(m.menu_mut().click(cancel), "the button");
            settle(&mut m);
            // The click is read by the next frame.
            m.update(Duration::from_millis(33));
        } else {
            press(&mut m, UiKey::Tab);
        }
        assert_eq!(m.take_events(), [SleepWaitEvent::Cancel], "mouse: {mouse}");
        m.close();
        for key in [UiKey::Enter, UiKey::Letter('e')] {
            m.open(false, "8:00 AM, Morndas");
            settle(&mut m);
            press(&mut m, key);
            assert_eq!(
                m.take_events(),
                [SleepWaitEvent::Start(1)],
                "mouse: {mouse}"
            );
            m.close();
        }
    }
    let log = m.menu_mut().take_log();
    assert!(!log.iter().any(|l| l.contains("Error")), "{log:?}");
}
