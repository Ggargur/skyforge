//! Mods' menus under the script budget, with the base game's movies.
//! Needs SKYRIM_DATA (a Skyrim SE Data dir); run in release:
//!
//! ```sh
//! cargo test -p sky-ui --release --test modded_menus -- --ignored --nocapture
//! ```

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sky_ui::{
    CraftingCategory, CraftingItem, CraftingKind, CraftingView, DialogueTopic, HudState, ItemCard,
    ItemKind, ItemMenuKind, LockInfo, MenuItem, MenuOrigin, PlayerInfo, Requirement, ScriptBudget,
    UiAssets, UiKey, UiLayer, UiOptions,
};
use sky_vfs::Vfs;

/// The heap cap counts allocations as the game does.
#[global_allocator]
static HEAP: sky_ui::CountingAlloc = sky_ui::CountingAlloc;

fn interface() -> Arc<Vfs> {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    Arc::new(
        Vfs::builder()
            .archive(dir.join("Skyrim - Interface.bsa"))
            .build()
            .expect("vfs"),
    )
}

/// The base game's menus, each taken for a mod's: the "base game's"
/// files given for comparison differ by a byte, so every menu runs as a
/// mod's would, under the budget.
fn every_menu_a_mods() -> Arc<UiAssets> {
    let vfs = interface();
    let other = Arc::clone(&vfs);
    UiAssets::with_vanilla(
        move |p| vfs.read(p).ok().map(|d| d.into_owned()),
        move |p| {
            other.read(p).ok().map(|d| {
                let mut d = d.into_owned();
                if p.ends_with(".swf") {
                    d.push(0);
                }
                d
            })
        },
    )
}

fn items(n: u64) -> Vec<MenuItem> {
    let kinds = [
        ItemKind::Weapon,
        ItemKind::Apparel,
        ItemKind::Potion,
        ItemKind::Ingredient,
        ItemKind::Book,
        ItemKind::Misc,
    ];
    (0..n)
        .map(|i| MenuItem {
            id: i,
            name: format!("Item {i}"),
            count: 1 + (i % 5) as u32,
            kind: kinds[(i % kinds.len() as u64) as usize],
            equipped: i == 0,
            favorite: i % 7 == 0,
            stealing: false,
            in_container: i % 2 == 1,
            card: ItemCard {
                value: 10,
                weight: 1.0,
                ..Default::default()
            },
        })
        .collect()
}

/// A bench's view: `n` items in four categories, each needing two parts.
fn bench(n: u64) -> CraftingView {
    let categories = (0..4)
        .map(|i| CraftingCategory {
            text: format!("Category {i}"),
            flag: 1 << i,
        })
        .collect();
    let items = (0..n)
        .map(|i| CraftingItem {
            id: i,
            name: format!("Item {i}"),
            count: 1,
            kind: ItemKind::Weapon,
            filter: 1 << (i % 4),
            enabled: i % 3 != 0,
            chosen: false,
            card: ItemCard {
                value: 25,
                weight: 9.0,
                damage: Some(7.0),
                ..Default::default()
            },
            requirements: vec![
                Requirement {
                    name: "Iron Ingot".into(),
                    needed: 1,
                    have: 3,
                },
                Requirement {
                    name: "Leather Strips".into(),
                    needed: 1,
                    have: 2,
                },
            ],
            extra: Default::default(),
        })
        .collect();
    CraftingView {
        title: "Crafting".into(),
        description: "Choose an item to create".into(),
        categories,
        items,
        buttons: [
            "Create".into(),
            "Exit".into(),
            String::new(),
            "Craft".into(),
        ],
        can_craft: true,
        requirements_title: "Requirements".into(),
        skill: Some(("Smithing".into(), 15, 40.0)),
        ..Default::default()
    }
}

fn run(l: &mut UiLayer, frames: usize, state: &HudState) {
    for _ in 0..frames {
        l.update(Duration::from_millis(16), state);
    }
}

/// Every base game menu, run as a mod's under the game's budget and
/// used as the game uses it, is never stopped; prints what one call
/// took at most, which the budget is set far above.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_base_games_menus_run_as_mods_are_never_stopped_by_the_budget() {
    let mut l = UiLayer::new(every_menu_a_mods(), None, (1280, 720), UiOptions::default());
    let statuses = l.statuses();
    assert!(statuses.len() >= 7, "{statuses:?}");
    assert!(
        statuses.iter().all(|s| s.origin == MenuOrigin::Mod),
        "{statuses:?}"
    );
    let mut state = HudState::default();
    for i in 0..300 {
        state.heading = i as f32;
        state.health = 0.5 + 0.5 * ((i as f32) * 0.05).sin();
        state.crosshair = (i % 60 < 30).then(|| sky_ui::CrosshairTarget {
            text: "Open Breezehome".into(),
            owned: false,
        });
        if i % 50 == 0 {
            l.notify("Iron Sword added");
        }
        l.update(Duration::from_millis(16), &state);
    }
    // Message boxes, answered.
    for t in ["The forge is lit.", "Second", "Third"] {
        l.message(t, &["Yes", "No"]);
    }
    for _ in 0..3 {
        run(&mut l, 10, &state);
        l.key(UiKey::Enter, true);
        l.key(UiKey::Enter, false);
    }
    run(&mut l, 10, &state);
    assert_eq!(l.take_answers().len(), 3);
    // Dialogue.
    let d = l.dialogue().expect("dialogue");
    d.open("Hulda");
    d.subtitle("If it's work you need, how about chopping up some wood?");
    let topics: Vec<DialogueTopic> = (0..20)
        .map(|i| DialogueTopic {
            text: format!("Topic {i}"),
            new: i % 2 == 0,
        })
        .collect();
    d.set_topics(&topics);
    run(&mut l, 30, &state);
    l.key(UiKey::Down, true);
    l.key(UiKey::Down, false);
    run(&mut l, 10, &state);
    l.dialogue().unwrap().close();
    // The item menus, on a large inventory.
    let info = PlayerInfo {
        encumbrance: 42.0,
        max_encumbrance: 300.0,
        gold: 125,
        ..Default::default()
    };
    let many = items(400);
    let item_kinds = [
        ItemMenuKind::Inventory,
        ItemMenuKind::Container,
        ItemMenuKind::Barter,
    ];
    for _ in 0..3 {
        for kind in item_kinds {
            l.item_menu(kind)
                .expect("item menu")
                .open("Chest", &many, &info);
            run(&mut l, 30, &state);
            for key in [
                UiKey::Down,
                UiKey::Down,
                UiKey::Enter,
                UiKey::Up,
                UiKey::Right,
            ] {
                l.key(key, true);
                l.key(key, false);
                run(&mut l, 5, &state);
            }
            l.item_menu(kind).unwrap().set_items(&many[..300], &info);
            run(&mut l, 10, &state);
            l.item_menu(kind).unwrap().close();
            run(&mut l, 30, &state);
        }
    }
    // Lockpicking and the book bar.
    let lock = LockInfo {
        skill: 25,
        percent: 40.0,
        level: "Adept".into(),
        picks_left: 12,
    };
    l.lockpicking().expect("lockpicking").open(&lock);
    run(&mut l, 30, &state);
    l.lockpicking().unwrap().close();
    // The crafting menu at every bench, the HUD in its crafting mode.
    let view = bench(200);
    for kind in [
        CraftingKind::Construct,
        CraftingKind::Smithing,
        CraftingKind::Enchanting,
        CraftingKind::Alchemy,
    ] {
        l.crafting()
            .expect("crafting menu")
            .open(kind, view.clone());
        run(&mut l, 30, &state);
        for key in [UiKey::Down, UiKey::Enter, UiKey::Down, UiKey::Down] {
            l.key(key, true);
            l.key(key, false);
            run(&mut l, 5, &state);
        }
        l.notify("Iron Dagger created");
        let mut fewer = view.clone();
        fewer.items.truncate(150);
        l.crafting().unwrap().update_view(fewer);
        run(&mut l, 10, &state);
        l.crafting().unwrap().close();
        run(&mut l, 10, &state);
    }
    if l.open_book("<p>A page.</p>", false, Some(false)).is_some() {
        run(&mut l, 30, &state);
        l.close_book();
    }
    run(&mut l, 10, &state);

    eprintln!("menu, most actions in one call, most heap growth in one call");
    for s in l.statuses() {
        let p = s.peaks.unwrap_or_default();
        eprintln!(
            "{:<34} {:>9} {:>8.2} MiB",
            s.path,
            p.actions,
            p.heap as f64 / (1 << 20) as f64,
        );
    }
    for s in l.statuses() {
        assert_eq!(s.origin, MenuOrigin::Mod, "{s:?}");
        assert_eq!(s.stopped, None, "{s:?}");
        let p = s.peaks.expect("a budget");
        // A wide margin under the budget.
        assert!(p.actions * 10 < ScriptBudget::MOD.actions, "{s:?}");
        assert!(p.heap * 10 < ScriptBudget::MOD.heap as i64, "{s:?}");
    }
}

/// What the budget costs: the HUD's frame time run as a mod's and as
/// the base game's (printed; the check is loose for loaded machines).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_budget_costs_little_per_frame() {
    let time = |assets: Arc<UiAssets>| {
        let mut l = UiLayer::new(assets, None, (1280, 720), UiOptions::default());
        let mut state = HudState::default();
        run(&mut l, 60, &state);
        let t = Instant::now();
        for i in 0..6000 {
            state.heading = i as f32;
            if i % 60 == 0 {
                l.notify("Iron Sword added");
            }
            l.update(Duration::from_millis(16), &state);
        }
        (t.elapsed() / 6000, l.origins().0)
    };
    let vfs = interface();
    let (base, o) = time(UiAssets::from_vfs(vfs));
    assert_eq!(o, Some(MenuOrigin::Base));
    let (modded, o) = time(every_menu_a_mods());
    assert_eq!(o, Some(MenuOrigin::Mod));
    eprintln!("ui update per frame: base game's {base:?}, as a mod's {modded:?}");
    assert!(
        modded < base * 3 + Duration::from_millis(1),
        "{base:?} {modded:?}"
    );
}
