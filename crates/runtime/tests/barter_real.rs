//! Barter over the vanilla masters: Belethor's barter line asks for the
//! menu, his vendor faction and chest, what he buys, his prices with
//! the player's Speech and the Haggling and Allure perks, and Speech experience. Run
//! with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --release --test barter_real -- --ignored --nocapture`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, ScriptSource};
use sky_runtime::barter::{BYPASS_KEYWORDS, SPEECH, Trade};
use sky_runtime::magic::Cast;
use sky_runtime::{DialogueLine, Runtime};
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
        info,
        topic,
        speaker: belethor,
        responses: Vec::new(),
        goodbye: false,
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
