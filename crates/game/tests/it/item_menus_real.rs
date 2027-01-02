//! The item menus over the vanilla masters and movies. Needs SKYRIM_DATA.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_game::item_menus::{ItemsContext, ItemsView};
use sky_game::names::Names;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::Runtime;
use sky_ui::{HudState, ItemCard, ItemMenuKind, UiAssets, UiKey, UiLayer, UiOptions};
use sky_world::World;

/// `WhiterunBanneredMare`'s wardrobe.
const WARDROBE: u64 = 0x616DF;
/// Its innkeeper.
const HULDA: u64 = 0x1A66E;

struct Fixture {
    world: Arc<World<'static>>,
    names: Names,
    rt: Runtime,
    view: ItemsView,
    ui: UiLayer,
}

fn fixture() -> Fixture {
    let dir = PathBuf::from(std::env::var_os("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let setup = sky_game::setup::load_cell(&dir, None, None, "WhiterunBanneredMare").expect("cell");
    let world = setup.world.clone();
    let (names, _) = Names::load(&world, &setup.vfs, "english");
    let ui = UiLayer::new(
        UiAssets::from_vfs(setup.vfs.clone()),
        None,
        (1280, 720),
        UiOptions::default(),
    );
    let rt = Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default());
    Fixture {
        world,
        names,
        rt,
        view: ItemsView::default(),
        ui,
    }
}

impl Fixture {
    /// The game's frames: the movies, then what they asked for.
    fn frames(&mut self, n: usize) {
        let nobody = |_: &Runtime| Vec::new();
        let state = HudState::default();
        for _ in 0..n {
            self.ui.update(Duration::from_millis(33), &state);
            let mut cx = ItemsContext {
                rt: &mut self.rt,
                world: &self.world,
                names: Some(&self.names),
                witnesses: &nobody,
            };
            self.view.update(&mut cx, Some(&mut self.ui));
        }
    }

    fn tap(&mut self, key: UiKey) {
        self.ui.key(key, true);
        self.frames(1);
        self.ui.key(key, false);
        self.frames(2);
    }

    fn find(&self, sig: [u8; 4], edid: &str) -> GlobalFormId {
        let mut ids = self.world.ids_with_signature(sig).into_iter();
        ids.find(|&id| self.world.edid_of(id).is_some_and(|e| e == edid))
            .unwrap_or_else(|| panic!("no {edid}"))
    }

    fn open_inventory(&mut self) {
        let nobody = |_: &Runtime| Vec::new();
        let mut cx = ItemsContext {
            rt: &mut self.rt,
            world: &self.world,
            names: Some(&self.names),
            witnesses: &nobody,
        };
        self.view.open_inventory(&mut cx, &mut self.ui);
        self.frames(30);
    }

    /// The card of `form` in the open menu, on the player's side or the
    /// other.
    fn card(&mut self, kind: ItemMenuKind, form: GlobalFormId, other: bool) -> ItemCard {
        let menu = self.ui.item_menu(kind).expect("menu");
        let mut items = menu.items().iter();
        let item = items.find(|i| i.id == form.0 && i.in_container == other);
        item.unwrap_or_else(|| panic!("{:08x} not listed", form.0))
            .card
            .clone()
    }

    fn open_container(&mut self, container: GlobalFormId) {
        let nobody = |_: &Runtime| Vec::new();
        let mut cx = ItemsContext {
            rt: &mut self.rt,
            world: &self.world,
            names: Some(&self.names),
            witnesses: &nobody,
        };
        self.view
            .open_container(&mut cx, Some(&mut self.ui), container);
        self.frames(30);
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn take_all_closes_the_containers_menu() {
    let mut f = fixture();
    let wardrobe = GlobalFormId(WARDROBE);
    let me = f.rt.player();
    for round in 0..2 {
        f.open_container(wardrobe);
        assert!(f.ui.open_item_menu().is_some(), "round {round}");
        let held = f.rt.inventory(wardrobe).items;
        if round == 0 {
            assert!(!held.is_empty(), "the wardrobe holds something");
        }
        let had = f.rt.inventory(me).items;
        f.view.take_sounds();
        f.tap(UiKey::Letter('r'));
        f.frames(5);
        // Take All is heard once, not once a thing; of an empty one,
        // nothing is.
        let heard = f.view.take_sounds();
        assert_eq!(heard.len(), usize::from(round == 0), "{heard:?}");
        assert_eq!(f.ui.open_item_menu(), None, "round {round}");
        assert_eq!(f.view.container(), None, "round {round}");
        assert!(f.rt.inventory(wardrobe).items.is_empty(), "round {round}");
        for (form, n) in held {
            let before = had.get(&form).copied().unwrap_or(0);
            assert_eq!(f.rt.item_count(me, form), before + n, "{:08x}", form.0);
        }
    }
}

/// The next container is activated on the frame after Take All.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_container_opened_right_after_take_all_stays_the_menus() {
    let mut f = fixture();
    let wardrobe = GlobalFormId(WARDROBE);
    f.open_container(wardrobe);
    f.ui.key(UiKey::Letter('r'), true);
    f.frames(1);
    assert_eq!(f.ui.open_item_menu(), None);
    f.open_container(wardrobe);
    assert!(f.ui.open_item_menu().is_some());
    assert_eq!(f.view.container(), Some(wardrobe));
}

/// Its own description comes before what its magic says, on one enchanted
/// at play too.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_items_own_description_is_on_its_card() {
    let mut f = fixture();
    let me = f.rt.player();
    let mut listed = Vec::new();
    for (sig, edid, says, charge) in [
        (*b"WEAP", "NightingaleBlade01", "per second", Some(100.0)),
        // Every effect of its enchantment is hidden: no meter.
        (*b"WEAP", "dunKatariahScimitar", "Bash", None),
        // Says nothing itself; its enchantment has a counter.
        (*b"WEAP", "DLC1DawnguardRuneAxe", " 7 undead", Some(100.0)),
        (*b"AMMO", "DLC1BoltSteelExplodingFire", "10 points", None),
        (*b"SCRL", "CallToArmsScroll", "10 minutes", None),
    ] {
        listed.push((f.find(sig, edid), says, charge));
        f.rt.add_item(me, listed[listed.len() - 1].0, 1);
    }
    let silver = f.find(*b"WEAP", "SilverSword");
    let embers = f.find(*b"WEAP", "EnchIronSwordFire01");
    let mut gems = f.world.ids_with_signature(*b"SLGM").into_iter();
    let gem = gems.find(|&g| f.rt.soul_gem(g).is_some_and(|g| g.soul == 5));
    let gem = gem.expect("a filled soul gem");
    for form in [silver, embers, gem] {
        f.rt.add_item(me, form, 1);
    }
    f.rt.disenchant(embers).expect("disenchants");
    let fire = f.rt.known_enchantments();
    let made = f.rt.enchant(silver, &fire, gem, 1.0, "").expect("enchants");
    listed.push((made, "undead", Some(100.0)));
    f.rt.set_global(f.find(*b"GLOB", "DLC1UndeadKilled"), 7.0);
    f.open_inventory();
    for (form, says, charge) in listed {
        let card = f.card(ItemMenuKind::Inventory, form, false);
        let text = card.effects + &card.description;
        assert!(text.contains(says), "{:08x}: {text:?}", form.0);
        assert_eq!(card.charge, charge, "{:08x}", form.0);
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_cards_say_what_each_thing_does() {
    let mut f = fixture();
    let me = f.rt.player();
    let flower = f.find(*b"INGR", "MountainFlower01Blue");
    let healing = f.find(*b"ALCH", "RestoreHealth02");
    let poison = f.find(*b"ALCH", "DamageHealth02");
    let bread = f.find(*b"ALCH", "FoodBread01A");
    let scroll = f.find(*b"SCRL", "FireboltScroll");
    let sword = f.find(*b"WEAP", "EnchIronSwordFire01");
    let all = [flower, healing, poison, bread, scroll, sword];
    for form in all {
        f.rt.add_item(me, form, 2);
    }
    f.open_inventory();
    let kind = ItemMenuKind::Inventory;
    let unknown = f.card(kind, flower, false).ingredient_effects;
    assert_eq!(unknown, ["", "", "", ""]);
    for (form, word) in [(healing, "Health"), (poison, "poison"), (bread, "Health")] {
        let effects = f.card(kind, form, false).effects;
        assert!(effects.contains(word), "{:08x}: {effects:?}", form.0);
    }
    let text = f.card(kind, scroll, false).description;
    assert!(text.contains("fire"), "{text:?}");
    let card = f.card(kind, sword, false);
    assert!(card.effects.contains("fire"), "{:?}", card.effects);
    assert_eq!((card.charge, card.poisoned), (Some(100.0), false));

    // Eaten, one teaches its first effect: the open menu says so.
    f.rt.eat_ingredient(flower);
    f.frames(3);
    let known = f.card(kind, flower, false).ingredient_effects;
    assert_eq!(known, ["Restore Health", "", "", ""]);
    // In hand, half empty and poisoned.
    sky_game::inventory::equip(&*f.world, &mut f.rt, me, sword).expect("equips");
    let full = 500.0;
    assert!(f.rt.use_charge(me, sword, full, full / 2.0));
    assert!(f.rt.poison_weapon(me, poison));
    f.rt.remove_item(me, poison, 1);
    f.frames(3);
    let card = f.card(kind, sword, false);
    assert_eq!((card.charge, card.poisoned), (Some(50.0), true));
    f.tap(UiKey::Tab);
    f.frames(40);
    assert_eq!(f.ui.open_item_menu(), None);

    // The same in a container, where the sword keeps its own charge.
    let wardrobe = GlobalFormId(WARDROBE);
    f.rt.fill_inventory(wardrobe);
    for form in all {
        f.rt.add_item(wardrobe, form, 1);
    }
    f.open_container(wardrobe);
    let kind = ItemMenuKind::Container;
    assert_eq!(f.card(kind, flower, true).ingredient_effects, known);
    assert!(f.card(kind, healing, true).effects.contains("Health"));
    assert!(f.card(kind, scroll, true).description.contains("fire"));
    let theirs = f.card(kind, sword, true);
    assert_eq!((theirs.charge, theirs.poisoned), (Some(100.0), false));
    assert_eq!(f.card(kind, sword, false).charge, Some(50.0));
    f.tap(UiKey::Tab);
    f.frames(10);

    // And in barter, the wares and the player's.
    let nobody = |_: &Runtime| Vec::new();
    let mut cx = ItemsContext {
        rt: &mut f.rt,
        world: &f.world,
        names: Some(&f.names),
        witnesses: &nobody,
    };
    let hulda = GlobalFormId(HULDA);
    assert!(f.view.open_barter(&mut cx, Some(&mut f.ui), hulda));
    f.frames(30);
    let menu = f.ui.item_menu(ItemMenuKind::Barter).expect("barter");
    let food: Vec<_> = (menu.items().iter())
        .filter(|i| i.in_container && i.kind == sky_ui::ItemKind::Food)
        .collect();
    assert!(!food.is_empty());
    assert!(food.iter().any(|i| !i.card.effects.is_empty()), "{food:?}");
    let mine = f.card(ItemMenuKind::Barter, bread, false);
    assert!(mine.effects.contains("Health"), "{:?}", mine.effects);
}

/// The model asked for: the highlighted item's, in the inventory, a
/// container and barter, and none for an empty list or a closed menu.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_menus_ask_for_the_highlighted_items_model() {
    let mut f = fixture();
    let me = f.rt.player();
    let close = |f: &mut Fixture| {
        f.tap(UiKey::Tab);
        f.frames(40);
        assert_eq!(f.ui.open_item_menu(), None);
        assert_eq!(f.ui.item_model(), None);
    };
    f.open_inventory();
    assert_eq!(f.ui.item_model(), None, "an empty list");
    close(&mut f);
    let sword = f.find(*b"WEAP", "IronSword");
    let helmet = f.find(*b"ARMO", "ArmorHideHelmet");
    let potion = f.find(*b"ALCH", "RestoreHealth02");
    for item in [sword, potion, helmet] {
        f.rt.add_item(me, item, 1);
        f.open_inventory();
        // Into the list (a second opening keeps the movie's place in it).
        f.tap(UiKey::Right);
        f.frames(10);
        assert_eq!(f.ui.item_model(), Some(item.0), "{:08x}", item.0);
        if item == helmet {
            // A book read over the menu takes the model's place.
            assert!(f.ui.open_book("text", false, None).is_some(), "a book");
            assert_eq!(f.ui.item_model(), None);
            f.ui.close_book();
        }
        close(&mut f);
        f.rt.remove_item(me, item, 1);
    }

    let wardrobe = GlobalFormId(WARDROBE);
    f.rt.fill_inventory(wardrobe);
    f.open_container(wardrobe);
    f.tap(UiKey::Right);
    f.frames(10);
    let shown = f.ui.item_model().expect("the container's highlighted item");
    assert!(f.rt.inventory(wardrobe).items.keys().any(|k| k.0 == shown));
    close(&mut f);

    let nobody = |_: &Runtime| Vec::new();
    let mut cx = ItemsContext {
        rt: &mut f.rt,
        world: &f.world,
        names: Some(&f.names),
        witnesses: &nobody,
    };
    let hulda = GlobalFormId(HULDA);
    assert!(f.view.open_barter(&mut cx, Some(&mut f.ui), hulda));
    f.frames(30);
    f.tap(UiKey::Right);
    f.frames(10);
    assert!(f.ui.item_model().is_some(), "barter");
}

/// R over the golden claw while `MS13` holds it drops nothing; with a
/// plain one beside it, that one goes.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_drop_key_leaves_a_quest_object_with_the_player() {
    let mut f = fixture();
    let me = f.rt.player();
    let quest = GlobalFormId(0x0003_9645);
    assert!(f.rt.start_quest(quest));
    let [arvel, claw] = [1, 11].map(|a| f.rt.alias_ref(quest, a).expect("filled"));
    let form = f.rt.base_of(claw).expect("base");
    assert_eq!(f.rt.transfer(arvel, me, form, 1), 1);
    f.open_inventory();
    f.tap(UiKey::Right);
    f.tap(UiKey::Letter('r'));
    f.frames(5);
    assert_eq!(f.rt.item_count(me, form), 1, "kept");
    assert!(f.rt.is_held(claw));
    // A plain one beside it: the same key drops that one, once.
    f.rt.add_item(me, form, 1);
    for _ in 0..2 {
        f.frames(5);
        f.tap(UiKey::Letter('r'));
        f.frames(5);
        assert_eq!(f.rt.item_count(me, form), 1);
    }
    assert!(f.rt.is_held(claw), "not the quest's");
}
