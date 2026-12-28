//! The HUD's mode under each menu, and the subtitle with it (issue #525,
//! playtest point 39), on the vanilla movies. Needs SKYRIM_DATA.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_ui::{
    HudState, ItemMenuKind, PlayerInfo, StealthHud, TweenInfo, UiAssets, UiKey, UiLayer, UiOptions,
    Value,
};
use sky_vfs::Vfs;

fn layer() -> UiLayer {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = Vfs::builder()
        .archive(dir.join("Skyrim - Interface.bsa"))
        .build()
        .expect("vfs");
    UiLayer::new(
        UiAssets::from_vfs(Arc::new(vfs)),
        None,
        (1280, 720),
        UiOptions::default(),
    )
}

fn frames(ui: &mut UiLayer) {
    for _ in 0..10 {
        ui.update(Duration::from_millis(16), &HudState::default());
    }
}

/// Whether the HUD part `name` (one of its `HudElements`) is visible.
fn visible(ui: &mut UiLayer, name: &str) -> bool {
    let m = ui.hud().expect("hud").menu_mut();
    let root = "_root.HUDMovieBaseInstance.HudElements";
    let Value::Number(n) = m.get(&format!("{root}.length")) else {
        panic!("no HudElements");
    };
    (0..n as usize)
        .find(|i| m.get(&format!("{root}.{i}._name")) == Value::String(name.into()))
        .map(|i| m.get(&format!("{root}.{i}._visible")) == Value::Bool(true))
        .unwrap_or_else(|| panic!("no HUD part {name}"))
}

/// The HUD's mode and whether its subtitle shows, with `open`'s menu up.
/// A line is said before it opens and another under it, as under the
/// menus that leave the world running.
fn under(open: impl FnOnce(&mut UiLayer)) -> (Option<&'static str>, bool) {
    let mut ui = layer();
    ui.subtitle(Some("Vex: Whatever."));
    frames(&mut ui);
    assert!(visible(&mut ui, "SubtitleTextHolder"));
    open(&mut ui);
    frames(&mut ui);
    ui.subtitle(Some("Vex: I'm not buying."));
    frames(&mut ui);
    let mode = ui.hud().expect("hud").mode();
    (mode, visible(&mut ui, "SubtitleTextHolder"))
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn each_menu_s_mode_and_the_subtitle_with_it() {
    for (kind, mode) in [
        (ItemMenuKind::Inventory, "InventoryMode"),
        (ItemMenuKind::Barter, "BarterMode"),
        (ItemMenuKind::Container, "InventoryMode"),
        (ItemMenuKind::Magic, "InventoryMode"),
    ] {
        let got = under(|ui| {
            let m = ui.item_menu(kind).expect("menu");
            m.open("x", &[], &PlayerInfo::default());
        });
        assert_eq!(got, (Some(mode), false), "{kind:?}");
    }
    let book = under(|ui| {
        ui.open_book("A page.", false, None).expect("book");
    });
    assert_eq!(book.0, Some("BookMode"));
    let tween = under(|ui| ui.tween().expect("tween").open(TweenInfo::default()));
    assert_eq!(tween.0, Some("TweenMode"));
    let map = under(|ui| assert!(ui.open_map()));
    assert_eq!(map.0, Some("WorldMapMode"));
    // Bartering out of a conversation, over its hidden menu.
    let barter = under(|ui| {
        ui.dialogue().expect("dialogue").open("Belethor");
        let m = ui.item_menu(ItemMenuKind::Barter).expect("barter");
        m.open("Belethor", &[], &PlayerInfo::default());
    });
    assert_eq!(barter, (Some("BarterMode"), false));
    // The movie has no mode for these: the HUD stays.
    let favorites = under(|ui| {
        let m = ui.item_menu(ItemMenuKind::Favorites).expect("favorites");
        m.open("", &[], &PlayerInfo::default());
    });
    assert_eq!(favorites, (None, true));
    assert_eq!(under(|ui| ui.message("Halt.", &[])), (None, true));
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_subtitle_comes_back_when_the_menu_closes() {
    let mut ui = layer();
    ui.subtitle(Some("Vex: Whatever."));
    frames(&mut ui);
    ui.tween().expect("tween").open(TweenInfo::default());
    frames(&mut ui);
    assert!(!visible(&mut ui, "SubtitleTextHolder"));
    ui.key(UiKey::Tab, true);
    ui.key(UiKey::Tab, false);
    for _ in 0..6 {
        frames(&mut ui);
    }
    assert!(!ui.tween_open(), "closed");
    assert_eq!(ui.hud().expect("hud").mode(), None);
    assert!(visible(&mut ui, "SubtitleTextHolder"));
}

/// Where the eye's clips are: the meter's frame, the eye's, the text's and
/// the word in it.
fn eye(ui: &mut UiLayer) -> (f64, f64, f64, String) {
    let m = ui.hud().expect("hud").menu_mut();
    let root = "_root.HUDMovieBaseInstance.StealthMeterInstance";
    let mut frame = |p: &str| match m.get(&format!("{root}{p}._currentframe")) {
        Value::Number(n) => n,
        v => panic!("{p}: {v:?}"),
    };
    let (meter, anim) = (frame(""), frame(".SneakAnimInstance"));
    let holder = frame(".SneakTextHolder");
    let word = m.get(&format!(
        "{root}.SneakTextHolder.SneakTextClip.SneakTextInstance.text"
    ));
    let Value::String(word) = word else {
        panic!("{word:?}");
    };
    (meter, anim, holder, word.trim().to_owned())
}

fn step(ui: &mut UiLayer, state: &HudState, n: usize) {
    for _ in 0..n {
        ui.update(Duration::from_millis(16), state);
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn sneaking_puts_the_eye_in_the_crosshair_s_place() {
    let mut ui = layer();
    let sneak = |meter: f32, detected: bool, mode| HudState {
        stealth: Some(StealthHud {
            meter,
            detected,
            text: if detected { "DETECTED" } else { "HIDDEN" }.into(),
        }),
        mode,
        ..HudState::default()
    };
    let standing = |mode| HudState {
        mode,
        ..HudState::default()
    };
    step(&mut ui, &standing(None), 30);
    assert!(visible(&mut ui, "Crosshair"));
    assert_eq!(eye(&mut ui).0, 10.0, "faded out");

    step(&mut ui, &sneak(0.0, false, None), 60);
    assert!(!visible(&mut ui, "Crosshair"));
    for part in ["StealthMeterInstance", "Health", "CompassShoutMeterHolder"] {
        assert!(visible(&mut ui, part), "{part}");
    }
    let (meter, frame, holder, word) = eye(&mut ui);
    assert_eq!((meter, frame, holder), (5.0, 1.0, 45.0), "no word yet");
    assert_eq!(word, "");
    for (level, want) in [(0.5, 51.0), (1.0, 100.0), (f32::NAN, 1.0), (7.0, 100.0)] {
        step(&mut ui, &sneak(level, false, None), 10);
        assert_eq!(eye(&mut ui).1, want, "{level}");
    }
    step(&mut ui, &sneak(1.0, true, None), 6);
    let (_, frame, holder, word) = eye(&mut ui);
    assert_eq!((frame, word.as_str()), (100.0, "DETECTED"));
    assert!(holder < 45.0, "flashing: {holder}");
    step(&mut ui, &sneak(0.2, false, None), 6);
    assert_eq!(eye(&mut ui).3, "HIDDEN");
    step(&mut ui, &sneak(0.2, false, None), 200);
    assert_eq!(eye(&mut ui).2, 45.0, "the word has gone");

    // What is aimed at is still named, and brings no crosshair back; nor
    // does the crosshair's setting take the eye.
    let at = HudState {
        crosshair: Some(sky_ui::CrosshairTarget {
            text: "Steal Apple".into(),
        }),
        ..sneak(0.2, false, None)
    };
    step(&mut ui, &at, 10);
    assert!(!visible(&mut ui, "Crosshair"));
    let m = ui.hud().expect("hud").menu_mut();
    let named = m.get("_root.HUDMovieBaseInstance.RolloverNameInstance._visible");
    assert_eq!(named, Value::Bool(true));
    let text = m.get("_root.HUDMovieBaseInstance.RolloverNameInstance.text");
    assert!(
        matches!(&text, Value::String(t) if t.contains("Steal Apple")),
        "{text:?}"
    );
    ui.hud().expect("hud").settings(false, 1.0);
    step(&mut ui, &sneak(0.2, false, None), 10);
    assert!(visible(&mut ui, "StealthMeterInstance"));
    ui.hud().expect("hud").settings(true, 1.0);
    step(&mut ui, &sneak(0.2, false, None), 10);
    assert!(!visible(&mut ui, "Crosshair"), "still sneaking");

    // A mode of the game's (the cart's) over it, and gone while it lasts.
    step(&mut ui, &sneak(0.2, false, Some("CartMode")), 10);
    step(&mut ui, &sneak(0.2, false, None), 10);
    assert!(!visible(&mut ui, "Crosshair"), "still sneaking");
    // Rising under a mode, then the mode ends.
    step(&mut ui, &standing(Some("CartMode")), 10);
    step(&mut ui, &standing(None), 60);
    assert!(visible(&mut ui, "Crosshair"));
    assert_eq!(eye(&mut ui).0, 10.0, "faded out again");
    // Crouching under a mode leaves it the last word.
    step(&mut ui, &standing(Some("InventoryMode")), 10);
    step(&mut ui, &sneak(0.0, false, Some("InventoryMode")), 10);
    assert!(!visible(&mut ui, "StealthMeterInstance"));
    step(&mut ui, &sneak(0.0, false, None), 10);
    assert!(visible(&mut ui, "StealthMeterInstance"));
    assert!(!visible(&mut ui, "Crosshair"));

    // Up and down again: no word for what changed in between.
    step(&mut ui, &sneak(1.0, true, None), 200);
    step(&mut ui, &standing(None), 10);
    step(&mut ui, &sneak(0.0, false, None), 6);
    assert_eq!(eye(&mut ui).2, 45.0, "no flash");
}

/// A killmove's camera has no crosshair and names nothing by it; both
/// come back with the eye's view.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_filmed_view_has_no_crosshair() {
    let mut ui = layer();
    let state = |filmed| HudState {
        crosshair: Some(sky_ui::CrosshairTarget {
            text: "Talk Gerda".into(),
        }),
        filmed,
        ..HudState::default()
    };
    let mut show = |filmed| {
        for _ in 0..30 {
            ui.update(Duration::from_millis(16), &state(filmed));
        }
        let m = ui.hud().expect("hud").menu_mut();
        let text = m.get("_root.HUDMovieBaseInstance.RolloverNameInstance.text");
        let named = matches!(&text, Value::String(t) if t.contains("Talk Gerda"));
        (visible(&mut ui, "Crosshair"), named)
    };
    assert_eq!(show(false), (true, true));
    assert_eq!(show(true), (false, false));
    assert_eq!(show(false), (true, true));
}
