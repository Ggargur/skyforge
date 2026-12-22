//! Which menus stop the world, on the vanilla movies. Needs SKYRIM_DATA (a
//! Skyrim SE Data dir).

use std::path::PathBuf;
use std::sync::Arc;

use sky_ui::{
    CraftingKind, ItemMenuKind, JournalPage, LockInfo, PlayerInfo, StatsPlayer, TrainingInfo,
    TweenInfo, UiAssets, UiLayer, UiOptions,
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

/// One fresh layer per menu: each is opened alone.
fn pauses(open: impl FnOnce(&mut UiLayer) -> bool) -> bool {
    let mut ui = layer();
    assert!(!ui.pauses_game(), "the HUD alone does not");
    assert!(open(&mut ui), "the menu opened");
    ui.pauses_game()
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_menus_that_pause_and_those_that_do_not() {
    for kind in [
        ItemMenuKind::Inventory,
        ItemMenuKind::Container,
        ItemMenuKind::Barter,
        ItemMenuKind::Magic,
    ] {
        assert!(
            pauses(|ui| {
                ui.item_menu(kind)
                    .map(|m| m.open("x", &[], &PlayerInfo::default()))
                    .is_some()
            }),
            "{kind:?}"
        );
    }
    assert!(pauses(|ui| {
        ui.message("Halt.", &[]);
        ui.message_open()
    }));
    assert!(pauses(|ui| ui.open_book("A page.", false, None).is_some()));
    assert!(pauses(|ui| {
        ui.lockpicking()
            .map(|m| {
                m.open(&LockInfo {
                    skill: 15,
                    percent: 0.0,
                    level: "Novice".into(),
                    picks_left: 5,
                })
            })
            .is_some()
    }));
    assert!(pauses(|ui| {
        ui.stats()
            .map(|m| m.open(StatsPlayer::default(), Vec::new()))
            .is_some()
    }));
    assert!(pauses(|ui| ui.level_up().map(|m| m.open()).is_some()));
    assert!(pauses(|ui| {
        ui.training()
            .map(|m| m.open(TrainingInfo::default()))
            .is_some()
    }));
    assert!(pauses(|ui| {
        ui.tween().map(|m| m.open(TweenInfo::default())).is_some()
    }));
    assert!(pauses(|ui| {
        ui.open_journal(JournalPage::Quests, Default::default())
    }));
    assert!(!pauses(|ui| {
        ui.dialogue().map(|m| m.open("Ralof")).is_some()
    }));
    assert!(!pauses(|ui| {
        ui.crafting()
            .map(|m| m.open(CraftingKind::Construct, Default::default()))
            .is_some()
    }));
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_load_takes_the_message_boxes_down() {
    let mut ui = layer();
    ui.message("One.", &[]);
    ui.message("Two.", &[]);
    assert!(ui.pauses_game());
    ui.clear_messages();
    assert!(!ui.message_open() && !ui.pauses_game());
    ui.message("Three.", &[]);
    assert!(ui.message_open());
}
