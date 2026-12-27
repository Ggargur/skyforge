//! Barter over the vanilla masters: Belethor's barter line asks for the
//! menu, his vendor faction and chest, what he buys, his prices with
//! the player's Speech and the Haggling and Allure perks, and Speech experience. Run
//! with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it barter_real:: -- --ignored --nocapture`.

use crate::common;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, ObjRef, ScriptSource, Value};
use sky_runtime::PackagePhase;
use sky_runtime::barter::{BYPASS_KEYWORDS, BYPASS_STOLEN, SPEECH, Trade, VendorPlace};
use sky_runtime::magic::Cast;
use sky_runtime::{DialogueLine, Runtime, form_handle};
use sky_vfs::Vfs;
use sky_world::World;

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

/// A barter line's info (its fragment is `TIF__00109E69`).
const BARTER_INFO: u32 = 0x0010_9E69;
const GOLD: u32 = 0xF;
const IRON_SWORD: u32 = 0x0001_2EB7;
const HAGGLING: u32 = 0x000B_E128;
const ALLURE: u32 = 0x0005_8F75;

struct VfsScripts(Arc<Vfs>);

impl ScriptSource for VfsScripts {
    fn load(&mut self, name: &str) -> Option<Vec<u8>> {
        let path = format!("scripts/{}.pex", name.to_ascii_lowercase());
        self.0.read(&path).ok().map(|d| d.into_owned())
    }
}

fn open() -> Option<(Arc<World<'static>>, Arc<Vfs>)> {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return None;
    };
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    let vfs = Vfs::builder()
        .archives(
            [
                "Skyrim - Misc.bsa",
                "Update.bsa",
                "Dawnguard.bsa",
                "Dragonborn.bsa",
            ]
            .iter()
            .map(|n| dir.join(n))
            .filter(|p| p.exists()),
        )
        .build()
        .expect("vfs");
    Some((world, Arc::new(vfs)))
}

fn new_game(world: &Arc<World<'static>>, vfs: &Arc<Vfs>) -> Runtime {
    let mut rt = Runtime::new(world.clone(), VfsScripts(vfs.clone()), MemoryLog::default());
    rt.start_new_game().expect("startup");
    for _ in 0..120 {
        rt.advance_time(
            Duration::from_secs_f64(1.0 / 60.0),
            false,
            1.0 / 60.0 / 3600.0 * 20.0,
        );
        rt.run_ops(200_000);
    }
    rt
}

fn edid(world: &World<'_>, id: GlobalFormId) -> String {
    world
        .with_record(id, |_, body| {
            Subrecords::new(body.data())
                .filter_map(Result::ok)
                .find(|s| s.signature.0 == *b"EDID")
                .map(|s| sky_records::field::text(s.data).into_owned())
        })
        .and_then(Result::ok)
        .flatten()
        .unwrap_or_default()
}

/// The placed actor of the interior `cell` whose base is `base`.
fn actor(world: &World<'_>, rt: &Runtime, cell: &str, base: &str) -> GlobalFormId {
    let cell = world.interior_id(cell).expect("cell");
    world
        .cell_refs(cell)
        .expect("refs")
        .into_iter()
        .find(|&r| rt.base_of(r).is_some_and(|b| edid(world, b) == base))
        .unwrap_or_else(|| panic!("{base}"))
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn trading_with_belethor() {
    let Some((world, vfs)) = open() else { return };
    let mut rt = new_game(&world, &vfs);
    let me = rt.player();
    let g = |local: u32| GlobalFormId::new(0, local);
    let belethor = actor(&world, &rt, "WhiterunBelethorsGeneralGoods", "Belethor");
    eprintln!("Belethor {:08x}", belethor.0);

    // His barter line's fragment asks for the menu.
    let info = g(BARTER_INFO);
    let topic = world
        .topics_with_infos()
        .find(|&t| world.topic_infos(t).contains(&info))
        .expect("the barter line's topic");
    eprintln!("barter topic {}", edid(&world, topic));
    rt.take_barter_requests();
    rt.dialogue_line_ended(&DialogueLine {
        to: None,
        info,
        topic,
        speaker: belethor,
        responses: Vec::new(),
        goodbye: false,
        force_subtitle: false,
        output: None,
    });
    for _ in 0..10 {
        rt.run_ops(1_000_000);
    }
    assert_eq!(rt.take_barter_requests(), [belethor]);

    // His vendor faction and chest.
    let v = rt.vendor_of(belethor).expect("Belethor trades");
    eprintln!(
        "faction {} chest {:08x} list {:?} stolen {} inverted {}",
        edid(&world, v.faction.faction),
        v.chest().map_or(0, |c| c.0),
        v.faction.list.map(|l| edid(&world, l)),
        v.faction.buys_stolen,
        v.faction.not_in_list
    );
    assert!(!v.faction.buys_stolen);
    rt.stock_vendor(&v).expect("a chest");
    let gold = rt.vendor_gold(&v);
    eprintln!("{gold} gold");
    assert!(gold >= 500, "{gold}");
    let stock = rt.inventory(v.chest().expect("chest"));
    eprintln!("{} kinds of item", stock.items.len());
    assert!(stock.items.len() > 10);
    // A general goods store buys a sword (not stolen).
    assert!(rt.vendor_buys(&v, g(IRON_SWORD), false));
    assert!(!rt.vendor_buys(&v, g(IRON_SWORD), true));

    // Prices: the vanilla settings (fBarterMin 2, fBarterMax 3.3) and the
    // player's Speech (its race's bonus included).
    let speech = rt.actor_value(me, SPEECH).expect("speech");
    let p = rt.barter_prices(&v);
    eprintln!("speech {speech}: {p:?}");
    let factor = 3.3 - 1.3 * speech.min(100.0) / 100.0;
    assert!((p.buy - factor).abs() < 1e-3, "{p:?}");
    assert!((p.sell - 1.0 / factor).abs() < 1e-3, "{p:?}");
    rt.add_perk(me, g(HAGGLING));
    let h = rt.barter_prices(&v);
    eprintln!("haggling: {h:?}");
    assert!(h.buy < p.buy && h.sell > p.sell, "{h:?}");
    // Allure: better prices from vendors of the other sex (its
    // conditions run on the vendor), so not from Belethor but from
    // Arcadia.
    let arcadia = actor(&world, &rt, "WhiterunArcadiasCauldron", "Arcadia");
    let a = rt.vendor_of(arcadia).expect("Arcadia trades");
    let before = rt.barter_prices(&a);
    rt.add_perk(me, g(ALLURE));
    assert_eq!(rt.barter_prices(&v), h, "Belethor is a man");
    let after = rt.barter_prices(&a);
    eprintln!("Arcadia {before:?} -> with Allure {after:?}");
    assert!(after.buy < before.buy && after.sell > before.sell);

    // Selling a sword: gold and Speech experience.
    rt.add_item(me, g(IRON_SWORD), 1);
    let before = rt.item_count(me, g(GOLD));
    let t = rt.sell_to(&v, h, g(IRON_SWORD), 1);
    eprintln!("{t:?}");
    assert!(matches!(t, Trade::Done { count: 1, .. }));
    assert!(rt.item_count(me, g(GOLD)) > before);
    eprintln!("speech xp {}", rt.skill_xp(SPEECH));
    assert!(rt.skill_xp(SPEECH) > 0.0);
}

/// #137: the Potion of Haggling (Fortify Barter 10%) improves Belethor's
/// prices while it lasts (through the game data's own perk), and the Merchant perk's ability makes Arcadia,
/// who only buys what an alchemist uses, buy a sword.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn haggling_potions_and_the_merchant_perk() {
    let Some((world, vfs)) = open() else { return };
    let mut rt = new_game(&world, &vfs);
    let me = rt.player();
    let g = |local: u32| GlobalFormId::new(0, local);
    let belethor = actor(&world, &rt, "WhiterunBelethorsGeneralGoods", "Belethor");
    let v = rt.vendor_of(belethor).expect("Belethor trades");
    let before = rt.barter_prices(&v);

    // The potion's effect is the percent in `speechcraftpowermod`.
    let potion = rt.find_magic_item("FortifySkillBarter01").expect("potion");
    assert_eq!(
        potion.effects.len(),
        1,
        "one effect: {:?}",
        potion.effects.len()
    );
    rt.apply_magic(Cast {
        item: &potion,
        target: me,
        caster: Some(me),
        seconds: None,
        splash: false,
    });
    let boost = rt.actor_value(me, "SpeechcraftPowerMod").expect("value");
    eprintln!("Fortify Barter {boost}");
    assert!((boost - 10.0).abs() < 1e-3, "{boost}");
    let after = rt.barter_prices(&v);
    eprintln!("{before:?} -> {after:?}");
    // The player's `AlchemySkillBoosts` perk: buy × (1 - 10%), sell × 1.1.
    assert!((after.buy - before.buy * 0.9).abs() < 1e-3);
    assert!((after.sell - before.sell * 1.1).abs() < 1e-3);
    assert!(rt.dispel_spell(me, potion.id));
    assert_eq!(rt.barter_prices(&v), before, "it ends with the potion");

    // Arcadia the alchemist does not buy swords; with the Merchant perk
    // she does.
    let arcadia = actor(&world, &rt, "WhiterunArcadiasCauldron", "Arcadia");
    let a = rt.vendor_of(arcadia).expect("Arcadia trades");
    rt.add_item(me, g(IRON_SWORD), 1);
    assert!(!rt.vendor_buys(&a, g(IRON_SWORD), false));
    let merchant = rt.find_perk("Merchant").expect("Merchant");
    assert!(rt.add_perk(me, merchant));
    assert!(rt.actor_value(me, BYPASS_KEYWORDS).unwrap_or(0.0) > 0.0);
    assert!(rt.vendor_buys(&a, g(IRON_SWORD), false));
    assert!(!rt.vendor_buys(&a, g(GOLD), false));
    assert!(!rt.vendor_buys(&a, g(IRON_SWORD), true), "not stolen goods");
    rt.remove_perk(me, merchant);
    assert!(!rt.vendor_buys(&a, g(IRON_SWORD), false));
}

/// #137: the Master Trader perk (a quest stage that sets a global) gives
/// every vendor 1000 gold more when its chest is filled: the vendor gold
/// leveled list's chance none is that global (`LVLG`).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn master_trader_adds_a_thousand_gold_to_a_vendors_purse() {
    let Some((world, vfs)) = open() else { return };
    let gold_of = |with_perk: bool| {
        let mut rt = new_game(&world, &vfs);
        let me = rt.player();
        if with_perk {
            let perk = rt.find_perk("MasterTrader").expect("MasterTrader");
            assert!(rt.add_perk(me, perk));
            for _ in 0..10 {
                rt.run_ops(1_000_000);
            }
        }
        let belethor = actor(&world, &rt, "WhiterunBelethorsGeneralGoods", "Belethor");
        let v = rt.vendor_of(belethor).expect("Belethor trades");
        rt.stock_vendor(&v).expect("a chest");
        rt.vendor_gold(&v)
    };
    let (plain, master) = (gold_of(false), gold_of(true));
    eprintln!("Belethor's purse: {plain}, with the perk {master}");
    assert_eq!(master, plain + 1000);
}

/// #150: Night Thief's +25 holds on a victim the game says sleeps (the AI
/// says so of an actor lying in a bed).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn night_thief_adds_to_the_chance_on_a_sleeping_victim() {
    use sky_runtime::pickpocket::PickpocketTry;
    let Some((world, vfs)) = open() else { return };
    let mut rt = new_game(&world, &vfs);
    let me = rt.player();
    let belethor = actor(&world, &rt, "WhiterunBelethorsGeneralGoods", "Belethor");
    rt.set_actor_value(me, "Pickpocket", 15.0);
    let t = PickpocketTry {
        victim: belethor,
        form: GlobalFormId::new(0, IRON_SWORD),
        count: 1,
        placing: false,
        detected: false,
        equipped: false,
    };
    let base = rt.pickpocket_chance(&PickpocketTry {
        form: GlobalFormId::new(0, GOLD),
        ..t
    });
    let perk = rt.find_perk("NightThief").expect("NightThief");
    assert!(rt.add_perk(me, perk));
    let gold = PickpocketTry {
        form: GlobalFormId::new(0, GOLD),
        ..t
    };
    let awake = rt.pickpocket_chance(&gold);
    assert!((awake - base).abs() < 1e-3, "awake {awake}, base {base}");
    rt.set_sleeping(belethor, true);
    let asleep = rt.pickpocket_chance(&gold);
    eprintln!("Night Thief: {awake} awake, {asleep} asleep");
    assert!((asleep - awake - 25.0).abs() < 1e-3, "{awake} -> {asleep}");
    rt.set_sleeping(belethor, false);
    assert!((rt.pickpocket_chance(&gold) - awake).abs() < 1e-3);
}

/// The placed actor whose base is `base`, wherever it is.
fn placed(world: &World<'_>, rt: &Runtime, base: &str) -> GlobalFormId {
    world
        .ids_with_signature(*b"ACHR")
        .into_iter()
        .find(|&r| rt.base_of(r).is_some_and(|b| edid(world, b) == base))
        .unwrap_or_else(|| panic!("{base}"))
}

/// The record of type `sig` named `name`.
fn form(world: &World<'_>, sig: &[u8; 4], name: &str) -> GlobalFormId {
    world
        .ids_with_signature(*sig)
        .into_iter()
        .find(|&id| edid(world, id) == name)
        .unwrap_or_else(|| panic!("{name}"))
}

/// #487: a merchant chest holds more than its vendor sells. UESP
/// "Skyrim:Merchants" (the Merchant perk: a dozen ingredients apothecaries
/// "normally are unable to sell") and "Skyrim:Orgnar" (his chest's recipes
/// are not on his list, so he does not offer them).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn vanilla_vendors_sell_what_is_on_their_list() {
    let Some((world, vfs)) = open() else { return };
    let mut rt = new_game(&world, &vfs);
    let me = rt.player();
    // Every chest is rolled at the highest level, so that the rare lists
    // give something too.
    rt.set_actor_value(me, "Level", 81.0);
    let names = |rt: &mut Runtime, base: &str| {
        let who = placed(&world, rt, base);
        let v = rt.vendor_of(who).expect("a vendor");
        let chest = rt.stock_vendor(&v).expect("a chest");
        // What the leveled lists might not roll this time.
        for (sig, name) in [
            (b"BOOK", "SpellTomeFlames"),
            (b"INGR", "BearClaws"),
            (b"WEAP", "IronSword"),
        ] {
            rt.add_item(chest, form(&world, sig, name), 1);
        }
        let stock = rt.inventory(chest).items;
        let sold = rt.for_sale(&v);
        let held: Vec<String> = stock
            .keys()
            .filter(|f| !sold.contains_key(f))
            .map(|&f| edid(&world, f))
            .collect();
        eprintln!("{base}: {} kinds, not for sale: {held:?}", stock.len());
        let sold: Vec<String> = sold.keys().map(|&f| edid(&world, f)).collect();
        (held, sold)
    };
    let has = |v: &[String], n: &str| v.iter().any(|x| x == n);
    let (held, sold) = names(&mut rt, "Alvor");
    assert!(has(&held, "SpellTomeFlames") && has(&held, "BearClaws"));
    assert!(has(&sold, "IronSword") && !has(&sold, "Gold001"));
    let (held, sold) = names(&mut rt, "Arcadia");
    assert!(has(&held, "BearClaws") && has(&held, "IronSword"));
    assert!(sold.len() > 10, "{sold:?}");
    let (held, sold) = names(&mut rt, "Belethor");
    assert_eq!(held, ["Gold001"]);
    assert!(has(&sold, "SpellTomeFlames") && has(&sold, "IronSword"));
    // Every vendor of a dozen has something to sell, the two of the
    // Bannered Mare through the faction with a list.
    for base in DOZEN.iter().chain(&["Saadia"]) {
        let (_, sold) = names(&mut rt, base);
        assert!(!sold.is_empty(), "{base} sells nothing");
    }
    // The Merchant perk: the whole chest but the gold.
    let merchant = rt.find_perk("Merchant").expect("Merchant");
    assert!(rt.add_perk(me, merchant));
    let (held, _) = names(&mut rt, "Arcadia");
    assert_eq!(held, ["Gold001"]);
}

/// Merchants of different kinds: general goods, smith, apothecary, inn,
/// court wizard, fence, caravan, street stall, a trainer who sells, a
/// fletcher's shop, a village store, a clothier.
const DOZEN: [&str; 12] = [
    "Belethor",
    "Alvor",
    "Arcadia",
    "Hulda",
    "FarengarSecretFire",
    "Tonilia",
    "Risaad",
    "CarlottaValentia",
    "EorlundGrayMane",
    "Elrindir",
    "LucanValerius",
    "Endarie",
];

/// #487: most vanilla merchants have no package that offers services, so
/// their faction's hours and place count; each of a dozen trades at some
/// hour. UESP: Belethor, Arcadia and Endarie 8am to 8pm, Carlotta from
/// 8am, Elrindir "all day and night".
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn each_of_a_dozen_merchants_trades_at_some_hour() {
    let Some((world, vfs)) = open() else { return };
    let mut rt = new_game(&world, &vfs);
    let hour = GlobalFormId::new(0, 0x38);
    let hours = |rt: &mut Runtime, base: &str| {
        let who = placed(&world, rt, base);
        // Outdoor stalls and forges: the game places them elsewhere (at
        // home) and their packages walk them there, which no AI does here.
        let v = rt.vendor_of(who).expect("a vendor");
        if let VendorPlace::Near { reference, .. } = v.faction.place {
            let object = |id| ObjRef::new(form_handle(id), "ObjectReference");
            let to = Value::Object(object(reference));
            common::call(rt, object(who), "MoveTo", vec![to]);
        }
        let open: Vec<u32> = (0..24)
            .filter(|&h| {
                assert!(rt.set_global(hour, h as f32 + 0.5));
                rt.offers_services_now(who) == Some(true)
            })
            .collect();
        eprintln!("{base} trades in the hours {open:?}");
        open
    };
    for base in DOZEN {
        assert!(!hours(&mut rt, base).is_empty(), "{base} never trades");
    }
    let day: Vec<u32> = (8..20).collect();
    for base in ["Belethor", "Arcadia", "Endarie", "CarlottaValentia"] {
        assert_eq!(hours(&mut rt, base), day, "{base}");
    }
    assert_eq!(hours(&mut rt, "Elrindir").len(), 24);
}

/// Delphine lets rooms and is in no vendor faction: her package at the inn
/// is one that offers services (CK wiki "GetOffersServicesNow").
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn delphine_offers_services_by_her_package() {
    let Some((world, vfs)) = open() else { return };
    let mut rt = new_game(&world, &vfs);
    let delphine = placed(&world, &rt, "Delphine");
    assert!(rt.vendor_of(delphine).is_none());
    assert_eq!(rt.offers_services_now(delphine), Some(false));
    let package = form(&world, b"PACK", "DelphineInnServices6x18");
    rt.package_event(delphine, PackagePhase::Begin, package);
    assert_eq!(rt.offers_services_now(delphine), Some(true));
}

/// The Fence perk sets the value that lifts the stolen check, and what the
/// Investor line gives a merchant counts in its purse.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_fence_and_investor_perks() {
    /// The invest line whose fragment is `TIF__000AF18E`.
    const INVEST_INFO: u32 = 0x000A_F18E;
    let Some((world, vfs)) = open() else { return };
    let mut rt = new_game(&world, &vfs);
    let me = rt.player();
    let g = |local: u32| GlobalFormId::new(0, local);
    let belethor = placed(&world, &rt, "Belethor");
    let v = rt.vendor_of(belethor).expect("Belethor trades");
    assert!(!rt.vendor_buys(&v, g(IRON_SWORD), true));
    let fence = rt.find_perk("Fence").expect("Fence");
    assert!(rt.add_perk(me, fence));
    assert!(rt.actor_value(me, BYPASS_STOLEN).unwrap_or(0.0) > 0.0);
    assert!(rt.vendor_buys(&v, g(IRON_SWORD), true));

    rt.stock_vendor(&v).expect("a chest");
    let before = rt.vendor_gold(&v);
    rt.add_item(me, g(GOLD), 500);
    let info = g(INVEST_INFO);
    let topic = world
        .topics_with_infos()
        .find(|&t| world.topic_infos(t).contains(&info))
        .expect("the invest line's topic");
    rt.dialogue_line_ended(&DialogueLine {
        to: None,
        info,
        topic,
        speaker: belethor,
        responses: Vec::new(),
        goodbye: false,
        force_subtitle: false,
        output: None,
    });
    for _ in 0..10 {
        rt.run_ops(1_000_000);
    }
    let after = rt.vendor_gold(&v);
    eprintln!("Belethor's purse {before} -> {after}");
    assert_eq!(after, before + 500);
}
