//! The vanilla inventory and container menus. Needs SKYRIM_DATA (a
//! Skyrim SE Data dir); the pictures go to the target's temporary dir.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sky_ui::{
    ItemCard, ItemKind, ItemMenu, ItemMenuEvent, ItemMenuKind, Menu, MenuItem, PlayerInfo,
    UiAssets, UiKey, Value,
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

fn item(id: u64, name: &str, count: u32, kind: ItemKind, card: ItemCard) -> MenuItem {
    MenuItem {
        id,
        name: name.into(),
        count,
        kind,
        equipped: false,
        favorite: false,
        stealing: false,
        in_container: false,
        card,
    }
}

fn sample_items(container: bool) -> Vec<MenuItem> {
    let mut v = vec![
        MenuItem {
            equipped: true,
            ..item(
                1,
                "Iron Sword",
                1,
                ItemKind::Weapon,
                ItemCard {
                    value: 25,
                    weight: 9.0,
                    damage: Some(7.0),
                    ..Default::default()
                },
            )
        },
        item(
            2,
            "Iron Armor",
            1,
            ItemKind::Apparel,
            ItemCard {
                value: 125,
                weight: 30.0,
                armor: Some(25.0),
                ..Default::default()
            },
        ),
        item(
            3,
            "Potion of Minor Healing",
            3,
            ItemKind::Potion,
            ItemCard {
                value: 17,
                weight: 0.5,
                effects: "Restore 25 points of Health.".into(),
                ..Default::default()
            },
        ),
        item(4, "Iron Arrow", 24, ItemKind::Ammo, ItemCard::default()),
    ];
    if container {
        v.push(MenuItem {
            in_container: true,
            stealing: true,
            ..item(
                11,
                "Gold",
                41,
                ItemKind::Misc,
                ItemCard {
                    value: 1,
                    ..Default::default()
                },
            )
        });
        v.push(MenuItem {
            in_container: true,
            ..item(
                12,
                "Steel Dagger",
                1,
                ItemKind::Weapon,
                ItemCard {
                    value: 18,
                    weight: 2.5,
                    damage: Some(5.0),
                    ..Default::default()
                },
            )
        });
    }
    v
}

fn player_info() -> PlayerInfo {
    PlayerInfo {
        encumbrance: 42.0,
        max_encumbrance: 300.0,
        gold: 125,
        armor: 25.0,
        damage: 7.0,
        health: (100.0, 100.0),
        magicka: (100.0, 100.0),
        stamina: (80.0, 100.0),
    }
}

/// Opens an item menu on the sample items, runs `steps`, draws it to
/// `png_name` and returns what the player did.
fn draw_item_menu(
    kind: ItemMenuKind,
    steps: impl FnOnce(&mut ItemMenu),
    png_name: &str,
) -> Vec<ItemMenuEvent> {
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    let ui = sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue);
    let (renderer, texture) = ui.renderer((1280, 720)).expect("renderer");
    let path = match kind {
        ItemMenuKind::Inventory => "interface/inventorymenu.swf",
        ItemMenuKind::Container => "interface/containermenu.swf",
    };
    let menu = Menu::load(assets(), path, renderer, (1280, 720)).expect("menu");
    let mut m = ItemMenu::new(menu, kind);
    let t = Instant::now();
    m.open(
        "Chest",
        &sample_items(kind == ItemMenuKind::Container),
        &player_info(),
    );
    eprintln!("open took {:?}", t.elapsed());
    steps(&mut m);
    m.menu_mut().render();
    let t = texture.lock().unwrap().clone();
    let rgba = sky_ui::gpu::read_rgba(&gpu.device, &gpu.queue, &t).expect("read");
    let out: Vec<u8> = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| {
            let a = u32::from(p[3]);
            let over = |c: u8| (u32::from(c) + 96 * (255 - a) / 255).min(255) as u8;
            [over(p[0]), over(p[1]), over(p[2])]
        })
        .collect();
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let f = std::fs::File::create(dir.join(png_name)).unwrap();
    let mut e = png::Encoder::new(std::io::BufWriter::new(f), 1280, 720);
    e.set_color(png::ColorType::Rgb);
    e.write_header().unwrap().write_image_data(&out).unwrap();
    eprintln!("wrote {}", dir.join(png_name).display());
    let log = m.menu_mut().take_log();
    eprintln!("log: {log:?}");
    m.take_events()
}

fn run_menu(m: &mut ItemMenu, frames: usize) {
    for _ in 0..frames {
        m.update(Duration::from_millis(16));
    }
}

fn press(m: &mut ItemMenu, key: UiKey) {
    m.key(key, true);
    run_menu(m, 2);
    m.key(key, false);
    run_menu(m, 2);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_inventory_menu_lists_items_and_equips_the_one_chosen() {
    let events = draw_item_menu(
        ItemMenuKind::Inventory,
        |m| {
            run_menu(m, 40);
            // "All", then into the item list: the second item.
            press(m, UiKey::Down);
            press(m, UiKey::Right);
            run_menu(m, 30);
            press(m, UiKey::Down);
            run_menu(m, 30);
            eprintln!("selected {:?}", m.selected());
            press(m, UiKey::Enter);
            run_menu(m, 10);
            press(m, UiKey::Up);
            run_menu(m, 60);
            // The card and the bar show the sword and the player.
            let card = "_root.Menu_mc.ItemCardFadeHolder_mc.ItemCard_mc";
            let bar = "_root.Menu_mc.BottomBar_mc.PlayerInfoCard_mc";
            for (path, want) in [
                (format!("{card}.ItemName.text"), "IRON SWORD"),
                (format!("{card}.WeaponDamageValue.text"), "7"),
                (format!("{card}.ItemWeightText.text"), "9"),
                (format!("{card}.ItemValueText.text"), "25"),
                (format!("{bar}.CarryWeightValue.text"), "42/300"),
                (format!("{bar}.PlayerGoldValue.text"), "125"),
            ] {
                assert_eq!(
                    m.menu_mut().get(&path),
                    Value::String(want.into()),
                    "{path}"
                );
            }
            assert_eq!(m.selected(), Some(0));
        },
        "inventory_menu.png",
    );
    eprintln!("events {events:?}");
    assert!(events.contains(&ItemMenuEvent::Use { id: 4 }), "{events:?}");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_container_menu_takes_stores_and_takes_all() {
    let events = draw_item_menu(
        ItemMenuKind::Container,
        |m| {
            run_menu(m, 40);
            // The container's side opens with its first item.
            eprintln!("selected {:?}", m.selected());
            press(m, UiKey::Down);
            press(m, UiKey::Enter);
            run_menu(m, 10);
            press(m, UiKey::Letter('r'));
            run_menu(m, 10);
            // Back to the categories, down to the player's "All", in.
            press(m, UiKey::Left);
            run_menu(m, 20);
            press(m, UiKey::Down);
            press(m, UiKey::Down);
            press(m, UiKey::Right);
            run_menu(m, 20);
            eprintln!("selected {:?}", m.selected());
            // The player's side: Enter equips, R stores.
            press(m, UiKey::Enter);
            run_menu(m, 10);
            press(m, UiKey::Letter('r'));
            run_menu(m, 30);
            run_menu(m, 30);
        },
        "container_menu.png",
    );
    eprintln!("events {events:?}");
    assert_eq!(
        events,
        [
            ItemMenuEvent::Take { id: 12, count: 1 },
            ItemMenuEvent::TakeAll,
            ItemMenuEvent::Use { id: 1 },
            ItemMenuEvent::Store { id: 1, count: 1 },
        ]
    );
}
