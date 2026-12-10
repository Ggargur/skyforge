//! The crafting menu's lists over the vanilla masters, at each kind of
//! bench, and what choosing in them does. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game --release --test crafting_menu_real -- --ignored --nocapture`.

use std::path::PathBuf;
use std::sync::Arc;

use sky_game::crafting::Bench;
use sky_game::crafting_menu::{CraftContext, CraftingSession, MenuTexts};
use sky_game::items::ItemCatalog;
use sky_game::names::Names;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::Runtime;
use sky_ui::{CardExtra, CraftingEvent, CraftingView};
use sky_world::World;

struct Fixture {
    world: Arc<World<'static>>,
    names: Names,
    texts: MenuTexts,
    rt: Runtime,
    catalog: ItemCatalog,
}

fn fixture() -> Option<Fixture> {
    let dir = std::env::var_os("SKYRIM_DATA").map(PathBuf::from)?;
    let setup = sky_game::setup::load_cell(&dir, None, None, "WhiterunBanneredMare").expect("cell");
    let world = setup.world.clone();
    let (names, _) = Names::load(&world, &setup.vfs, "english");
    let texts = MenuTexts::read(&world, Some(&names));
    let rt = Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default());
    Some(Fixture {
        world,
        names,
        texts,
        rt,
        catalog: ItemCatalog::default(),
    })
}

impl Fixture {
    fn cx(&mut self) -> CraftContext<'_> {
        CraftContext {
            rt: &mut self.rt,
            world: &self.world,
            names: Some(&self.names),
            catalog: &mut self.catalog,
            texts: &self.texts,
        }
    }

    fn find(&self, sig: [u8; 4], edid: &str) -> GlobalFormId {
        self.world
            .ids_with_signature(sig)
            .into_iter()
            .find(|&id| {
                self.world
                    .edid_of(id)
                    .is_some_and(|e| e.eq_ignore_ascii_case(edid))
            })
            .unwrap_or_else(|| panic!("no {edid}"))
    }

    fn give(&mut self, sig: [u8; 4], edid: &str, n: u32) -> GlobalFormId {
        let f = self.find(sig, edid);
        let me = self.rt.player();
        self.rt.add_item(me, f, n);
        f
    }
}

fn line<'a>(view: &'a CraftingView, name: &str) -> &'a sky_ui::CraftingItem {
    view.items
        .iter()
        .find(|i| i.name == name)
        .unwrap_or_else(|| panic!("no {name} in {:?}", names(view)))
}

fn names(view: &CraftingView) -> Vec<&str> {
    view.items.iter().map(|i| i.name.as_str()).collect()
}

#[test]
#[ignore]
fn the_texts_are_the_game_settings() {
    let Some(f) = fixture() else { return };
    eprintln!("{:#?}", f.texts);
    assert_eq!(f.texts.skills, ["Smithing", "Alchemy", "Enchanting"]);
    assert!(!f.texts.requirements.is_empty());
}

/// At the forge with three iron ingots and a leather strip: the iron
/// recipes under IRON, the sword makeable with its parts listed; making
/// it takes them.
#[test]
#[ignore]
fn the_forge_lists_and_makes_an_iron_sword() {
    let Some(mut f) = fixture() else { return };
    let ingot = f.give(*b"MISC", "IngotIron", 3);
    let strips = f.give(*b"MISC", "LeatherStrips", 1);
    let sword = f.find(*b"WEAP", "IronSword");
    let forge = f.find(*b"KYWD", "CraftingSmithingForge");
    let mut s = CraftingSession::new(Bench::CreateObject, vec![forge]);
    let view = s.view(&mut f.cx());
    let cats: Vec<&str> = view.categories.iter().map(|c| c.text.as_str()).collect();
    eprintln!("categories {cats:?}, {} lines", view.items.len());
    assert!(cats.contains(&"IRON"), "{cats:?}");
    let iron = line(&view, "Iron Sword");
    assert!(iron.enabled);
    let iron_flag = view
        .categories
        .iter()
        .find(|c| c.text == "IRON")
        .unwrap()
        .flag;
    assert_eq!(iron.filter, iron_flag);
    let parts: Vec<(&str, u32, u32)> = iron
        .requirements
        .iter()
        .map(|r| (r.name.as_str(), r.needed, r.have))
        .collect();
    assert_eq!(parts, [("Iron Ingot", 2, 3), ("Leather Strips", 1, 1)]);
    assert_eq!(iron.card.damage, Some(7.0));
    let id = iron.id;
    let notes = s.handle(CraftingEvent::Choose { id }, &mut f.cx());
    assert!(notes.is_empty(), "{notes:?}");
    let me = f.rt.player();
    assert_eq!(f.rt.item_count(me, sword), 1);
    assert_eq!(f.rt.item_count(me, ingot), 1);
    assert_eq!(f.rt.item_count(me, strips), 0);
    // Without strips, it greys (a recipe of which nothing is carried
    // goes).
    let view = s.view(&mut f.cx());
    assert!(!line(&view, "Iron Sword").enabled);
}

/// At the grindstone: the iron sword, Fine at skill 15 on the card; it
/// improves and is listed with its quality.
#[test]
#[ignore]
fn the_grindstone_improves_the_iron_sword() {
    let Some(mut f) = fixture() else { return };
    f.give(*b"MISC", "IngotIron", 1);
    let sword = f.give(*b"WEAP", "IronSword", 1);
    let wheel = f.find(*b"KYWD", "CraftingSmithingSharpeningWheel");
    let mut s = CraftingSession::new(Bench::SmithingWeapon, vec![wheel]);
    let view = s.view(&mut f.cx());
    eprintln!("{:?} {:?}", view.title, names(&view));
    let it = line(&view, "Iron Sword");
    assert!(it.enabled);
    assert_eq!(it.card.damage, Some(8.0), "Fine adds 2, rounded");
    assert_eq!(it.requirements.len(), 1);
    let id = it.id;
    s.handle(CraftingEvent::Choose { id }, &mut f.cx());
    let me = f.rt.player();
    assert_eq!(f.rt.best_temper(me, sword), 1);
    let view = s.view(&mut f.cx());
    let it = line(&view, "Iron Sword (Fine)");
    assert!(!it.enabled, "no ingot left");
    let id = it.id;
    let notes = s.handle(CraftingEvent::Choose { id }, &mut f.cx());
    assert_eq!(notes, [f.texts.lack_improve.clone()]);
}

/// At the alchemy lab: the ingredients under their known effects;
/// picking two that share one shows the potion, and crafting mixes it.
#[test]
#[ignore]
fn the_alchemy_lab_mixes_a_potion_of_the_picks() {
    let Some(mut f) = fixture() else { return };
    let flower = f.give(*b"INGR", "MountainFlower01Blue", 1);
    let wheat = f.give(*b"INGR", "Wheat", 2);
    // Eating one teaches its first effect: Restore Health.
    f.rt.eat_ingredient(flower);
    f.give(*b"INGR", "MountainFlower01Blue", 1);
    let mut s = CraftingSession::new(Bench::Alchemy, Vec::new());
    let view = s.view(&mut f.cx());
    assert!(view.partitioned);
    let cats: Vec<&str> = view.categories.iter().map(|c| c.text.as_str()).collect();
    eprintln!("categories {cats:?}, lines {:?}", names(&view));
    assert_eq!(cats, [f.texts.ingredients.as_str(), "Restore Health"]);
    let blue = line(&view, "Blue Mountain Flower");
    assert_eq!(blue.filter, 1, "in its known effect's category");
    match &blue.extra {
        CardExtra::Ingredient { effects, count } => {
            assert_eq!((effects[0].as_str(), *count), ("Restore Health", 4));
            assert!(effects[1].is_empty(), "unknown");
        }
        e => panic!("{e:?}"),
    }
    assert!(!view.can_craft);
    let (b, w) = (blue.id, line(&view, "Wheat").id);
    s.handle(CraftingEvent::Choose { id: b }, &mut f.cx());
    s.handle(CraftingEvent::Choose { id: w }, &mut f.cx());
    assert_eq!(s.picked_ingredients(), [flower, wheat]);
    let view = s.view(&mut f.cx());
    assert!(view.can_craft);
    assert!(line(&view, "Wheat").chosen);
    let result = s.result(&mut f.cx()).expect("a potion");
    eprintln!("{result:?}");
    assert_eq!(result.name, "Potion of Fortify Health");
    assert!(
        result.card.effects.contains("Health"),
        "{}",
        result.card.effects
    );
    s.handle(CraftingEvent::Craft, &mut f.cx());
    assert!(s.picked_ingredients().is_empty());
    let me = f.rt.player();
    assert_eq!(f.rt.item_count(me, wheat), 1);
    assert_eq!(f.rt.created_potions().len(), 1);
    // Mixing taught the shared effects: the wheat left is under them.
    let view = s.view(&mut f.cx());
    let cats: Vec<&str> = view.categories.iter().map(|c| c.text.as_str()).collect();
    assert!(cats.contains(&"Fortify Health"), "{cats:?}");
}

/// At the arcane enchanter: the Iron Sword of Embers to disenchant;
/// doing so teaches its fire enchantment, which then goes on an iron
/// sword with a filled gem.
#[test]
#[ignore]
fn the_enchanter_disenchants_and_enchants() {
    let Some(mut f) = fixture() else { return };
    let embers = f.give(*b"WEAP", "EnchIronSwordFire01", 1);
    let sword = f.give(*b"WEAP", "IronSword", 1);
    let gem = f.give(*b"SLGM", "SoulGemPettyFilled", 1);
    let mut s = CraftingSession::new(Bench::Enchanting, Vec::new());
    let view = s.view(&mut f.cx());
    let cats: Vec<&str> = view.categories.iter().map(|c| c.text.as_str()).collect();
    eprintln!("categories {cats:?}, lines {:?}", names(&view));
    assert_eq!(cats.len(), 4);
    let dis = view
        .items
        .iter()
        .find(|i| i.filter == 1)
        .expect("to disenchant");
    assert!(dis.name.contains("Iron Sword"), "{}", dis.name);
    let id = dis.id;
    s.handle(CraftingEvent::Choose { id }, &mut f.cx());
    let me = f.rt.player();
    assert_eq!(f.rt.item_count(me, embers), 0);
    assert_eq!(f.rt.known_enchantments().len(), 1);
    let view = s.view(&mut f.cx());
    let pick = |view: &CraftingView, flag: u32| {
        view.items
            .iter()
            .find(|i| i.filter == flag)
            .unwrap_or_else(|| panic!("no line of {flag}: {:?}", names(view)))
            .id
    };
    let (item, gem_line) = (pick(&view, 2), pick(&view, 8));
    s.handle(CraftingEvent::Choose { id: item }, &mut f.cx());
    let view = s.view(&mut f.cx());
    let ench = pick(&view, 4);
    s.handle(CraftingEvent::Choose { id: ench }, &mut f.cx());
    s.handle(CraftingEvent::Choose { id: gem_line }, &mut f.cx());
    let view = s.view(&mut f.cx());
    assert!(view.can_craft, "{:?}", s.picked_enchanting());
    let result = s.result(&mut f.cx()).expect("an item");
    eprintln!("{result:?}");
    assert!(!result.card.effects.is_empty());
    s.handle(CraftingEvent::Craft, &mut f.cx());
    assert_eq!(f.rt.item_count(me, sword), 0);
    assert_eq!(f.rt.item_count(me, gem), 0);
    assert_eq!(f.rt.created_items().len(), 1);
}
