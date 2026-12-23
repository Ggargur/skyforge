//! An item enchanted at the table's code path, drawn on the player, over
//! the vanilla masters. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game --test it made_items_real:: -- --ignored`.

use std::path::PathBuf;

use sky_game::crafting::MadeRecords;
use sky_game::inventory::{equip, gear_of};
use sky_game::items::{ItemCatalog, menu_items};
use sky_game::player_body::{first_person_appearance, player_appearance};
use sky_loadorder::GlobalFormId;
use sky_world::actors::{ActorRecords, Features, Form};

const IRON_CUIRASS: GlobalFormId = GlobalFormId(0x12E49);

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_enchanted_cuirass_is_on_the_player_in_both_views() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let cell =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("the inn");
    let world = cell.world.clone();
    let log = sky_game::boot::GameLog::new(None).expect("log");
    let mut rt =
        sky_runtime::Runtime::new(world.clone(), sky_papyrus::MemorySource::default(), log);
    let me = rt.player();
    rt.set_actor_value(me, "enchanting", 100.0);
    // A cuirass that teaches an enchantment a cuirass takes, and a filled
    // gem.
    let ench = world
        .ids_with_signature(*b"ARMO")
        .into_iter()
        .find_map(|a| {
            rt.add_item(me, a, 1);
            let e = rt.disenchant(a).ok()?;
            rt.enchantment_fits(e, IRON_CUIRASS).then_some(e)
        })
        .expect("an enchantment for a cuirass");
    let gem = world
        .ids_with_signature(*b"SLGM")
        .into_iter()
        .find(|&g| rt.soul_gem(g).is_some_and(|g| g.soul == 5))
        .expect("a filled grand soul gem");
    rt.add_item(me, gem, 1);
    rt.add_item(me, IRON_CUIRASS, 1);

    let models = |rt: &sky_runtime::Runtime| {
        let db = MadeRecords::new(&*world, rt, me);
        let gear = gear_of(&db, &rt.inventory(me)).as_drawn(rt);
        let features = Features::default();
        [player_appearance, first_person_appearance].map(|look| {
            let a = look(&world, Some(&gear), None, &features).expect("the look");
            a.parts.into_iter().map(|p| p.model).collect::<Vec<_>>()
        })
    };
    let put_on = |rt: &mut sky_runtime::Runtime, item| {
        let db = MadeRecords::new(&*world, rt, me);
        equip(&db, rt, me, item).expect("worn");
    };
    put_on(&mut rt, IRON_CUIRASS);
    let plain = models(&rt);
    let made = rt
        .enchant(IRON_CUIRASS, &[ench], gem, 1.0, "")
        .expect("enchanted");
    put_on(&mut rt, made);
    assert_eq!(models(&rt), plain);
    // And it is not the bare body that both were.
    rt.set_equipped(me, made, false);
    let bare = models(&rt);
    assert_ne!(bare[0], plain[0]);
    assert_ne!(bare[1], plain[1]);
}

/// Improved, an enchanted cuirass is rated in the menu as the body armor it
/// is (the double bonus), as the body that wears it counts it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_improved_enchanted_cuirass_counts_as_body_armor_in_the_menu() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let cell =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("the inn");
    let world = cell.world.clone();
    let log = sky_game::boot::GameLog::new(None).expect("log");
    let mut rt =
        sky_runtime::Runtime::new(world.clone(), sky_papyrus::MemorySource::default(), log);
    let me = rt.player();
    let made = GlobalFormId::new(sky_runtime::CREATED_PLUGIN, 0x900);
    let mut snap = rt.snapshot();
    snap.crafting.items = vec![sky_runtime::crafting::CreatedItem {
        id: made,
        base: IRON_CUIRASS,
        enchantment: GlobalFormId(0x7A0F9),
        charge: 0,
        name: String::new(),
        value: 1,
    }];
    rt.restore(&snap);
    rt.add_item(me, made, 1);
    // Arcane Blacksmith: an enchanted piece is improved only with it.
    rt.add_perk(me, GlobalFormId(0x5218E));
    sky_game::crafting::smoke(&world, &mut rt);
    assert!(
        rt.inventory(me).tempered.contains_key(&made),
        "not improved"
    );

    let mut catalog = ItemCatalog::default();
    catalog.sync_made(&world, None, &rt);
    let inv = rt.inventory(me);
    let gold = sky_game::items::gold_of(&rt);
    let none = Default::default();
    let items = menu_items(&mut catalog, &world, None, &inv, false, false, gold, &none);
    let card = &items.iter().find(|i| i.id == made.0).expect("listed").card;
    let db = MadeRecords::new(&*world, &rt, me);
    let Some(Form::Armor(worn)) = db.form(made) else {
        panic!("not armor");
    };
    assert_eq!(card.armor, Some(worn.rating as f32 / 100.0));
}
