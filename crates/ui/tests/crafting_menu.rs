//! The vanilla crafting menu (`craftingmenu.swf`) at each kind of
//! bench. Needs SKYRIM_DATA (a Skyrim SE Data dir); the pictures go to
//! the target's temporary dir. The menus' scripts need `--release`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_ui::crafting_menu::{ALL_PARTITIONS, PATH};
use sky_ui::{
    CraftingCategory, CraftingEvent, CraftingItem, CraftingKind, CraftingMenu, CraftingView,
    ItemCard, ItemKind, Menu, Requirement, UiAssets, UiKey, Value,
};
use sky_vfs::Vfs;

fn assets() -> Arc<UiAssets> {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = Vfs::builder()
        .archive(dir.join("Skyrim - Interface.bsa"))
        .build()
        .expect("vfs");
    let assets = UiAssets::from_vfs(Arc::new(vfs));
    if cfg!(debug_assertions) {
        assets.set_script_time_limit(Duration::from_secs(1));
    }
    assets
}

fn item(id: u64, name: &str, filter: u32, kind: ItemKind, card: ItemCard) -> CraftingItem {
    CraftingItem {
        id,
        name: name.into(),
        count: 1,
        kind,
        filter,
        enabled: true,
        chosen: false,
        card,
        requirements: Vec::new(),
        extra: Default::default(),
    }
}

fn need(name: &str, needed: u32, have: u32) -> Requirement {
    Requirement {
        name: name.into(),
        needed,
        have,
    }
}

fn buttons(select: &str, craft: &str) -> [String; 4] {
    [select.into(), "Exit".into(), String::new(), craft.into()]
}

/// The forge: iron and steel recipes, the steel one lacking a part.
fn forge() -> CraftingView {
    let sword = ItemCard {
        value: 25,
        weight: 9.0,
        damage: Some(7.0),
        ..Default::default()
    };
    let mut iron = item(1, "Iron Sword", 1, ItemKind::Weapon, sword.clone());
    iron.requirements = vec![need("Iron Ingot", 1, 3), need("Leather Strips", 1, 2)];
    let mut dagger = item(2, "Iron Dagger", 1, ItemKind::Weapon, sword.clone());
    dagger.requirements = vec![need("Iron Ingot", 1, 3), need("Leather Strips", 1, 2)];
    let mut steel = item(3, "Steel Sword", 2, ItemKind::Weapon, sword);
    steel.enabled = false;
    steel.requirements = vec![need("Steel Ingot", 2, 0), need("Iron Ingot", 1, 3)];
    CraftingView {
        title: "Crafting".into(),
        description: "Choose an item to create".into(),
        categories: vec![
            CraftingCategory {
                text: "IRON".into(),
                flag: 1,
            },
            CraftingCategory {
                text: "STEEL".into(),
                flag: 2,
            },
        ],
        partitioned: false,
        items: vec![iron, dagger, steel],
        buttons: buttons("Create", ""),
        can_craft: false,
        requirements_title: "Requirements".into(),
        skill: Some(("Smithing".into(), 15, 40.0)),
    }
}

/// The alchemy lab: effects as categories, ingredients in two each.
fn lab() -> CraftingView {
    let ingredient = |id, name: &str, effects: &[u32]| {
        let filter = effects
            .iter()
            .enumerate()
            .fold(0u32, |f, (i, e)| f | (e << (8 * i)));
        item(
            id,
            name,
            filter,
            ItemKind::Ingredient,
            ItemCard {
                value: 2,
                weight: 0.1,
                ..Default::default()
            },
        )
    };
    CraftingView {
        title: "Alchemy".into(),
        description: "Select ingredients".into(),
        categories: vec![
            CraftingCategory {
                text: "Ingredients".into(),
                flag: ALL_PARTITIONS,
            },
            CraftingCategory {
                text: "Fortify Health".into(),
                flag: 1,
            },
            CraftingCategory {
                text: "Restore Stamina".into(),
                flag: 2,
            },
        ],
        partitioned: true,
        items: vec![
            ingredient(10, "Blue Mountain Flower", &[1]),
            ingredient(11, "Wheat", &[1, 2]),
            ingredient(12, "Purple Mountain Flower", &[2]),
        ],
        buttons: buttons("Select", "Craft"),
        can_craft: false,
        requirements_title: String::new(),
        skill: Some(("Alchemy".into(), 15, 10.0)),
    }
}

fn run(m: &mut CraftingMenu, frames: usize) {
    for _ in 0..frames {
        m.update(Duration::from_millis(16));
    }
}

fn press(m: &mut CraftingMenu, key: UiKey) {
    m.key(key, true);
    run(m, 2);
    m.key(key, false);
    run(m, 2);
}

/// Opens the menu on `view`, runs `steps`, draws it to `png_name`, runs
/// `after` and returns what the player did.
fn draw(
    kind: CraftingKind,
    view: CraftingView,
    steps: impl FnOnce(&mut CraftingMenu),
    png_name: &str,
    after: impl FnOnce(&mut CraftingMenu),
) -> Vec<CraftingEvent> {
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    let ui = sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue);
    let (renderer, texture) = ui.renderer((1280, 720)).expect("renderer");
    let menu = Menu::load(assets(), PATH, renderer, (1280, 720)).expect("menu");
    let mut m = CraftingMenu::new(menu);
    m.open(kind, view);
    run(&mut m, 30);
    steps(&mut m);
    m.menu_mut().render_now();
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
    eprintln!("log: {:?}", m.menu_mut().take_log());
    after(&mut m);
    assert!(!m.menu().overran(), "a script ran into the time limit");
    m.take_events()
}

fn text(m: &mut CraftingMenu, path: &str) -> String {
    match m.menu_mut().get(path) {
        Value::String(s) => s,
        v => format!("{v:?}"),
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_forge_lists_its_recipes_and_makes_the_one_chosen() {
    let events = draw(
        CraftingKind::Construct,
        forge(),
        |m| {
            assert_eq!(
                m.menu_mut().get("_root.Menu._currentframe"),
                Value::Number(1.0)
            );
            assert_eq!(
                text(m, "_root.Menu.MenuDescription.text"),
                "Choose an item to create"
            );
            assert_eq!(text(m, "_root.Menu.AdditionalDescription.text"), "");
            // Into the iron recipes, down to the dagger, and make it.
            press(m, UiKey::Right);
            run(m, 30);
            assert!(m.in_items(), "the item list has the focus");
            press(m, UiKey::Down);
            run(m, 10);
            assert_eq!(m.selected(), Some(1));
            let card = "_root.Menu.ItemInfo";
            assert_eq!(text(m, &format!("{card}.ItemName.text")), "IRON DAGGER");
            assert_eq!(
                text(m, "_root.Menu.AdditionalDescription.text"),
                "Requirements: Iron Ingot (3), Leather Strips (2)"
            );
            press(m, UiKey::Letter('e'));
            run(m, 10);
            assert_eq!(text(m, "_root.Menu.MenuName.textField.text"), "Crafting");
            let bar = "_root.Menu.BottomBarInfo.PlayerInfoCard_mc";
            eprintln!(
                "bar frame {:?}",
                m.menu_mut().get(&format!("{bar}._currentframe"))
            );
        },
        "crafting_forge.png",
        |_| {},
    );
    eprintln!("events: {events:?}");
    assert!(
        events.contains(&CraftingEvent::Choose { id: 2 }),
        "{events:?}"
    );
    assert!(events.contains(&CraftingEvent::Highlight { id: Some(2) }));
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_alchemy_lab_filters_ingredients_by_effect_and_crafts() {
    let events = draw(
        CraftingKind::Alchemy,
        lab(),
        |m| {
            // "Fortify Health": the flower and the wheat.
            press(m, UiKey::Down);
            press(m, UiKey::Right);
            run(m, 30);
            assert!(m.in_items());
            assert_eq!(m.selected(), Some(0));
            press(m, UiKey::Down);
            assert_eq!(m.selected(), Some(1), "the wheat, second in the effect");
            press(m, UiKey::Down);
            assert_eq!(m.selected(), Some(1), "the purple flower is filtered out");
            press(m, UiKey::Enter);
            let mut v = lab();
            v.items[1].chosen = true;
            v.can_craft = true;
            m.update_view(v);
            run(m, 10);
            press(m, UiKey::Letter('r'));
        },
        "crafting_alchemy.png",
        |m| {
            press(m, UiKey::Tab);
            assert!(!m.is_open());
        },
    );
    eprintln!("events: {events:?}");
    assert!(events.contains(&CraftingEvent::Choose { id: 11 }));
    assert!(events.contains(&CraftingEvent::Craft));
    assert_eq!(events.last(), Some(&CraftingEvent::Closed));
}

/// The menu on a null renderer.
fn headless(kind: CraftingKind, view: CraftingView) -> CraftingMenu {
    use ruffle_render::backend::ViewportDimensions;
    use ruffle_render::backend::null::NullRenderer;
    let renderer = Box::new(NullRenderer::new(ViewportDimensions {
        width: 1280,
        height: 720,
        scale_factor: 1.0,
    }));
    let menu = Menu::load(assets(), PATH, renderer, (1280, 720)).expect("menu");
    let mut m = CraftingMenu::new(menu);
    m.open(kind, view);
    run(&mut m, 30);
    m
}

fn number(m: &mut CraftingMenu, path: &str) -> f64 {
    match m.menu_mut().get(path) {
        Value::Number(n) => n,
        v => panic!("{path}: not a number: {v:?}"),
    }
}

/// The font sizes in a field's HTML (`SIZE="n"`).
fn sizes(html: &str) -> Vec<u32> {
    html.split("SIZE=\"")
        .skip(1)
        .filter_map(|s| s.split('"').next()?.parse().ok())
        .collect()
}

/// The movie's `Initialize` sets the requirements line's `textAutoSize`
/// to "shrink": in the original a long line gets a smaller font. Three
/// parts (the Banded Iron Shield's) are wider than the line at its own
/// size, so they are shrunk to fit, the greyed part (the one the player
/// lacks) included; the next, shorter line is back at the line's size.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_long_requirements_line_shrinks_to_fit_as_in_scaleform() {
    let mut view = forge();
    let shield = ItemCard {
        value: 300,
        weight: 12.0,
        armor: Some(20.0),
        ..Default::default()
    };
    let mut banded = item(4, "Banded Iron Shield", 1, ItemKind::Apparel, shield);
    banded.enabled = false;
    banded.requirements = vec![
        need("Leather Strips", 1, 2),
        need("Iron Ingot", 4, 4),
        need("Corundum Ingot", 2, 0),
    ];
    view.items.insert(0, banded);
    let mut m = headless(CraftingKind::Construct, view);
    let line = "_root.Menu.AdditionalDescription";
    assert_eq!(text(&mut m, &format!("{line}.textAutoSize")), "shrink");
    press(&mut m, UiKey::Right);
    run(&mut m, 30);
    assert_eq!(m.selected(), Some(0));
    assert_eq!(
        text(&mut m, &format!("{line}.text")),
        "Requirements: Leather Strips (2), 4 Iron Ingot (4), 2 Corundum Ingot"
    );
    let width = number(&mut m, &format!("{line}._width"));
    let scale = number(&mut m, &format!("{line}._xscale")) / 100.0;
    let long = number(&mut m, &format!("{line}.textWidth"));
    assert!(long <= width / scale - 4.0, "{long} wider than {width}");
    let html = text(&mut m, &format!("{line}.htmlText"));
    let shrunk = sizes(&html);
    assert!(!shrunk.is_empty(), "{html}");
    // Still greyed where the player lacks the corundum.
    let colours: std::collections::BTreeSet<&str> = html
        .split("COLOR=\"")
        .skip(1)
        .filter_map(|s| s.split('"').next())
        .collect();
    assert!(colours.len() >= 2, "one colour only: {html}");
    // The iron sword's two parts fit at the line's own size.
    press(&mut m, UiKey::Down);
    run(&mut m, 10);
    assert_eq!(m.selected(), Some(1));
    assert_eq!(
        text(&mut m, &format!("{line}.text")),
        "Requirements: Iron Ingot (3), Leather Strips (2)"
    );
    let html = text(&mut m, &format!("{line}.htmlText"));
    let own = sizes(&html);
    assert!(
        own.iter().min() > shrunk.iter().max(),
        "{own:?} against {shrunk:?}"
    );
    assert!(!m.menu().overran(), "a script ran into the time limit");
}

/// Whether the HUD part `name` (one of its `HudElements`) is visible.
fn hud_part_visible(layer: &mut sky_ui::UiLayer, name: &str) -> bool {
    let m = layer.hud().expect("hud").menu_mut();
    let root = "_root.HUDMovieBaseInstance.HudElements";
    let Value::Number(n) = m.get(&format!("{root}.length")) else {
        panic!("no HudElements");
    };
    (0..n as usize)
        .find(|i| m.get(&format!("{root}.{i}._name")) == Value::String(name.into()))
        .map(|i| m.get(&format!("{root}.{i}._visible")) == Value::Bool(true))
        .unwrap_or_else(|| panic!("no HUD part {name}"))
}

/// What crafting tells the player ("You lack the materials…", skill
/// increases) is a notification: the HUD stays drawn under the crafting
/// menu, showing only its notifications, and the meters and compass come
/// back when the menu closes. That the HUD is composited over the menu is
/// the layer's `the_hud_goes_over_the_crafting_menu` unit test.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn notifications_show_over_the_crafting_menu() {
    let mut layer = sky_ui::UiLayer::new(assets(), None, (1280, 720), sky_ui::UiOptions::default());
    let state = sky_ui::HudState::default();
    let frames = |layer: &mut sky_ui::UiLayer, n: usize| {
        for _ in 0..n {
            layer.update(Duration::from_millis(16), &state);
        }
    };
    frames(&mut layer, 10);
    assert!(hud_part_visible(&mut layer, "Health"));
    layer
        .crafting()
        .expect("crafting menu")
        .open(CraftingKind::Construct, forge());
    frames(&mut layer, 10);
    assert!(layer.crafting_open());
    assert!(
        layer.hud_drawn(),
        "the HUD is drawn under the crafting menu"
    );
    assert_eq!(
        layer.hud().expect("hud").mode(),
        Some(sky_ui::HUD_CRAFTING_MODE)
    );
    assert!(hud_part_visible(&mut layer, "MessagesBlock"));
    assert!(!hud_part_visible(&mut layer, "Health"));
    assert!(!hud_part_visible(&mut layer, "CompassShoutMeterHolder"));
    layer.notify("You lack the materials to create this item.");
    frames(&mut layer, 5);
    let m = layer.hud().expect("hud").menu_mut();
    let shown = format!(
        "{:?}",
        m.get("_root.HUDMovieBaseInstance.MessagesInstance.ShownMessageArray")
    );
    assert!(shown.contains("You lack the materials"), "{shown}");
    layer.key(UiKey::Tab, true);
    layer.key(UiKey::Tab, false);
    frames(&mut layer, 10);
    assert!(!layer.crafting_open());
    assert_eq!(layer.hud().expect("hud").mode(), None);
    assert!(hud_part_visible(&mut layer, "Health"));
    assert!(hud_part_visible(&mut layer, "CompassShoutMeterHolder"));
}
