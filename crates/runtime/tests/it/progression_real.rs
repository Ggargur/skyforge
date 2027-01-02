//! Character progression over the vanilla masters: the eighteen skills'
//! learning values and perk trees, the progression settings, the bandits
//! a level 10 player meets, encounter zones, taking a perk, and
//! Belethor's prices against his own Speech. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it progression_real:: -- --ignored --nocapture`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, ScriptSource};
use sky_records::lists::LVL_FROM_ALL_LEVELS;
use sky_runtime::Runtime;
use sky_runtime::barter::SPEECH;
use sky_runtime::progression::{Attribute, SKILLS};
use sky_vfs::Vfs;
use sky_world::World;
use sky_world::actors::{ActorRecords, Form, pick_leveled};

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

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
    for _ in 0..60 {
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

fn by_edid(world: &World<'_>, sig: [u8; 4], name: &str) -> GlobalFormId {
    world
        .ids_with_signature(sig)
        .into_iter()
        .find(|&id| edid(world, id).eq_ignore_ascii_case(name))
        .unwrap_or_else(|| panic!("{name}"))
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_skills_learn_and_level_as_the_masters_say() {
    let Some((world, vfs)) = open() else { return };
    let mut rt = new_game(&world, &vfs);
    // The settings: fSkillUseCurve 1.95, fXPLevelUpBase 75,
    // fXPLevelUpMult 25, iAVDhmsLevelUp 10, fLevelUpCarryWeightMod 5.
    let s = rt.progression_settings();
    eprintln!("{s:?}");
    assert_eq!(s.skill_use_curve, 1.95);
    assert_eq!((s.level_base, s.level_mult), (75.0, 25.0));
    assert_eq!((s.attribute_gain, s.carry_weight_gain), (10.0, 5.0));
    // Every skill's AVSK, read from its AVIF, as the defaults hold them.
    for k in SKILLS {
        let l = rt.skill_learning(k.av).expect(k.av);
        eprintln!("{}: {l:?}", k.av);
        assert_eq!(l, k.learning, "{}", k.av);
        let tree = rt
            .perk_tree(k.av)
            .unwrap_or_else(|| panic!("{} tree", k.av));
        assert!(tree.perk_nodes().count() >= 6, "{}", k.av);
    }
    // The tree is as wide as its perks reach: the root's cell is no place.
    let columns = |av| rt.perk_tree(av).expect(av).columns;
    assert_eq!((columns("destruction"), columns("smithing")), (5, 11));
    // UESP's example: a lockpick that opens a lock of 50 base experience
    // gives 45 × 50 + 10 = 2260 Lockpicking experience.
    let lock = rt.skill_learning("lockpicking").unwrap();
    assert_eq!(sky_runtime::progression::use_xp(&lock, 50.0), 2260.0);

    // Smithing's tree (UESP "Skyrim:Smithing"): Steel Smithing hangs
    // from the root and asks for nothing; Elven Smithing follows it and
    // asks for Smithing 30.
    let me = rt.player();
    let tree = rt.perk_tree("smithing").expect("smithing");
    let node_of = |perk| {
        tree.perk_nodes()
            .find(|n| n.perk == Some(perk))
            .map(|n| n.index)
            .expect("a node")
    };
    let steel = by_edid(&world, *b"PERK", "SteelSmithing");
    let elven = by_edid(&world, *b"PERK", "ElvenSmithing");
    let (steel_at, elven_at) = (node_of(steel), node_of(elven));
    rt.set_actor_value(me, "smithing", 15.0);
    let state = rt.node_state(&tree, steel_at).expect("state");
    eprintln!("Steel Smithing at 15: {state:?}");
    assert!(state.open && state.skill_needed.is_none());
    let state = rt.node_state(&tree, elven_at).expect("state");
    eprintln!("Elven Smithing at 15: {state:?}");
    assert_eq!(state.skill_needed, Some(30.0));
    assert!(!state.open);
    // No point: nothing taken.
    assert!(rt.take_perk("smithing", steel_at).is_err());
    rt.set_perk_points(2);
    assert_eq!(rt.take_perk("smithing", steel_at), Ok(steel));
    assert!(rt.has_perk(me, steel));
    // Steel Smithing taken, but Smithing 15: Elven Smithing stays shut.
    assert!(rt.take_perk("smithing", elven_at).is_err());
    rt.set_actor_value(me, "smithing", 30.0);
    assert_eq!(rt.take_perk("smithing", elven_at), Ok(elven));
    assert_eq!(rt.perk_points(), 0);

    // A skill up counts towards the level, and a level-up adds 10 to an
    // attribute and a perk point.
    rt.set_actor_value(me, "onehanded", 15.0);
    rt.raise_skill_to(me, "onehanded", 22.0);
    let xp = rt.player_xp();
    assert_eq!(xp, (16..=22).sum::<i32>() as f32);
    assert!(rt.level_up_ready(), "{xp} of 100");
    let magicka = rt.actor_value_max(me, "magicka").unwrap();
    assert!(rt.level_up(Attribute::Magicka));
    assert_eq!(rt.player_level(), 2);
    assert_eq!(rt.actor_value_max(me, "magicka").unwrap(), magicka + 10.0);
    assert_eq!(rt.perk_points(), 1);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_level_10_player_meets_the_bandits_of_level_10() {
    let Some((world, _)) = open() else { return };
    let w: &World<'_> = &world;
    // The bandit lists: entries of several levels, some above 10.
    let mut checked = 0;
    for id in w.ids_with_signature(*b"LVLN") {
        let name = edid(w, id);
        if !name.starts_with("LCharBandit") {
            continue;
        }
        let Some(Form::LeveledNpc(list)) = w.form(id) else {
            continue;
        };
        let levels: Vec<u16> = list.entries.iter().map(|e| e.0).collect();
        if !levels.iter().any(|&l| l > 10) || !levels.iter().any(|&l| l <= 10) {
            continue;
        }
        let top = levels.iter().copied().filter(|&l| l <= 10).max().unwrap();
        let lowest = levels.iter().copied().min().unwrap();
        for seed in 0..64u64 {
            // A form may stand at several levels of a list.
            let pick = pick_leveled(&list, seed, 10).expect("a pick");
            let at: Vec<u16> = list
                .entries
                .iter()
                .filter(|e| e.1 == pick)
                .map(|e| e.0)
                .collect();
            if list.flags & LVL_FROM_ALL_LEVELS != 0 {
                assert!(at.iter().any(|&l| l <= 10), "{name}: {at:?}");
            } else {
                assert!(at.contains(&top), "{name}: {at:?}");
            }
            // At level 1, only the lowest entries.
            let low = pick_leveled(&list, seed, 1).expect("a pick");
            assert!(
                list.entries
                    .iter()
                    .any(|e| e.1 == low && e.0 <= lowest.max(1)),
                "{name}"
            );
        }
        if checked == 0 {
            eprintln!("{name}: levels {levels:?}, top at 10: {top}");
        }
        checked += 1;
    }
    eprintln!("{checked} bandit lists");
    assert!(checked >= 3, "{checked}");

    // Encounter zones: their level is the player's within their bounds,
    // and kept once set.
    w.leveling().set_player_level(10);
    let mut zones = 0;
    for id in w.ids_with_signature(*b"ECZN") {
        let Some(z) = w.zone(id) else { continue };
        let level = w.zone_level(id);
        assert_eq!(level, z.level_for(10), "{}", edid(w, id));
        if z.min_level > 10 {
            assert!(level >= u16::from(z.min_level) || z.flags & 2 != 0);
        }
        if z.max_level > 0 {
            assert!(level <= u16::from(z.max_level));
        }
        zones += 1;
    }
    eprintln!("{zones} encounter zones");
    assert!(zones > 100);
    w.leveling().set_player_level(30);
    let any = w
        .ids_with_signature(*b"ECZN")
        .into_iter()
        .find(|&id| w.zone(id).is_some())
        .expect("a zone");
    assert_eq!(w.zone_level(any), w.zone(any).unwrap().level_for(10));
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn belethors_prices_hang_on_the_players_speech_not_his() {
    let Some((world, vfs)) = open() else { return };
    let mut rt = new_game(&world, &vfs);
    let me = rt.player();
    let cell = world
        .interior_id("WhiterunBelethorsGeneralGoods")
        .expect("cell");
    let belethor = world
        .cell_refs(cell)
        .expect("refs")
        .into_iter()
        .find(|&r| rt.base_of(r).is_some_and(|b| edid(&world, b) == "Belethor"))
        .expect("Belethor");
    let v = rt.vendor_of(belethor).expect("a vendor");
    rt.set_actor_value(me, SPEECH, 15.0);
    let his = rt.actor_value(belethor, SPEECH).expect("his Speech");
    let p = rt.barter_prices(&v);
    eprintln!("his speech {his}, the player's 15: {p:?}");
    // fBarterMax 3.3 - (3.3 - fBarterMin 2) × 0.15.
    assert!((p.buy - 3.105).abs() < 1e-3, "{p:?}");
    rt.set_actor_value(belethor, SPEECH, 100.0);
    assert_eq!(rt.barter_prices(&v), p);
    rt.set_actor_value(me, SPEECH, 100.0);
    assert!((rt.barter_prices(&v).buy - 2.0).abs() < 1e-3);
}

/// The leveling settings are Skyrim.esm's, every `XLCM` in the masters is
/// a modifier the world knows, and a cell the player cleared and left
/// resets once the respawn hours have passed: its actors level anew at
/// the player's new level, not before.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_cleared_cell_resets_after_the_respawn_hours() {
    let Some((world, vfs)) = open() else { return };
    let s = sky_world::leveling::LevelSettings::from_world(&world);
    assert_eq!(s, sky_world::leveling::LevelSettings::default());
    assert_eq!((s.respawn_hours, s.respawn_cleared_hours), (240.0, 720.0));
    assert_eq!(
        (s.easy, s.medium, s.hard, s.very_hard),
        (0.33, 0.67, 1.0, 1.25)
    );

    // XLCM: every actor reference that has one has a known modifier.
    let (mut with, mut without) = (0, 0);
    for id in world.ids_with_signature(*b"ACHR") {
        match world.level_mod(id) {
            Some(_) => with += 1,
            None => without += 1,
        }
    }
    eprintln!("{with} actor references with a level modifier, {without} without");
    assert!(with > 1000);

    // A dungeon with bandits or the like: the first candidate that has
    // actors placed.
    let mut rt = new_game(&world, &vfs);
    let me = rt.player();
    let (cell, actors) = [
        "BleakFallsBarrow01",
        "BleakFallsBarrow02",
        "RoriksteadBanditCamp",
        "WhiterunBanditCamp",
        "HalldirsCairn01",
        "DustmansCairn01",
    ]
    .iter()
    .filter_map(|n| world.interior_id(n))
    .map(|c| (c, world.cell_refs(c).unwrap_or_default()))
    .find(|(_, refs)| refs.iter().any(|&r| is_actor(&world, r)))
    .expect("a dungeon");
    eprintln!(
        "cell {} with {} references",
        edid(&world, cell),
        actors.len()
    );

    world.leveling().set_player_level(8);
    rt.set_player_level(8);
    rt.cell_shown(cell);
    let mut placed = Vec::new();
    for &r in &actors {
        if is_actor(&world, r) {
            rt.reference_loaded(r);
            world.reference_level(r);
            rt.kill(r, Some(me));
            placed.push(r);
        }
    }
    assert!(!placed.is_empty());
    rt.cell_hidden(cell, &actors);
    let left = world.leveling().cells()[&cell];
    eprintln!("left at hour {}, cleared: {}", left.hours, left.cleared);
    // The barrow's draugr are aggressive and all dead: cleared.
    assert!(left.cleared);
    let wait = 720.0;

    // The player levels up while away; just short of the wait nothing
    // changes, at it the cell resets as it is assembled.
    world.leveling().set_player_level(30);
    let kept: Vec<u16> = placed.iter().map(|&r| world.reference_level(r)).collect();
    let step = |rt: &mut Runtime, hours: f64| {
        rt.advance_time(Duration::from_millis(16), false, hours);
    };
    step(&mut rt, wait - 1.0);
    world.cell_assembled(cell);
    assert_eq!(
        world.leveling().take_resets().cells,
        Vec::<GlobalFormId>::new()
    );
    step(&mut rt, 1.0);
    world.cell_assembled(cell);
    let resets = world.leveling().take_resets();
    assert_eq!(resets.cells, [cell]);
    assert!(!resets.references.is_empty());
    // Re-leveled actors are at the new level (or kept: a zone that
    // never resets, or a reference whose zone does not).
    let after: Vec<u16> = placed.iter().map(|&r| world.reference_level(r)).collect();
    eprintln!("levels before {kept:?}\nlevels after  {after:?}");
    assert!(
        after.iter().zip(&kept).any(|(a, k)| a > k),
        "some actor levels anew"
    );
}

/// The side quests' own scripts count "Side Quests Completed"
/// (`AchievementsScript`), so each is one there and one quest.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_side_quest_counts_once_in_each_stat() {
    let Some((world, vfs)) = open() else { return };
    let mut rt = new_game(&world, &vfs);
    for (n, (name, stage)) in (1..).zip([("NN01", 200), ("MS10", 100)]) {
        let quest = by_edid(&world, *b"QUST", name);
        rt.start_quest(quest);
        assert!(rt.set_stage(quest, stage), "{name}");
        for _ in 0..60 {
            rt.advance_time(Duration::from_millis(16), false, 0.0001);
            rt.run_ops(200_000);
        }
        for stat in ["Quests Completed", "Side Quests Completed"] {
            assert_eq!(rt.query_stat(stat), n, "{stat} after {name}");
        }
    }
}

fn is_actor(world: &World<'_>, r: GlobalFormId) -> bool {
    world
        .with_record(r, |i, _| i.signature.0 == *b"ACHR")
        .and_then(Result::ok)
        == Some(true)
}

/// The player carries its race's 300 and 5 more for each level-up into
/// stamina, and a save holding only the gains gets the 300 back.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_level_up_adds_to_the_races_carry_weight() {
    let Some((world, vfs)) = open() else { return };
    let mut rt = new_game(&world, &vfs);
    let me = rt.player();
    let carry = |rt: &Runtime| rt.actor_value(me, "CarryWeight");
    assert_eq!(carry(&rt), Some(300.0));
    rt.add_player_xp(1000.0);
    assert!(rt.level_up(sky_runtime::progression::Attribute::Stamina));
    assert_eq!(carry(&rt), Some(305.0));

    let mut snap = rt.snapshot();
    let mut loaded = new_game(&world, &vfs);
    loaded.restore(&snap);
    assert_eq!(carry(&loaded), Some(305.0));
    // As saves were written before: the gains alone.
    let player = snap.actor_values.iter_mut().find(|a| a.id == me);
    let values = &mut player.expect("player's values").values;
    values.retain(|(n, _)| n != "carrybase");
    for (n, v) in values.iter_mut() {
        if n == "carryweight" {
            v.base -= 300.0;
        }
    }
    for _ in 0..2 {
        loaded.restore(&snap);
        assert_eq!(carry(&loaded), Some(305.0));
    }
}
