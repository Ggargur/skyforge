//! The HUD's mode under each menu, and the subtitle with it (issue #525,
//! playtest point 39), on the vanilla movies. Needs SKYRIM_DATA.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_ui::{
    HudState, ItemMenuKind, PlayerInfo, TweenInfo, UiAssets, UiKey, UiLayer, UiOptions, Value,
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
