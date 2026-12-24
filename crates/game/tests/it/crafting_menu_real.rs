//! The crafting menu's lists over the vanilla masters, at each kind of
//! bench, and what choosing in them does. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game --test it crafting_menu_real:: -- --ignored --nocapture`.

use std::path::PathBuf;
use std::sync::Arc;

use sky_game::crafting::Bench;
use sky_game::crafting_menu::{Ask, CraftContext, CraftingSession, MenuTexts};
use sky_game::items::ItemCatalog;
use sky_game::names::Names;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::Runtime;
use sky_ui::{CardExtra, CraftingEvent, CraftingView, MessageAnswer, MessageRequest};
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

/// The answer of the message box to `text`: `button` 0 is yes.
fn answered(text: &str, button: usize) -> MessageAnswer {
    MessageAnswer {
        request: MessageRequest {
            text: text.into(),
            buttons: vec!["Yes".into(), "No".into()],
            ticket: None,
        },
        button,
    }
}

/// The line of the enchanter's category `flag`.
fn pick(view: &CraftingView, flag: u32) -> u64 {
    view.items
        .iter()
        .find(|i| i.filter == flag)
        .unwrap_or_else(|| panic!("no line of {flag}: {:?}", names(view)))
        .id
}

/// At the arcane enchanter: the Iron Sword of Embers to disenchant, which
/// asks first (`sConfirmDisenchant`): a no keeps it, a yes destroys it
/// and teaches its fire enchantment.
#[test]
#[ignore]
fn the_enchanter_asks_before_it_disenchants() {
    let Some(mut f) = fixture() else { return };
    let embers = f.give(*b"WEAP", "EnchIronSwordFire01", 1);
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
    let Some(Ask::Confirm { text }) = s.take_ask() else {
        panic!("a confirmation");
    };
    eprintln!("confirm: {text:?}");
    assert_eq!(text, f.texts.confirm_disenchant);
    assert!(!text.is_empty());
    assert_eq!(f.rt.item_count(me, embers), 1, "nothing before the answer");
    // Another box's answer is not its.
    let other = s.answer(&answered("something else", 0), &mut f.cx());
    assert!(!other.mine);
    assert_eq!(f.rt.item_count(me, embers), 1);
    // No.
    let no = s.answer(&answered(&text, 1), &mut f.cx());
    assert!(no.mine && !no.close);
    assert_eq!(f.rt.item_count(me, embers), 1);
    assert!(f.rt.known_enchantments().is_empty());
    // An answer is taken once.
    assert!(!s.answer(&answered(&text, 0), &mut f.cx()).mine);
    assert_eq!(f.rt.item_count(me, embers), 1);
    // Yes.
    s.handle(CraftingEvent::Choose { id }, &mut f.cx());
    assert!(matches!(s.take_ask(), Some(Ask::Confirm { .. })));
    assert!(s.answer(&answered(&text, 0), &mut f.cx()).mine);
    assert_eq!(f.rt.item_count(me, embers), 0);
    assert_eq!(f.rt.known_enchantments().len(), 1);
}

/// Leaving with picks asks (`sQuitEnchanting`, `sQuitAlchemy`): a yes
/// closes the menu, a no keeps the picks; without picks nothing is asked
/// of the session.
#[test]
#[ignore]
fn leaving_with_picks_asks() {
    let Some(mut f) = fixture() else { return };
    let sword = f.give(*b"WEAP", "IronSword", 1);
    let mut s = CraftingSession::new(Bench::Enchanting, Vec::new());
    assert!(!s.has_picks());
    let view = s.view(&mut f.cx());
    s.handle(CraftingEvent::Choose { id: pick(&view, 2) }, &mut f.cx());
    assert_eq!(s.picked_enchanting().0, Some(sword));
    assert!(s.has_picks());
    s.handle(CraftingEvent::Leave, &mut f.cx());
    let Some(Ask::Confirm { text }) = s.take_ask() else {
        panic!("a confirmation");
    };
    assert_eq!(text, f.texts.quit_enchanting);
    let no = s.answer(&answered(&text, 1), &mut f.cx());
    assert!(no.mine && !no.close);
    assert!(s.has_picks(), "kept");
    s.handle(CraftingEvent::Leave, &mut f.cx());
    let yes = s.answer(&answered(&text, 0), &mut f.cx());
    assert!(yes.mine && yes.close);

    // The lab has its own text.
    let wheat = f.give(*b"INGR", "Wheat", 1);
    let mut lab = CraftingSession::new(Bench::Alchemy, Vec::new());
    let view = lab.view(&mut f.cx());
    lab.handle(
        CraftingEvent::Choose {
            id: line(&view, "Wheat").id,
        },
        &mut f.cx(),
    );
    assert_eq!(lab.picked_ingredients(), [wheat]);
    lab.handle(CraftingEvent::Leave, &mut f.cx());
    let Some(Ask::Confirm { text }) = lab.take_ask() else {
        panic!("a confirmation");
    };
    assert_eq!(text, f.texts.quit_alchemy);
    assert_ne!(f.texts.quit_alchemy, f.texts.quit_enchanting);
}

/// Learns the fire enchantment of the Iron Sword of Embers.
fn learn_fire(f: &mut Fixture) -> GlobalFormId {
    let embers = f.give(*b"WEAP", "EnchIronSwordFire01", 1);
    f.rt.disenchant(embers).expect("disenchant");
    f.rt.known_enchantments()[0]
}

/// A weapon at the arcane enchanter: the craft button asks for the
/// strength on the slider (more strength, fewer charges), then for the
/// name; the item made has both.
#[test]
#[ignore]
fn a_weapon_is_enchanted_through_the_slider_and_the_name() {
    let Some(mut f) = fixture() else { return };
    let me = f.rt.player();
    learn_fire(&mut f);
    let sword = f.give(*b"WEAP", "IronSword", 1);
    let gem = f.give(*b"SLGM", "SoulGemGrandFilled", 1);
    let mut s = CraftingSession::new(Bench::Enchanting, Vec::new());
    let view = s.view(&mut f.cx());
    s.handle(CraftingEvent::Choose { id: pick(&view, 2) }, &mut f.cx());
    let view = s.view(&mut f.cx());
    s.handle(CraftingEvent::Choose { id: pick(&view, 4) }, &mut f.cx());
    s.handle(CraftingEvent::Choose { id: pick(&view, 8) }, &mut f.cx());
    let view = s.view(&mut f.cx());
    assert!(view.can_craft);
    assert!(s.take_ask().is_none());

    s.handle(CraftingEvent::Craft, &mut f.cx());
    let Some(Ask::Slider { min, max, current }) = s.take_ask() else {
        panic!("the slider");
    };
    eprintln!("slider {min}..={max} at {current}");
    assert_eq!(min, 1);
    assert!(max > min);
    assert_eq!(current, max, "full strength to begin with");
    assert!(s.busy());
    // Nothing is made, and a second press does not open it again.
    assert_eq!(f.rt.created_items().len(), 0);
    s.handle(CraftingEvent::Craft, &mut f.cx());
    assert!(s.take_ask().is_none());

    // The card at each stop: the effect's text says the magnitude, and the
    // weaker, the more hits.
    let mut hits = Vec::new();
    for v in [max, (min + max) / 2, min] {
        s.handle(CraftingEvent::SliderChanged { value: v }, &mut f.cx());
        let card = s.result(&mut f.cx()).expect("the item");
        let CardExtra::EnchantingSlider {
            used_percent,
            charges,
        } = card.extra
        else {
            panic!("{:?}", card.extra);
        };
        eprintln!(
            "stop {v}: {} / {used_percent:.2}% / {charges}",
            card.card.effects
        );
        assert!(
            card.card.effects.contains(&v.to_string()),
            "{}",
            card.card.effects
        );
        assert!((0.0..=100.0).contains(&used_percent));
        hits.push(charges);
    }
    assert!(hits[0] <= hits[1] && hits[1] <= hits[2], "{hits:?}");
    assert!(hits[0] < hits[2], "{hits:?}");

    // Leaving the slider puts nothing right, and the strength goes back.
    s.handle(
        CraftingEvent::SliderClosed {
            kept: false,
            value: min,
        },
        &mut f.cx(),
    );
    assert!(!s.busy() && s.take_ask().is_none());
    assert_eq!(f.rt.created_items().len(), 0);
    let CardExtra::Enchanting { .. } = s.result(&mut f.cx()).unwrap().extra else {
        panic!("the plain card");
    };

    // Again, kept at 3: the name box opens at the base's name.
    s.handle(CraftingEvent::Craft, &mut f.cx());
    assert!(matches!(s.take_ask(), Some(Ask::Slider { .. })));
    s.handle(
        CraftingEvent::SliderClosed {
            kept: true,
            value: 3,
        },
        &mut f.cx(),
    );
    let Some(Ask::Name { text, max_chars }) = s.take_ask() else {
        panic!("the name box");
    };
    assert_eq!(text, "Iron Sword");
    assert!(max_chars > 0);
    // Leaving the box keeps the picks.
    s.handle(CraftingEvent::Named { name: None }, &mut f.cx());
    assert!(!s.busy());
    assert_eq!(s.picked_enchanting().0, Some(sword));
    assert_eq!(f.rt.created_items().len(), 0);
    // Again, and named.
    s.handle(CraftingEvent::Craft, &mut f.cx());
    assert!(matches!(s.take_ask(), Some(Ask::Slider { .. })));
    s.handle(
        CraftingEvent::SliderClosed {
            kept: true,
            value: 3,
        },
        &mut f.cx(),
    );
    assert!(matches!(s.take_ask(), Some(Ask::Name { .. })));
    s.handle(
        CraftingEvent::Named {
            name: Some("  Flame\nEdge ".into()),
        },
        &mut f.cx(),
    );
    assert_eq!(f.rt.item_count(me, sword), 0);
    assert_eq!(f.rt.item_count(me, gem), 0);
    let made = f.rt.created_items();
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].name, "FlameEdge");
    let ench = f.rt.item_info(made[0].id).unwrap().enchantment.unwrap();
    let m = f.rt.magic_item(ench).unwrap();
    assert_eq!(
        m.effects[0].magnitude, 3.0,
        "the stop the slider was kept at"
    );
    assert!(s.picked_enchanting().0.is_none(), "the picks are spent");
    // The name shows in the menu's lists and survives a save.
    let snap = f.rt.snapshot();
    f.rt.restore(&snap);
    assert_eq!(f.rt.created_item(made[0].id).unwrap().name, "FlameEdge");
    let texts = sky_game::crafting::CraftTexts::default();
    let names = sky_game::crafting::made_names(&f.rt, &f.world, Some(&f.names), &texts);
    assert_eq!(
        names.get(&made[0].id).map(String::as_str),
        Some("FlameEdge")
    );
}

/// A name left as the base's is kept as the base's (empty), and apparel,
/// which has no slider, goes straight to the name box.
#[test]
#[ignore]
fn apparel_goes_to_the_name_box_and_an_unchanged_name_stays_the_bases() {
    apparel_keeps_the_bases_name(
        "EnchArmorDwarvenBootsCarry02",
        "ArmorDwarvenBoots",
        "Dwarven Boots",
    );
}

/// The same for a base whose own name is longer than the player may type
/// (Creation Club armor; nothing to see without it).
#[test]
#[ignore]
fn a_base_name_past_the_limit_is_not_copied_cut() {
    apparel_keeps_the_bases_name(
        "EnchArmorDwarvenCuirassHealth03",
        "ccBGSSSE041_ArmorNetchLeatherCuirassBoiled_Shadow",
        "Shadowed Boiled Netch Leather Armor",
    );
}

fn apparel_keeps_the_bases_name(teacher: &str, item: &str, full: &str) {
    let Some(mut f) = fixture() else { return };
    let me = f.rt.player();
    let armor = f.world.ids_with_signature(*b"ARMO");
    if !armor
        .iter()
        .any(|&id| f.world.edid_of(id).as_deref() == Some(item))
    {
        eprintln!("no {item} in this load order");
        return;
    }
    // Enchanted apparel teaches an enchantment.
    let known = f.give(*b"ARMO", teacher, 1);
    f.rt.disenchant(known).expect("disenchant");
    let cuirass = f.give(*b"ARMO", item, 1);
    f.give(*b"SLGM", "SoulGemGrandFilled", 1);
    let mut s = CraftingSession::new(Bench::Enchanting, Vec::new());
    let view = s.view(&mut f.cx());
    s.handle(CraftingEvent::Choose { id: pick(&view, 2) }, &mut f.cx());
    let view = s.view(&mut f.cx());
    s.handle(CraftingEvent::Choose { id: pick(&view, 4) }, &mut f.cx());
    s.handle(CraftingEvent::Choose { id: pick(&view, 8) }, &mut f.cx());
    s.view(&mut f.cx());
    s.handle(CraftingEvent::Craft, &mut f.cx());
    let Some(Ask::Name { text, .. }) = s.take_ask() else {
        panic!("no slider for apparel: the name box");
    };
    assert_eq!(text, full);
    s.handle(CraftingEvent::Named { name: Some(text) }, &mut f.cx());
    let made = f.rt.created_items();
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].base, cuirass);
    assert_eq!(made[0].name, "", "the base's own name is not copied");
    assert_eq!(f.rt.item_count(me, made[0].id), 1);
}
