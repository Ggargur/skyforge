//! Perks and crime factions over the vanilla masters. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it perks_real:: -- --ignored --nocapture`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource};
use sky_records::perk::entry_point as ep;
use sky_runtime::Runtime;
use sky_runtime::crime::CrimeEvent;
use sky_world::World;

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

// Skyrim.esm forms (UESP's item pages).
const IRON_SWORD: u32 = 0x12EB7;
const IRON_DAGGER: u32 = 0x1397E;
const IRON_GREATSWORD: u32 = 0x1359D;
const LONG_BOW: u32 = 0x3B562;
const IRON_ARMOR: u32 = 0x12E49;
const HIDE_ARMOR: u32 = 0x13911;
const IRON_SHIELD: u32 = 0x12EB6;

fn runtime() -> Option<Runtime> {
    let dir = std::env::var_os("SKYRIM_DATA").map(PathBuf::from)?;
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    Some(Runtime::new(
        world,
        MemorySource::default(),
        MemoryLog::default(),
    ))
}

fn sk(local: u32) -> GlobalFormId {
    GlobalFormId::new(0, local)
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

fn give(rt: &mut Runtime, edid: &str) -> GlobalFormId {
    let perk = rt.find_perk(edid).unwrap_or_else(|| panic!("no {edid}"));
    let player = rt.player();
    assert!(rt.add_perk(player, perk), "{edid}");
    perk
}

#[test]
#[ignore]
fn vanilla_perks_do_what_the_game_says() {
    let Some(mut rt) = runtime() else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let player = rt.player();
    let t = Instant::now();
    assert!(rt.find_perk("Armsman00").is_some());
    eprintln!("perks indexed by name in {:?}", t.elapsed());

    let hit = |rt: &Runtime, weapon: u32| {
        rt.perk_value(
            player,
            ep::MOD_ATTACK_DAMAGE,
            10.0,
            [Some(sk(weapon)), None],
        )
    };
    assert!(near(hit(&rt, IRON_SWORD), 10.0));

    // Armsman: one-handed weapons do 20% more damage, 40% at rank 2.
    give(&mut rt, "Armsman00");
    assert!(near(hit(&rt, IRON_SWORD), 12.0), "{}", hit(&rt, IRON_SWORD));
    assert!(near(hit(&rt, IRON_DAGGER), 12.0));
    assert!(near(hit(&rt, IRON_GREATSWORD), 10.0));
    assert!(near(hit(&rt, LONG_BOW), 10.0));
    give(&mut rt, "Armsman20");
    assert!(near(hit(&rt, IRON_SWORD), 14.0), "{}", hit(&rt, IRON_SWORD));

    // Overdraw: bows do 20% more damage.
    give(&mut rt, "Overdraw00");
    assert!(near(hit(&rt, LONG_BOW), 12.0), "{}", hit(&rt, LONG_BOW));
    assert!(near(hit(&rt, IRON_GREATSWORD), 10.0));

    // Juggernaut: heavy armor is rated 20% higher.
    let armor = |rt: &Runtime, piece: u32| {
        rt.perk_value(player, ep::MOD_ARMOR_RATING, 100.0, [Some(sk(piece)), None])
    };
    give(&mut rt, "Juggernaut00");
    assert!(
        near(armor(&rt, IRON_ARMOR), 120.0),
        "{}",
        armor(&rt, IRON_ARMOR)
    );
    assert!(
        near(armor(&rt, HIDE_ARMOR), 100.0),
        "{}",
        armor(&rt, HIDE_ARMOR)
    );

    // Shield Wall: the record's first rank multiplies what a block stops
    // by 1.1 (its description says 20%: xEdit shows 1.1 too).
    give(&mut rt, "ShieldWall00");
    rt.set_blocking(player, true);
    let blocked = rt.perk_value(player, ep::MOD_PERCENT_BLOCKED, 0.5, [None, None]);
    assert!(near(blocked, 0.55), "{blocked}");

    // Novice Destruction: novice spells of the school cost half.
    let flames = rt.find_magic_item("Flames").expect("Flames");
    let healing = rt.find_magic_item("Healing").expect("Healing");
    let (a, b) = (
        rt.spell_cost(player, &flames),
        rt.spell_cost(player, &healing),
    );
    give(&mut rt, "DestructionNovice00");
    assert!(near(rt.spell_cost(player, &flames), a * 0.5));
    assert!(near(rt.spell_cost(player, &healing), b));

    // Sneak attacks: one-handed x3 becomes x6 with Backstab, daggers x15
    // with Assassin's Blade; bows x2 become x3 with Deadly Aim.
    let sneak = |rt: &Runtime, weapon: u32, base: f32| {
        rt.perk_value(
            player,
            ep::MOD_SNEAK_ATTACK_MULT,
            base,
            [Some(sk(weapon)), None],
        )
    };
    assert!(near(sneak(&rt, IRON_SWORD, 3.0), 3.0));
    give(&mut rt, "Backstab");
    assert!(
        near(sneak(&rt, IRON_SWORD, 3.0), 6.0),
        "{}",
        sneak(&rt, IRON_SWORD, 3.0)
    );
    assert!(near(sneak(&rt, LONG_BOW, 2.0), 2.0));
    give(&mut rt, "DeadlyAim");
    assert!(
        near(sneak(&rt, LONG_BOW, 2.0), 3.0),
        "{}",
        sneak(&rt, LONG_BOW, 2.0)
    );
    give(&mut rt, "AssassinsBlade");
    assert!(
        near(sneak(&rt, IRON_DAGGER, 3.0), 15.0),
        "{}",
        sneak(&rt, IRON_DAGGER, 3.0)
    );
    assert!(near(sneak(&rt, IRON_SWORD, 3.0), 6.0));

    // Stealth: harder to detect while sneaking.
    give(&mut rt, "Stealth00");
    rt.set_sneaking(player, true);
    let skill = rt.perk_value(player, ep::MOD_DETECTION_SNEAK_SKILL, 15.0, [None, None]);
    eprintln!("Stealth00: sneak skill 15 -> {skill}");
    assert!(skill > 15.0, "{skill}");

    // Costs: an entry point of an actor with a dozen perks.
    let t = cpu_time::ThreadTime::now();
    for _ in 0..10_000 {
        hit(&rt, IRON_SWORD);
    }
    let each = t.elapsed() / 10_000;
    eprintln!("perk_value with conditions: {each:?}");
    assert!(each.as_micros() < 200, "{each:?}");
    assert_eq!(rt.data_errors(), Vec::<String>::new());
}

#[test]
#[ignore]
fn the_holds_crime_factions() {
    let Some(mut rt) = runtime() else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let t = Instant::now();
    let whiterun = rt.find_faction("CrimeFactionWhiterun").expect("faction");
    eprintln!("faction found by name in {:?}", t.elapsed());
    let f = rt.crime_faction(whiterun).expect("crime faction");
    assert!(f.tracks_crime() && f.arrest && f.attack_on_sight);
    assert!(f.gold.is_none(), "uses the game settings");
    assert!(f.jail_marker.is_some());
    assert!(rt.find_faction("IsGuardFaction").is_some());
    // The values the game settings give: 40 for assault, 1000 for
    // murder (Update.esm and the engine's defaults).
    assert!(rt.mod_crime_gold(whiterun, 40, true));
    assert_eq!(rt.crime_gold(whiterun).total(), 40);
    assert_eq!(rt.data_errors(), Vec::<String>::new());
}

/// #143: jail by Whiterun's guards goes through the faction's (exterior)
/// prison marker into its jail, the Dragonsreach dungeon, at the prison
/// marker there, not to the exterior marker's coordinates.
#[test]
#[ignore]
fn whiterun_jail_is_the_dragonsreach_dungeon() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    let mut rt = Runtime::new(
        Arc::clone(&world),
        MemorySource::default(),
        MemoryLog::default(),
    );
    let whiterun = rt.find_faction("CrimeFactionWhiterun").expect("faction");
    rt.send_player_to_jail(whiterun, true, true);
    let events = rt.take_crime_events();
    let Some(CrimeEvent::Jailed {
        marker: Some(marker),
        arrival: Some(t),
        ..
    }) = events.last().cloned()
    else {
        panic!("no jail: {events:?}");
    };
    let dungeon = world
        .interior("WhiterunDragonsreachBasement")
        .expect("the dungeon")
        .id;
    eprintln!("jail marker {marker:?}, arrival {t:?}, dungeon {dungeon:?}");
    // The faction's marker is outside, in an exterior cell; the arrival
    // is in the dungeon.
    let outside = world.reference_cell(marker).expect("placed");
    assert!(matches!(
        world.cell_space(outside),
        Some(sky_world::CellSpace::Exterior { .. })
    ));
    assert_eq!(t.door, marker);
    assert_eq!(world.reference_cell(t.destination), Some(dungeon));
    assert_eq!(
        world.cell_space(dungeon),
        Some(sky_world::CellSpace::Interior)
    );
    // At the prison marker in the cell (WhiterunPrisonMarker).
    let at = rt.placement(t.destination).expect("prison marker").position;
    let d = (0..3).map(|i| (at[i] - t.position[i]).powi(2)).sum::<f32>();
    assert!(d.sqrt() < 128.0, "{at:?} vs {:?}", t.position);
}

/// Trespass by the cells' records and the doors' locks: an inn is a
/// public area, a house is its owner's, and walking into it through its
/// door is a trespass only when the door is locked.
#[test]
#[ignore]
fn a_house_through_a_locked_door_is_a_trespass_and_an_inn_is_not() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    let rt = Runtime::new(
        Arc::clone(&world),
        MemorySource::default(),
        MemoryLog::default(),
    );
    let cell = |name: &str| world.interior_id(name).unwrap_or_else(|| panic!("{name}"));
    assert!(!rt.private_cell(cell("WhiterunBanneredMare")));
    assert!(!rt.private_cell(cell("EmbershardMine01")));
    let house = cell("WhiterunCarlottaValentiasHouse");
    assert!(rt.private_cell(house));
    // Asked again, the answer is the one kept.
    let t = Instant::now();
    for _ in 0..1000 {
        assert!(rt.private_cell(house));
    }
    eprintln!("private_cell, kept: {:?} each", t.elapsed() / 1000);
    // The doors outside that lead into a cell, by its doors' `XTEL`.
    let ways_in = |c: GlobalFormId| -> Vec<GlobalFormId> {
        world
            .interior_cell(c)
            .expect("cell")
            .instances
            .iter()
            .filter_map(|i| i.teleport.map(|t| t.door))
            .collect()
    };
    let locked = |d: GlobalFormId| rt.reference_info(d).is_some_and(|r| r.locked);
    // Carlotta's front door is open: walking in is no trespass.
    let doors = ways_in(house);
    eprintln!(
        "Carlotta's house: {:?}",
        doors
            .iter()
            .map(|&d| (d.local_id(), locked(d)))
            .collect::<Vec<_>>()
    );
    assert!(!doors.is_empty());
    for &d in &doors {
        assert!(!locked(d), "{d:?}");
        assert!(!rt.trespass_in(house, Some(d)));
    }
    assert!(!rt.trespass_in(house, None));
    // A Whiterun home behind a locked door is a trespass through it.
    let mut found = None;
    for id in world.ids_with_signature(*b"CELL") {
        let Ok(c) = world.interior_cell(id) else {
            continue;
        };
        if !c.edid.starts_with("Whiterun") || !rt.private_cell(id) {
            continue;
        }
        if let Some(d) = ways_in(id).into_iter().find(|&d| locked(d)) {
            found = Some((c.edid, id, d));
            break;
        }
    }
    let (edid, id, door) = found.expect("a locked Whiterun home");
    eprintln!("locked: {edid} through {:08x}", door.local_id());
    assert!(rt.trespass_in(id, Some(door)));
    // An inn through any of its doors is none.
    let inn = cell("WhiterunBanneredMare");
    for d in ways_in(inn) {
        assert!(!rt.trespass_in(inn, Some(d)));
    }
}

/// Elemental Protection (Block 50): blocking with a shield halves the
/// fire, frost and shock spells that hit. Its tab 1 checks the spell's
/// keywords (`HasKeyword MagicDamageFire` and the others).
#[test]
#[ignore]
fn elemental_protection_halves_an_elemental_spell_on_a_shield_block() {
    use sky_runtime::magic::Cast;
    let Some(mut rt) = runtime() else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let player = rt.player();
    // Lydia casts.
    let lydia = sk(0xA2C94);
    let shield = sk(IRON_SHIELD);
    assert_eq!(rt.add_item(player, shield, 1), 1);
    assert!(rt.set_equipped(player, shield, true));
    rt.set_blocking(player, true);
    let hit = |rt: &mut Runtime, edid: &str| {
        let item = rt.find_magic_item(edid).unwrap_or_else(|| panic!("{edid}"));
        rt.set_actor_value(player, "Health", 10_000.0);
        rt.apply_magic(Cast {
            item: &item,
            target: player,
            caster: Some(lydia),
            seconds: Some(1.0),
            splash: false,
        })
        .damage
    };
    let fire = hit(&mut rt, "Firebolt");
    let frost = hit(&mut rt, "IceSpike");
    let shock = hit(&mut rt, "LightningBolt");
    eprintln!("unperked: fire {fire}, frost {frost}, shock {shock}");
    assert!(fire > 0.0 && frost > 0.0 && shock > 0.0);
    give(&mut rt, "ElementalProtection");
    let got = (
        hit(&mut rt, "Firebolt"),
        hit(&mut rt, "IceSpike"),
        hit(&mut rt, "LightningBolt"),
    );
    eprintln!("Elemental Protection: {got:?}");
    assert!(near(got.0, fire * 0.5), "{got:?}");
    assert!(near(got.1, frost * 0.5), "{got:?}");
    assert!(near(got.2, shock * 0.5), "{got:?}");
    // Not blocking: the full damage.
    rt.set_blocking(player, false);
    assert!(near(hit(&mut rt, "Firebolt"), fire));
    assert_eq!(rt.data_errors(), Vec::<String>::new());
}
