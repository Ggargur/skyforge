//! The vanilla inventory, container and barter menus. Needs SKYRIM_DATA (a
//! Skyrim SE Data dir); the pictures go to the target's temporary dir.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sky_ui::{
    BarterInfo, ItemCard, ItemKind, ItemMenu, ItemMenuEvent, ItemMenuKind, Menu, MenuItem,
    PlayerInfo, UiAssets, UiKey, Value,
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
        equipped: Default::default(),
        favorite: false,
        stealing: false,
        in_container: false,
        card,
    }
}

fn sample_items(container: bool) -> Vec<MenuItem> {
    let mut v = vec![
        MenuItem {
            equipped: sky_ui::EquipMark::Voice,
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

/// The sample items, the container's gold left out (a vendor's gold is
/// its purse, not for sale).
fn barter_items() -> Vec<MenuItem> {
    sample_items(true)
        .into_iter()
        .filter(|i| i.id != 11)
        .map(|i| MenuItem {
            stealing: false,
            ..i
        })
        .collect()
}

fn barter_info() -> BarterInfo {
    BarterInfo {
        vendor: "Belethor".into(),
        vendor_gold: 5,
        buy_mult: 3.0,
        sell_mult: 0.33,
        raw_deal: "Belethor cannot pay that much. Sell anyway?".into(),
    }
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
    let menu = Menu::load(assets(), kind.path(), renderer, (1280, 720)).expect("menu");
    let mut m = ItemMenu::new(menu, kind);
    let t = Instant::now();
    let (title, items) = match kind {
        ItemMenuKind::Inventory => ("Chest", sample_items(false)),
        ItemMenuKind::Container => ("Chest", sample_items(true)),
        ItemMenuKind::Barter => {
            m.set_barter(barter_info(), &player_info());
            ("Belethor", barter_items())
        }
        // Its own tests (`magic_menu`).
        ItemMenuKind::Magic | ItemMenuKind::Favorites => unreachable!(),
    };
    m.open(title, &items, &player_info());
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

/// The texts the player reads on the bottom bar (its labels and its
/// buttons, which the movie sets at run time) and the category list:
/// none is a raw `$` key (#141).
fn shown_texts(m: &mut ItemMenu) -> Vec<String> {
    let bar = "_root.Menu_mc.BottomBar_mc";
    let card = format!("{bar}.PlayerInfoCard_mc");
    let mut paths: Vec<String> = [
        "CarryWeightLabel",
        "PlayerGoldLabel",
        "VendorGoldLabel",
        "ArmorRatingLabel",
        "DamageLabel",
    ]
    .iter()
    .map(|l| format!("{card}.{l}.text"))
    .collect();
    paths.extend((0..8).map(|i| format!("{bar}.Buttons.{i}.textField.text")));
    paths.extend(
        (0..20)
            .map(|i| format!("_root.Menu_mc.InventoryLists_mc.CategoriesList.entryList.{i}.text")),
    );
    let mut out = Vec::new();
    for p in paths {
        if let Value::String(s) = m.menu_mut().get(&p) {
            eprintln!("{p} = {s:?}");
            out.push(s);
        }
    }
    out
}

fn assert_translated(m: &mut ItemMenu) {
    let texts = shown_texts(m);
    assert!(texts.len() >= 4, "{texts:?}");
    let raw: Vec<&String> = texts
        .iter()
        .filter(|t| t.trim_start().starts_with('$'))
        .collect();
    assert!(raw.is_empty(), "untranslated: {raw:?}");
}

/// The item card's labels (each item kind shows its own): the ones the
/// card shows read as text, none a raw `$` key (#145).
fn card_labels(m: &mut ItemMenu) -> Vec<(String, String)> {
    let card = "_root.Menu_mc.ItemCardFadeHolder_mc.ItemCard_mc";
    let mut out = Vec::new();
    for l in [
        "WeaponDamageLabel",
        "WeaponWeightLabel",
        "WeaponValueLabel",
        "ApparelArmorLabel",
        "ApparelWeightLabel",
        "ApparelValueLabel",
        "PotionWeightLabel",
        "PotionValueLabel",
        "MiscWeightLabel",
        "MiscValueLabel",
    ] {
        let path = format!("{card}.{l}");
        if m.menu_mut().get(&format!("{path}._visible")) != Value::Bool(true) {
            continue;
        }
        if let Value::String(s) = m.menu_mut().get(&format!("{path}.text")) {
            out.push((l.to_owned(), s));
        }
    }
    eprintln!("card labels: {out:?}");
    out
}

fn assert_card_labels(m: &mut ItemMenu, want: &[&str]) {
    let labels = card_labels(m);
    for (l, t) in &labels {
        assert!(!t.trim().is_empty(), "{l} is empty");
        assert!(!t.trim_start().starts_with('$'), "{l} untranslated: {t:?}");
    }
    let shown: Vec<String> = labels
        .iter()
        .map(|(_, t)| t.trim().to_uppercase())
        .collect();
    for w in want {
        assert!(shown.iter().any(|s| s == w), "no {w} label: {labels:?}");
    }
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
            assert_translated(m);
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
            assert_card_labels(m, &["DAMAGE", "WEIGHT"]);
        },
        "inventory_menu.png",
    );
    eprintln!("events {events:?}");
    assert!(
        events.contains(&ItemMenuEvent::Use {
            id: 4,
            in_container: false,
            left: false,
        }),
        "{events:?}"
    );
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_container_menu_takes_stores_and_takes_all() {
    let events = draw_item_menu(
        ItemMenuKind::Container,
        |m| {
            run_menu(m, 40);
            assert_translated(m);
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
            ItemMenuEvent::Use {
                id: 1,
                in_container: false,
                left: false,
            },
            ItemMenuEvent::Store { id: 1, count: 1 },
        ]
    );
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_barter_menu_buys_and_sells_at_the_vendors_prices() {
    let mut first = Vec::new();
    let mut asked = Vec::new();
    let events = draw_item_menu(
        ItemMenuKind::Barter,
        |m| {
            run_menu(m, 40);
            assert_translated(m);
            let card = "_root.Menu_mc.ItemCardFadeHolder_mc.ItemCard_mc";
            let bar = "_root.Menu_mc.BottomBar_mc.PlayerInfoCard_mc";
            // The vendor's side opens with its dagger, at its price (the
            // movie multiplies the value by the buy multiplier).
            for (path, want) in [
                (format!("{card}.ItemName.text"), "STEEL DAGGER"),
                (format!("{card}.ItemValueText.text"), "54"),
                (format!("{bar}.PlayerGoldValue.text"), "125"),
                (format!("{bar}.VendorGoldValue.text"), "5"),
                (format!("{bar}.VendorGoldLabel.text"), "Belethor Gold"),
            ] {
                assert_eq!(
                    m.menu_mut().get(&path),
                    Value::String(want.into()),
                    "{path}"
                );
            }
            press(m, UiKey::Enter);
            run_menu(m, 20);
            first = m.take_events();
            // To the player's "All": the sword sells for 25 x 0.33, more
            // than Belethor has, so the menu asks first; yes.
            press(m, UiKey::Left);
            run_menu(m, 20);
            press(m, UiKey::Down);
            press(m, UiKey::Right);
            run_menu(m, 20);
            assert_eq!(
                m.menu_mut().get(&format!("{card}.ItemValueText.text")),
                Value::String("8".into())
            );
            press(m, UiKey::Enter);
            run_menu(m, 20);
            asked = m.take_events();
            press(m, UiKey::Enter);
            run_menu(m, 10);
            // The game makes the trade and shows the lists and purses
            // after it: the question gives way to the card.
            let sold: Vec<MenuItem> = barter_items().into_iter().filter(|i| i.id != 1).collect();
            let info = PlayerInfo {
                gold: 130,
                ..player_info()
            };
            m.set_barter(
                BarterInfo {
                    vendor_gold: 0,
                    ..barter_info()
                },
                &info,
            );
            m.set_items(&sold, &info);
            run_menu(m, 30);
            assert_eq!(
                m.menu_mut().get(&format!("{bar}.VendorGoldValue.text")),
                Value::String("0".into())
            );
        },
        "barter_menu.png",
    );
    eprintln!("{first:?} {asked:?} {events:?}");
    assert_eq!(first, [ItemMenuEvent::Buy { id: 12, count: 1 }]);
    assert!(asked.is_empty(), "sold without asking");
    assert_eq!(events, [ItemMenuEvent::Sell { id: 1, count: 1 }]);
}

/// #141: Tab, Escape and the inventory key leave the container, barter
/// and inventory menus, and a closed menu opens again.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn tab_escape_and_i_leave_the_item_menus() {
    for kind in [
        ItemMenuKind::Container,
        ItemMenuKind::Barter,
        ItemMenuKind::Inventory,
    ] {
        for (key, name) in [
            (UiKey::Tab, "tab"),
            (UiKey::Escape, "escape"),
            (UiKey::Letter('i'), "i"),
        ] {
            let mut closed = false;
            let png = format!("close_{kind:?}_{name}.png").to_lowercase();
            draw_item_menu(
                kind,
                |m| {
                    run_menu(m, 40);
                    assert!(m.is_open());
                    press(m, key);
                    run_menu(m, 60);
                    closed = !m.is_open() && m.take_events().contains(&ItemMenuEvent::Closed);
                    // Open again: the lists come back.
                    let items = sample_items(kind != ItemMenuKind::Inventory);
                    m.open("Chest", &items, &player_info());
                    run_menu(m, 40);
                    assert!(m.is_open());
                },
                &png,
            );
            assert!(closed, "{kind:?} did not close on {name}");
        }
    }
}

/// An item menu drawn frame by frame, to compare openings.
struct Screen {
    gpu: sky_render::Gpu,
    texture: sky_ui::UiTexture,
    menu: ItemMenu,
}

impl Screen {
    fn new(kind: ItemMenuKind) -> Screen {
        let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
        let ui = sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue);
        let (renderer, texture) = ui.renderer((1280, 720)).expect("renderer");
        let menu = Menu::load(assets(), kind.path(), renderer, (1280, 720)).expect("menu");
        let mut menu = ItemMenu::new(menu, kind);
        if kind == ItemMenuKind::Barter {
            menu.set_barter(barter_info(), &player_info());
        }
        Screen { gpu, texture, menu }
    }

    fn open(&mut self, items: &[MenuItem]) {
        self.menu.take_down();
        run_menu(&mut self.menu, 5);
        match self.menu.kind() {
            ItemMenuKind::Magic => self.menu.open_magic(&[], &player_info()),
            _ => self.menu.open("Chest", items, &player_info()),
        }
        run_menu(&mut self.menu, 60);
    }

    fn pixels(&mut self) -> Vec<u8> {
        self.menu.menu_mut().render();
        let texture = self.texture.lock().unwrap().clone();
        sky_ui::gpu::read_rgba(&self.gpu.device, &self.gpu.queue, &texture).expect("read")
    }
}

/// The movie stays loaded between openings and clears neither the card nor
/// the item's buttons and figure for a list with nothing in it (a chest, a
/// body or a pocket): a later empty opening is drawn as a first one.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_empty_opening_after_a_full_one_shows_what_a_first_one_does() {
    for kind in [
        ItemMenuKind::Container,
        ItemMenuKind::Barter,
        ItemMenuKind::Inventory,
    ] {
        let two = kind != ItemMenuKind::Inventory;
        // The player's own, and a chest or vendor with things or with none.
        let full = match kind {
            ItemMenuKind::Barter => barter_items(),
            _ => sample_items(two),
        };
        let empty: Vec<MenuItem> = (full.iter().filter(|i| two && !i.in_container))
            .cloned()
            .collect();
        let mut s = Screen::new(kind);
        s.open(&empty);
        let first = s.pixels();
        for round in 0..2 {
            s.open(&full);
            if !two {
                press(&mut s.menu, UiKey::Right);
                run_menu(&mut s.menu, 40);
            }
            assert!(s.menu.model_item().is_some(), "{kind:?} {round}: a model");
            let card = "_root.Menu_mc.ItemCardFadeHolder_mc.ItemCard_mc";
            let visible = s.menu.menu_mut().get(&format!("{card}._visible"));
            assert_eq!(visible, Value::Bool(true), "{kind:?} {round}: the card");
            assert!(s.pixels() != first);
            s.open(&empty);
            assert_eq!(s.menu.selected(), None, "{kind:?} {round}");
            assert_eq!(s.menu.model_item(), None, "{kind:?} {round}");
            assert!(s.pixels() == first, "{kind:?} {round}: not as a first one");
        }
        // The last one taken while the menu is up takes card and model too.
        s.open(&full);
        if !two {
            press(&mut s.menu, UiKey::Right);
            run_menu(&mut s.menu, 40);
        }
        s.menu.set_items(&empty, &player_info());
        run_menu(&mut s.menu, 60);
        assert_eq!(s.menu.model_item(), None, "{kind:?}: the last one taken");
        let card = "_root.Menu_mc.ItemCardFadeHolder_mc.ItemCard_mc._alpha";
        let alpha = s.menu.menu_mut().get(card);
        assert_eq!(alpha, Value::Number(0.0), "{kind:?}: the last one taken");
    }
}

/// The magic menu shares the way back.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_magic_menu_opened_empty_again_shows_what_it_did_first() {
    let mut s = Screen::new(ItemMenuKind::Magic);
    s.open(&[]);
    let first = s.pixels();
    s.menu.take_down();
    let spell = sky_ui::MagicEntry {
        id: 1,
        name: "Flames".into(),
        section: sky_ui::MagicSection::Spell(None),
        mark: sky_ui::EquipMark::None,
        favorite: false,
        description: "Burns.".into(),
        card: sky_ui::MagicCard::Effect { remaining: None },
    };
    s.menu.open_magic(&[spell], &player_info());
    run_menu(&mut s.menu, 60);
    press(&mut s.menu, UiKey::Left);
    run_menu(&mut s.menu, 40);
    assert!(s.pixels() != first);
    s.open(&[]);
    assert!(s.pixels() == first);
}
