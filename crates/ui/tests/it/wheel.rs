//! The mouse wheel over the lists of the game's own movies. Needs
//! SKYRIM_DATA.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ruffle_render::backend::ViewportDimensions;
use ruffle_render::backend::null::NullRenderer;
use sky_ui::{
    CraftingKind, CraftingMenu, DialogueMenu, DialogueTopic, EquipMark, FavoriteEntry, HudState,
    ItemCard, ItemKind, ItemMenu, ItemMenuKind, JournalData, JournalMenu, JournalPage,
    JournalQuest, JournalStat, MagicEntry, MagicSection, MainMenu, Menu, MenuItem, PlayerInfo,
    SaveRow, UiAssets, UiLayer, UiMouse, UiOptions, Value,
};
use sky_vfs::Vfs;

fn assets() -> Arc<UiAssets> {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = Vfs::builder()
        .archive(dir.join("Skyrim - Interface.bsa"))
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

fn items(n: u64) -> Vec<MenuItem> {
    (0..n)
        .map(|id| MenuItem {
            id,
            name: format!("Dagger {id:02}"),
            count: 1,
            kind: ItemKind::Weapon,
            equipped: Default::default(),
            favorite: false,
            stealing: false,
            in_container: false,
            card: ItemCard::default(),
        })
        .collect()
}

macro_rules! settle {
    ($m:expr) => {
        for _ in 0..20 {
            $m.update(Duration::from_millis(33));
        }
    };
}

fn number(v: Value) -> f64 {
    match v {
        Value::Number(n) => n,
        v => panic!("not a number: {v:?}"),
    }
}

/// Three notches down and one up over the list at `list`: what `prop` of
/// it says before, after the three and after the one.
macro_rules! turn {
    ($m:expr, $list:expr, $prop:expr) => {{
        let (x, y) = $m
            .menu_mut()
            .clip_center($list)
            .unwrap_or_else(|| panic!("{} has no bounds", $list));
        $m.mouse(UiMouse::Move { x, y });
        settle!($m);
        let path = format!("{}.{}", $list, $prop);
        let start = number($m.menu_mut().get(&path));
        for _ in 0..3 {
            $m.mouse(UiMouse::Wheel { lines: -1.0 });
            settle!($m);
        }
        let down = number($m.menu_mut().get(&path));
        $m.mouse(UiMouse::Wheel { lines: 1.0 });
        settle!($m);
        let up = number($m.menu_mut().get(&path));
        (start, down, up)
    }};
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_item_and_magic_lists_scroll() {
    let list = "_root.Menu_mc.InventoryLists_mc.ItemsListHolder.List_mc";
    for kind in [
        ItemMenuKind::Inventory,
        ItemMenuKind::Container,
        ItemMenuKind::Barter,
        ItemMenuKind::Magic,
    ] {
        let mut m = ItemMenu::new(load(kind.path()), kind);
        if kind == ItemMenuKind::Magic {
            let spells: Vec<MagicEntry> = (0..40)
                .map(|id| MagicEntry {
                    id,
                    name: format!("Spell {id:02}"),
                    section: MagicSection::Spell(None),
                    mark: EquipMark::None,
                    favorite: false,
                    description: String::new(),
                    card: Default::default(),
                })
                .collect();
            m.open_magic(&spells, &PlayerInfo::default());
        } else {
            let mut all = items(40);
            for i in &mut all {
                i.in_container = kind != ItemMenuKind::Inventory;
            }
            m.open("Chest", &all, &PlayerInfo::default());
        }
        settle!(m);
        // Into the item list (the container and barter menus are there).
        // (The magic menu has its list on the left.)
        let keys: &[sky_ui::UiKey] = match kind {
            ItemMenuKind::Inventory => &[sky_ui::UiKey::Right],
            ItemMenuKind::Magic => &[sky_ui::UiKey::Left],
            _ => &[],
        };
        for &key in keys {
            m.key(key, true);
            m.key(key, false);
            settle!(m);
        }
        let (start, down, up) = turn!(m, list, "scrollPosition");
        assert_eq!((down - start, up - down), (3.0, -1.0), "{kind:?}");
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_favourites_list_scrolls() {
    let kind = ItemMenuKind::Favorites;
    let mut m = ItemMenu::new(load(kind.path()), kind);
    let entries: Vec<FavoriteEntry> = (0..20)
        .map(|id| FavoriteEntry {
            id,
            name: format!("Spell {id:02}"),
            mark: EquipMark::None,
            hotkey: None,
        })
        .collect();
    m.open_favorites(&entries);
    settle!(m);
    let (start, down, up) = turn!(m, "_root.MenuHolder.Menu_mc.List_mc", "selectedIndex");
    assert_eq!((down - start, up - down), (3.0, -1.0));
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_journals_quest_and_save_lists_scroll() {
    const PAGE: &str = "_root.QuestJournalFader.Menu_mc";
    let data = JournalData {
        quests: (0..40)
            .map(|id| JournalQuest {
                id,
                name: format!("Quest {id:02}"),
                kind: 1,
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let mut m = JournalMenu::new(load(sky_ui::journal_menu::PATH));
    m.open(JournalPage::Quests, data);
    settle!(m);
    let list = format!("{PAGE}.QuestsFader.Page_mc.TitleList");
    let (start, down, up) = turn!(m, &list, "scrollPosition");
    assert_eq!((down - start, up - down), (3.0, -1.0), "quests");

    let mut m = JournalMenu::new(load(sky_ui::journal_menu::PATH));
    m.open(JournalPage::System, JournalData::default());
    settle!(m);
    // LOAD.
    for key in [
        sky_ui::UiKey::Down,
        sky_ui::UiKey::Down,
        sky_ui::UiKey::Enter,
    ] {
        m.key(key, true);
        m.key(key, false);
        settle!(m);
    }
    let rows: Vec<SaveRow> = (0..60)
        .map(|n| SaveRow {
            text: format!("save {n}"),
            ..Default::default()
        })
        .collect();
    m.set_saves(&rows);
    settle!(m);
    let list = format!("{PAGE}.SystemFader.Page_mc.SaveLoadListHolder.List_mc");
    let (start, down, up) = turn!(m, &list, "scrollPosition");
    assert_eq!((down - start, up - down), (3.0, -1.0), "saves");
}

/// As many lines as the general stats have.
const NAMES: [&str; 28] = ["Books Read"; 28];

/// The general stats are longer than the list: the tab clicked from the
/// quests page, the wheel scrolls them, and they are still there after a
/// look at another page.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_journals_stats_scroll_after_a_click_on_their_tab() {
    const MENU: &str = "_root.QuestJournalFader.Menu_mc";
    let data = JournalData {
        stats: NAMES
            .iter()
            .map(|&name| JournalStat {
                name,
                value: Some(1),
                category: 0,
            })
            .collect(),
        ..Default::default()
    };
    let mut m = JournalMenu::new(load(sky_ui::journal_menu::PATH));
    m.open(JournalPage::Quests, data);
    settle!(m);
    assert!(m.menu_mut().click(&format!("{MENU}.StatsTab")));
    settle!(m);
    let list = format!("{MENU}.StatsFader.Page_mc._StatsList");
    let (start, down, up) = turn!(m, &list, "scrollPosition");
    assert_eq!((down - start, up - down), (3.0, -1.0));
    for tab in ["SystemTab", "StatsTab"] {
        assert!(m.menu_mut().click(&format!("{MENU}.{tab}")));
        settle!(m);
    }
    let count = m.menu_mut().get(&format!("{list}.EntriesA.length"));
    assert_eq!(count, sky_ui::Value::Number(28.0));
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_main_menus_save_list_scrolls() {
    let mut m = MainMenu::new(load(sky_ui::main_menu::PATH));
    m.show(true);
    settle!(m);
    // Continue, New, Load: the list of saves.
    for key in [
        sky_ui::UiKey::Down,
        sky_ui::UiKey::Down,
        sky_ui::UiKey::Enter,
    ] {
        m.key(key, true);
        m.key(key, false);
        settle!(m);
    }
    let rows: Vec<SaveRow> = (0..60)
        .map(|n| SaveRow {
            text: format!("save {n}"),
            ..Default::default()
        })
        .collect();
    m.set_saves(&rows);
    settle!(m);
    let list = "_root.MenuHolder.Menu_mc.SaveLoadListHolder.List_mc";
    let (start, down, up) = turn!(m, list, "scrollPosition");
    assert_eq!((down - start, up - down), (3.0, -1.0));
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_long_dialogue_list_scrolls() {
    let mut m = DialogueMenu::new(load("interface/dialoguemenu.swf"));
    m.open("Hulda");
    let topics: Vec<DialogueTopic> = (0..20)
        .map(|n| DialogueTopic {
            text: format!("Topic {n}"),
            new: true,
        })
        .collect();
    m.set_topics(&topics);
    settle!(m);
    settle!(m);
    let (start, down, up) = turn!(m, "_root.DialogueMenu_mc.TopicList", "selectedIndex");
    assert_eq!((down - start, up - down), (3.0, -1.0));
}

/// Through the layer: a notch is a row whatever turns it, nothing turned
/// before the menu opened reaches it, and a closed menu takes none.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_layer_sends_the_wheel_to_the_menu_in_front() {
    let mut ui = UiLayer::new(assets(), None, (1280, 720), UiOptions::default());
    let state = HudState::default();
    macro_rules! run {
        () => {
            for _ in 0..20 {
                ui.update(Duration::from_millis(33), &state);
            }
        };
    }
    ui.wheel(0.75);
    ui.wheel(-20.0);
    run!();
    let kind = ItemMenuKind::Inventory;
    ui.item_menu(kind)
        .expect("menu")
        .open("", &items(40), &PlayerInfo::default());
    run!();
    for key in [true, false] {
        ui.key(sky_ui::UiKey::Right, key);
    }
    run!();
    let list = "_root.Menu_mc.InventoryLists_mc.ItemsListHolder.List_mc";
    let at = |ui: &mut UiLayer, path: &str| {
        number(
            ui.item_menu(kind)
                .unwrap()
                .menu_mut()
                .get(&format!("{path}.scrollPosition")),
        )
    };
    let (x, y) = ui
        .item_menu(kind)
        .unwrap()
        .menu_mut()
        .clip_center(list)
        .expect("list");
    ui.mouse(UiMouse::Move { x, y });
    run!();
    let start = at(&mut ui, list);
    ui.wheel(-0.5);
    assert_eq!(at(&mut ui, list), start);
    ui.wheel(-0.5);
    assert_eq!(at(&mut ui, list) - start, 1.0);
    // A wheel spun freely in one frame.
    run!();
    for _ in 0..100 {
        ui.wheel(-1.0);
    }
    run!();
    assert_eq!(at(&mut ui, list) - start, 9.0);
}

/// The craft list at the forge.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_crafting_list_scrolls() {
    use sky_ui::{CraftingCategory, CraftingItem, CraftingView};
    let view = CraftingView {
        title: "Crafting".into(),
        categories: vec![CraftingCategory {
            text: "IRON".into(),
            flag: 1,
        }],
        items: (0..40)
            .map(|id| CraftingItem {
                id,
                name: format!("Iron {id:02}"),
                count: 1,
                kind: ItemKind::Weapon,
                filter: 1,
                enabled: true,
                chosen: false,
                card: ItemCard::default(),
                requirements: Vec::new(),
                extra: Default::default(),
            })
            .collect(),
        ..Default::default()
    };
    let mut m = CraftingMenu::new(load("interface/craftingmenu.swf"));
    m.open(CraftingKind::Construct, view);
    settle!(m);
    m.key(sky_ui::UiKey::Right, true);
    m.key(sky_ui::UiKey::Right, false);
    settle!(m);
    let list = "_root.Menu.InventoryLists.ItemsListHolder.List_mc";
    let (start, down, up) = turn!(m, list, "scrollPosition");
    assert_eq!((down - start, up - down), (3.0, -1.0));
}
