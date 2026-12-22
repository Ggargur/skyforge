//! What the menus do with a click, on the game's own movies (the tween
//! menu's is in `training_menu`, the books' in `books`, the dialogue
//! menu's exit button in `real_data`). Needs SKYRIM_DATA.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ruffle_render::backend::ViewportDimensions;
use ruffle_render::backend::null::NullRenderer;
use sky_ui::{Menu, UiAssets, UiMouse, Value};
use sky_vfs::Vfs;

fn load(path: &str) -> Menu {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = Vfs::builder()
        .archive(dir.join("Skyrim - Interface.bsa"))
        .build()
        .expect("vfs");
    let null = Box::new(NullRenderer::new(ViewportDimensions {
        width: 1280,
        height: 720,
        scale_factor: 1.0,
    }));
    Menu::load(UiAssets::from_vfs(Arc::new(vfs)), path, null, (1280, 720)).expect("menu")
}

/// The pointer onto `(x, y)` of the clip at `path`, a press and a release,
/// each given to the menu through `send`.
fn click(menu: &mut Menu, path: &str) -> [UiMouse; 3] {
    let (x, y) = menu
        .clip_center(path)
        .unwrap_or_else(|| panic!("{path} has no bounds"));
    eprintln!("click {path} at {x},{y}");
    [
        UiMouse::Move { x, y },
        UiMouse::Down { x, y },
        UiMouse::Up { x, y },
    ]
}

/// The row of the scrolling list at `list` that shows `text` (the rows
/// scroll: which of them holds an item is the movie's).
fn row(menu: &mut Menu, list: &str, text: &str) -> String {
    for i in 0..32 {
        let row = format!("{list}.Entry{i}");
        let shown = menu.get(&format!("{row}.textField.text"));
        if menu.get(&format!("{row}._visible")) != Value::Bool(false)
            && matches!(&shown, Value::String(s) if s.trim().eq_ignore_ascii_case(text))
        {
            return row;
        }
    }
    panic!("{list} shows no {text:?}");
}

macro_rules! click {
    ($menu:expr, $path:expr, $run:expr) => {
        for m in click($menu.menu_mut(), $path) {
            $menu.mouse(m);
            $run(&mut $menu);
        }
    };
}

macro_rules! runner {
    ($kind:ty) => {
        |m: &mut $kind| {
            for _ in 0..10 {
                m.update(Duration::from_millis(33));
            }
        }
    };
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_message_boxs_buttons_take_a_click() {
    let mut m = sky_ui::MessageBox::new(load("interface/messagebox.swf"));
    let run = runner!(sky_ui::MessageBox);
    m.show("The forge is lit.", &["Yes", "No"]);
    run(&mut m);
    click!(m, "_root.MessageMenu.Buttons.Button1", run);
    let answers = m.take_answers();
    assert_eq!(answers.len(), 1, "log: {:?}", m.menu_mut().take_log());
    assert_eq!(answers[0].button, 1);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_level_up_menus_buttons_take_a_click() {
    use sky_ui::{LevelUpChoice, LevelUpMenu};
    let mut m = LevelUpMenu::new(load(sky_ui::level_up_menu::PATH));
    let run = runner!(LevelUpMenu);
    m.open();
    run(&mut m);
    click!(m, "_root.LevelUpMenu_mc.MagickaButton", run);
    assert_eq!(m.take_choices(), [LevelUpChoice::Magicka]);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_training_menus_buttons_take_a_click() {
    use sky_ui::{TrainingEvent, TrainingInfo, TrainingMenu};
    let mut m = TrainingMenu::new(load(sky_ui::training_menu::PATH));
    let run = runner!(TrainingMenu);
    m.open(TrainingInfo {
        skill: "Archery".into(),
        rank: "Journeyman".into(),
        progress: 0.4,
        trained: 2,
        allowed: 5,
        cost: 160,
        gold: 1234,
    });
    run(&mut m);
    click!(m, "_root.TrainingMenuObj.TrainingCard.AcceptButton", run);
    assert_eq!(m.take_events(), [TrainingEvent::Train]);
    click!(m, "_root.TrainingMenuObj.TrainingCard.ExitButton", run);
    assert_eq!(m.take_events(), [TrainingEvent::Closed]);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_dialogue_topic_takes_a_click() {
    use sky_ui::{DialogueEvent, DialogueMenu, DialogueTopic};
    let mut m = DialogueMenu::new(load("interface/dialoguemenu.swf"));
    let run = runner!(DialogueMenu);
    m.open("Hulda");
    m.set_topics(&["Rumors?", "A room.", "Magic?"].map(|t| DialogueTopic {
        text: t.into(),
        new: true,
    }));
    for _ in 0..4 {
        run(&mut m);
    }
    // The selected topic is the one at the middle of the list: the
    // movie's entry 4 holds it, the next one the topic after it.
    // The list scrolls its topics to its middle: the first is selected.
    let entry = row(m.menu_mut(), "_root.DialogueMenu_mc.TopicList", "A room.");
    for _ in 0..2 {
        click!(m, &entry, run);
    }
    let events = m.take_events();
    assert_eq!(
        events,
        [DialogueEvent::Topic(1)],
        "{:?}",
        m.menu_mut().take_log()
    );
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_item_lists_take_a_click() {
    use sky_ui::{
        BarterInfo, ItemCard, ItemKind, ItemMenu, ItemMenuEvent, ItemMenuKind, MenuItem, PlayerInfo,
    };
    let info = PlayerInfo {
        encumbrance: 42.0,
        max_encumbrance: 300.0,
        gold: 1000,
        armor: 25.0,
        damage: 7.0,
        health: (100.0, 100.0),
        magicka: (100.0, 100.0),
        stamina: (80.0, 100.0),
    };
    for kind in [
        ItemMenuKind::Inventory,
        ItemMenuKind::Container,
        ItemMenuKind::Barter,
    ] {
        let mut m = ItemMenu::new(load(kind.path()), kind);
        let run = runner!(ItemMenu);
        if kind == ItemMenuKind::Barter {
            m.set_barter(
                BarterInfo {
                    vendor: "Belethor".into(),
                    vendor_gold: 500,
                    buy_mult: 3.0,
                    sell_mult: 0.33,
                    raw_deal: "Sell anyway?".into(),
                },
                &info,
            );
        }
        let items = [1, 2].map(|id| MenuItem {
            id,
            name: format!("Dagger {id}"),
            count: 1,
            kind: ItemKind::Weapon,
            equipped: false,
            favorite: false,
            stealing: false,
            in_container: kind != ItemMenuKind::Inventory,
            card: ItemCard::default(),
        });
        m.open("Chest", &items, &info);
        for _ in 0..4 {
            run(&mut m);
        }
        let lists = "_root.Menu_mc.InventoryLists_mc";
        // The inventory opens on its categories: "All" first.
        if kind == ItemMenuKind::Inventory {
            let all = row(m.menu_mut(), &format!("{lists}.CategoriesList"), "All");
            click!(m, &all, run);
            run(&mut m);
        }
        m.take_events();
        // The first click highlights the second item, a click on it
        // then chooses it.
        let entry = row(
            m.menu_mut(),
            &format!("{lists}.ItemsListHolder.List_mc"),
            "Dagger 2",
        );
        click!(m, &entry, run);
        run(&mut m);
        let want = match kind {
            ItemMenuKind::Inventory => ItemMenuEvent::Use {
                id: 2,
                in_container: false,
            },
            ItemMenuKind::Container => ItemMenuEvent::Take { id: 2, count: 1 },
            ItemMenuKind::Barter => ItemMenuEvent::Buy { id: 2, count: 1 },
        };
        let mut events = m.take_events();
        if events.is_empty() {
            eprintln!("{kind:?}: selected {:?} after one click", m.selected());
            click!(m, &entry, run);
            events = m.take_events();
        }
        assert_eq!(events, [want], "{kind:?}: {:?}", m.menu_mut().take_log());
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_recipe_takes_a_click() {
    use sky_ui::crafting_menu::PATH;
    use sky_ui::{CraftingEvent, CraftingItem, CraftingKind, CraftingMenu, CraftingView};
    use sky_ui::{ItemCard, ItemKind};
    let mut m = CraftingMenu::new(load(PATH));
    let run = runner!(CraftingMenu);
    let item = |id, name: &str| CraftingItem {
        id,
        name: name.into(),
        count: 1,
        filter: 1,
        kind: ItemKind::Weapon,
        card: ItemCard::default(),
        enabled: true,
        chosen: false,
        extra: Default::default(),
        requirements: Vec::new(),
    };
    m.open(
        CraftingKind::Construct,
        CraftingView {
            items: vec![item(1, "Iron Sword"), item(2, "Iron Dagger")],
            categories: vec![sky_ui::CraftingCategory {
                text: "IRON".into(),
                flag: 1,
            }],
            ..Default::default()
        },
    );
    for _ in 0..4 {
        run(&mut m);
    }
    let lists = "_root.Menu.InventoryLists";
    let iron = row(m.menu_mut(), &format!("{lists}.CategoriesList"), "Iron");
    click!(m, &iron, run);
    run(&mut m);
    m.take_events();
    let entry = row(
        m.menu_mut(),
        &format!("{lists}.ItemsListHolder.List_mc"),
        "Iron Dagger",
    );
    for _ in 0..2 {
        click!(m, &entry, run);
    }
    let events = m.take_events();
    assert!(
        events.contains(&CraftingEvent::Choose { id: 2 }),
        "{events:?}"
    );
}
