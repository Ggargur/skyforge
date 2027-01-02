//! A press can open or close a menu: the release still reaches the movie
//! that took the press, so its next hover and click work. Whole sequences
//! through [`UiLayer`] on the game's own movies. Needs SKYRIM_DATA.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_ui::{
    BarterInfo, HudState, ItemCard, ItemKind, ItemMenuEvent, ItemMenuKind, MenuItem, PlayerInfo,
    TweenEvent, TweenInfo, TweenSection, UiAssets, UiKey, UiLayer, UiMouse, UiOptions, Value,
};
use sky_vfs::Vfs;

fn layer() -> UiLayer {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = Vfs::builder()
        .archive(dir.join("Skyrim - Interface.bsa"))
        .build()
        .expect("vfs");
    let assets = UiAssets::from_vfs(Arc::new(vfs));
    UiLayer::new(assets, None, (1280, 720), UiOptions::default())
}

fn run(l: &mut UiLayer) {
    let state = HudState::default();
    for _ in 0..40 {
        l.update(Duration::from_millis(33), &state);
    }
}

fn key(l: &mut UiLayer, key: UiKey) {
    l.key(key, true);
    l.key(key, false);
    run(l);
}

fn mouse(l: &mut UiLayer, m: UiMouse) {
    l.mouse(m);
    run(l);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_tween_menu_hovers_after_a_click_opened_a_menu_over_it() {
    let mut l = layer();
    l.tween().expect("tween").open(TweenInfo {
        date: "Morndas".into(),
        level: 7,
        progress: 0.5,
        level_up: false,
    });
    run(&mut l);
    let entry = |l: &mut UiLayer, name: &str| {
        l.tween()
            .expect("tween")
            .menu_mut()
            .clip_center(&format!("_root.TweenMenu_mc.{name}"))
            .expect("entry")
    };
    let (x, y) = entry(&mut l, "ItemsInputRect");
    mouse(&mut l, UiMouse::Move { x, y });
    mouse(&mut l, UiMouse::Down { x, y });
    assert_eq!(
        l.take_tween_events(),
        [TweenEvent::Open(TweenSection::Items)]
    );
    // As the game does: the tween menu hides, the inventory opens, and
    // the button comes up over it.
    l.tween().expect("tween").hide();
    let inventory = ItemMenuKind::Inventory;
    l.item_menu(inventory)
        .expect("inventory")
        .open("Inventory", &[], &info());
    run(&mut l);
    mouse(&mut l, UiMouse::Up { x, y });
    key(&mut l, UiKey::Tab);
    assert_eq!(l.open_item_menu(), None);
    l.tween().expect("tween").show();
    run(&mut l);
    let (x, y) = entry(&mut l, "MagicInputRect");
    mouse(&mut l, UiMouse::Move { x, y });
    key(&mut l, UiKey::Enter);
    assert_eq!(
        l.take_tween_events(),
        [TweenEvent::Open(TweenSection::Magic)]
    );
}

fn info() -> PlayerInfo {
    PlayerInfo {
        encumbrance: 42.0,
        max_encumbrance: 300.0,
        gold: 1000,
        armor: 25.0,
        damage: 7.0,
        health: (100.0, 100.0),
        magicka: (100.0, 100.0),
        stamina: (80.0, 100.0),
    }
}

/// Opens the `kind` menu on two daggers, its item list showing.
fn open(l: &mut UiLayer, kind: ItemMenuKind) {
    let items = [1, 2].map(|id| MenuItem {
        id,
        name: format!("Dagger {id}"),
        count: 1,
        kind: ItemKind::Weapon,
        equipped: Default::default(),
        favorite: false,
        stealing: false,
        in_container: kind != ItemMenuKind::Inventory,
        card: ItemCard::default(),
    });
    let m = l.item_menu(kind).expect("item menu");
    if kind == ItemMenuKind::Barter {
        m.set_barter(
            BarterInfo {
                vendor: "Belethor".into(),
                vendor_gold: 500,
                buy_mult: 3.0,
                sell_mult: 0.33,
                raw_deal: "Sell anyway?".into(),
            },
            &info(),
        );
    }
    m.open("Chest", &items, &info());
    run(l);
}

/// The middle of the list row that shows `text`, in `list` under
/// `InventoryLists_mc`.
fn row(l: &mut UiLayer, kind: ItemMenuKind, list: &str, text: &str) -> (f64, f64) {
    let menu = l.item_menu(kind).expect("item menu").menu_mut();
    for i in 0..32 {
        let row = format!("_root.Menu_mc.InventoryLists_mc.{list}.Entry{i}");
        let shown = menu.get(&format!("{row}.textField.text"));
        if menu.get(&format!("{row}._visible")) != Value::Bool(false)
            && matches!(&shown, Value::String(s) if s.trim().eq_ignore_ascii_case(text))
        {
            return menu.clip_center(&row).expect("row bounds");
        }
    }
    panic!("{list} shows no {text:?}");
}

/// The pointer onto the second dagger's row, the inventory's "All"
/// category chosen first.
fn hover_dagger(l: &mut UiLayer, kind: ItemMenuKind) -> (f64, f64) {
    if kind == ItemMenuKind::Inventory {
        let (x, y) = row(l, kind, "CategoriesList", "All");
        mouse(l, UiMouse::Move { x, y });
        mouse(l, UiMouse::Down { x, y });
        mouse(l, UiMouse::Up { x, y });
    }
    let (x, y) = row(l, kind, "ItemsListHolder.List_mc", "Dagger 2");
    mouse(l, UiMouse::Move { x, y });
    (x, y)
}

fn chosen(kind: ItemMenuKind) -> ItemMenuEvent {
    match kind {
        ItemMenuKind::Inventory => ItemMenuEvent::Use {
            id: 2,
            in_container: false,
            left: false,
        },
        ItemMenuKind::Container => ItemMenuEvent::Take { id: 2, count: 1 },
        ItemMenuKind::Barter => ItemMenuEvent::Buy { id: 2, count: 1 },
        // Its own tests (`magic_menu`).
        ItemMenuKind::Magic | ItemMenuKind::Favorites => unreachable!(),
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_item_menu_closed_by_a_press_on_its_margin_opens_working_again() {
    let mut l = layer();
    for kind in [
        ItemMenuKind::Inventory,
        ItemMenuKind::Container,
        ItemMenuKind::Barter,
    ] {
        for opening in 1..=3 {
            open(&mut l, kind);
            l.take_item_events();
            let (x, y) = hover_dagger(&mut l, kind);
            l.take_item_events();
            mouse(&mut l, UiMouse::Down { x, y });
            mouse(&mut l, UiMouse::Up { x, y });
            assert_eq!(
                l.take_item_events(),
                [(kind, chosen(kind))],
                "{kind:?}, opening {opening}"
            );
            // The left margin closes the menu on the press; the button
            // comes up when no menu takes the input.
            let (x, y) = (10.0, 360.0);
            mouse(&mut l, UiMouse::Move { x, y });
            mouse(&mut l, UiMouse::Down { x, y });
            mouse(&mut l, UiMouse::Up { x, y });
            assert_eq!(l.open_item_menu(), None, "{kind:?}, opening {opening}");
            assert_eq!(l.take_item_events(), [(kind, ItemMenuEvent::Closed)]);
        }
    }
}

/// The barter movie's own rule: its item list catches a click anywhere
/// right of it and above the bottom bar, so a click on empty space there
/// buys the selected item.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_click_right_of_the_barter_list_buys_the_selected_item() {
    let mut l = layer();
    let kind = ItemMenuKind::Barter;
    open(&mut l, kind);
    hover_dagger(&mut l, kind);
    l.take_item_events();
    let (x, y) = (1200.0, 100.0);
    mouse(&mut l, UiMouse::Move { x, y });
    mouse(&mut l, UiMouse::Down { x, y });
    mouse(&mut l, UiMouse::Up { x, y });
    assert_eq!(l.take_item_events(), [(kind, chosen(kind))]);
}
