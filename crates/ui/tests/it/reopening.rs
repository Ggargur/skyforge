//! The menus that keep one movie for every opening, opened again and again:
//! each opening takes its keys and leaves. Needs SKYRIM_DATA.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_ui::{
    BookEvent, EquipMark, FavoriteEntry, HudState, ItemCard, ItemKind, ItemMenuEvent, ItemMenuKind,
    MagicCard, MagicEntry, MagicSection, MenuItem, PlayerInfo, StatsEvent, StatsPlayer, StatsSkill,
    TrainingEvent, TrainingInfo, TweenEvent, TweenInfo, TweenSection, UiAssets, UiKey, UiLayer,
    UiMouse, UiOptions, Value,
};
use sky_vfs::Vfs;

const TWEEN: &str = "_root.TweenMenu_mc";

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

fn frames(ui: &mut UiLayer, n: usize) {
    let state = HudState::default();
    for _ in 0..n {
        ui.update(Duration::from_millis(33), &state);
    }
}

fn tap(ui: &mut UiLayer, key: UiKey) {
    ui.key(key, true);
    frames(ui, 1);
    ui.key(key, false);
    frames(ui, 2);
}

/// The tween menu's highlighted entry (the frame of the highlight clip, 1
/// for none) and its top entry's label.
fn shown(ui: &mut UiLayer) -> (Value, Value) {
    let m = ui.tween().expect("tween").menu_mut();
    (
        m.get(&format!("{TWEEN}.Selections_mc._currentframe")),
        m.get(&format!(
            "{TWEEN}.Selections_mc.SkillsText_mc.textField.text"
        )),
    )
}

/// Whenever the one before was closed: after it played in, while it was
/// still playing in, at once, and after an entry was opened and left.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_tween_menu_opens_and_closes_again_and_again() {
    let mut ui = layer();
    ui.tween().expect("tween").open(TweenInfo::default());
    frames(&mut ui, 40);
    let (none, skills) = shown(&mut ui);
    tap(&mut ui, UiKey::Tab);
    frames(&mut ui, 40);
    assert_eq!(ui.take_tween_events(), [TweenEvent::Closed]);
    // How long it is up before Tab, and after Tab before the next opening.
    let rounds = [(40, 40), (40, 0), (2, 40), (0, 0), (40, 40), (40, 2)];
    for (round, (up, away)) in rounds.into_iter().enumerate() {
        ui.tween().unwrap().open(TweenInfo {
            level_up: round == 0,
            ..TweenInfo::default()
        });
        assert_eq!(shown(&mut ui).0, none, "round {round}: no highlight");
        assert_eq!(shown(&mut ui).1 == skills, round != 0, "round {round}");
        frames(&mut ui, up);
        tap(&mut ui, UiKey::Right);
        tap(&mut ui, UiKey::Enter);
        assert_eq!(
            ui.take_tween_events(),
            [TweenEvent::Open(TweenSection::Items)],
            "round {round}: the keys"
        );
        // As the game does around the menu an entry opens.
        ui.tween().unwrap().hide();
        frames(&mut ui, 2);
        ui.tween().unwrap().show();
        let (x, y) = ui
            .tween()
            .unwrap()
            .menu_mut()
            .clip_center(&format!("{TWEEN}.MagicInputRect"))
            .expect("rect");
        for m in [
            UiMouse::Move { x, y },
            UiMouse::Down { x, y },
            UiMouse::Up { x, y },
        ] {
            ui.mouse(m);
            frames(&mut ui, 1);
        }
        // While it plays in, the entries are not yet where they will be.
        let clicked = ui.take_tween_events();
        if up > 2 {
            assert_eq!(
                clicked,
                [TweenEvent::Open(TweenSection::Magic)],
                "round {round}: the mouse"
            );
        }
        tap(&mut ui, UiKey::Tab);
        frames(&mut ui, 40);
        assert_eq!(
            ui.take_tween_events(),
            [TweenEvent::Closed],
            "round {round}"
        );
        assert!(!ui.pauses_game() && !ui.wants_input(), "round {round}");
        frames(&mut ui, away);
    }
}

fn open_items(ui: &mut UiLayer, kind: ItemMenuKind) {
    let info = PlayerInfo::default();
    let menu = ui.item_menu(kind).expect("item menu");
    match kind {
        ItemMenuKind::Magic => menu.open_magic(
            &[MagicEntry {
                id: 1,
                name: "Beast Form".into(),
                section: MagicSection::Power,
                mark: EquipMark::None,
                favorite: false,
                description: String::new(),
                card: MagicCard::Power,
            }],
            &info,
        ),
        ItemMenuKind::Favorites => menu.open_favorites(&[FavoriteEntry {
            id: 1,
            name: "Iron Sword".into(),
            mark: EquipMark::None,
            hotkey: None,
        }]),
        _ => menu.open(
            "Chest",
            &[MenuItem {
                id: 1,
                name: "Iron Sword".into(),
                count: 1,
                kind: ItemKind::Weapon,
                equipped: Default::default(),
                favorite: false,
                stealing: false,
                in_container: matches!(kind, ItemMenuKind::Container | ItemMenuKind::Barter),
                card: ItemCard::default(),
            }],
            &info,
        ),
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_item_menus_open_and_close_again_and_again() {
    let mut ui = layer();
    for kind in [
        ItemMenuKind::Inventory,
        ItemMenuKind::Container,
        ItemMenuKind::Barter,
        ItemMenuKind::Magic,
        ItemMenuKind::Favorites,
    ] {
        for round in 0..4 {
            open_items(&mut ui, kind);
            frames(&mut ui, 40);
            // Into the item list, then the item.
            // The magic menu is the inventory's mirror image: left goes in.
            match kind {
                ItemMenuKind::Inventory => {
                    tap(&mut ui, UiKey::Down);
                    tap(&mut ui, UiKey::Right);
                }
                ItemMenuKind::Magic => tap(&mut ui, UiKey::Left),
                ItemMenuKind::Container | ItemMenuKind::Barter => tap(&mut ui, UiKey::Right),
                ItemMenuKind::Favorites => {}
            }
            frames(&mut ui, 30);
            tap(&mut ui, UiKey::Letter('f'));
            let used: Vec<_> = ui.take_item_events();
            assert!(
                used.iter()
                    .any(|(_, e)| matches!(e, ItemMenuEvent::Favorite { id: 1 }))
                    // Barter and container leave the other side's items be.
                    || matches!(kind, ItemMenuKind::Container | ItemMenuKind::Barter),
                "{kind:?} round {round}: {used:?}"
            );
            tap(&mut ui, UiKey::Letter('e'));
            frames(&mut ui, 10);
            let used = ui.take_item_events();
            assert!(
                !used.is_empty(),
                "{kind:?} round {round}: E {:?}",
                ui.item_menu(kind).unwrap().selected()
            );
            // A quantity or a deal may be asked first: Tab leaves that.
            for _ in 0..2 {
                if ui.open_item_menu().is_some() {
                    tap(&mut ui, UiKey::Tab);
                    frames(&mut ui, 40);
                }
            }
            assert_eq!(ui.open_item_menu(), None, "{kind:?} round {round}");
            assert!(
                ui.take_item_events()
                    .contains(&(kind, ItemMenuEvent::Closed)),
                "{kind:?} round {round}"
            );
        }
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_skills_training_book_and_level_up_menus_do_too() {
    let mut ui = layer();
    for round in 0..4 {
        let skill = StatsSkill {
            name: "Smithing".into(),
            level: 15.0,
            progress: 0.0,
            legendary: 0,
            description: String::new(),
        };
        let stats = ui.stats().expect("skills");
        stats.open(StatsPlayer::default(), vec![skill; 18]);
        frames(&mut ui, 40);
        tap(&mut ui, UiKey::Enter);
        let events = ui.take_stats_events();
        assert!(
            matches!(events[..], [StatsEvent::ShowTree(_)]),
            "skills round {round}: {events:?}"
        );
        tap(&mut ui, UiKey::Tab);
        assert_eq!(ui.take_stats_events(), [StatsEvent::Closed], "{round}");

        let training = ui.training().expect("training");
        training.open(TrainingInfo::default());
        frames(&mut ui, 10);
        tap(&mut ui, UiKey::Letter('e'));
        assert_eq!(ui.take_training_events(), [TrainingEvent::Train], "{round}");
        tap(&mut ui, UiKey::Tab);
        assert_eq!(
            ui.take_training_events(),
            [TrainingEvent::Closed],
            "{round}"
        );

        ui.open_book("A page.", false, Some(false)).expect("book");
        frames(&mut ui, 10);
        tap(&mut ui, UiKey::Tab);
        assert_eq!(ui.take_book_events(), [BookEvent::Close], "{round}");
        ui.close_book();

        ui.level_up().expect("level up").open();
        frames(&mut ui, 10);
        tap(&mut ui, UiKey::Enter);
        assert_eq!(ui.level_up().unwrap().take_choices().len(), 1, "{round}");
        assert!(!ui.pauses_game() && !ui.wants_input(), "{round}");
    }
}
