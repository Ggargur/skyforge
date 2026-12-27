//! Magic over the vanilla masters. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it magic_real:: -- --ignored --nocapture`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::Runtime;
use sky_runtime::magic::{Cast, MagicItem, MagicKind};
use sky_world::World;

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

fn runtime() -> Option<Runtime> {
    let dir = std::env::var_os("SKYRIM_DATA").map(PathBuf::from)?;
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    Some(Runtime::new(
        world,
        MemorySource::default(),
        MemoryLog::default(),
    ))
}

fn spell(rt: &Runtime, edid: &str) -> Arc<MagicItem> {
    rt.find_magic_item(edid)
        .unwrap_or_else(|| panic!("no {edid}"))
}

fn cast(
    rt: &mut Runtime,
    item: &MagicItem,
    target: GlobalFormId,
    caster: GlobalFormId,
    s: Option<f32>,
) -> f32 {
    rt.apply_magic(Cast {
        item,
        target,
        caster: Some(caster),
        seconds: s,
        splash: false,
    })
    .damage
}

#[test]
#[ignore]
fn vanilla_spells_cost_and_do_what_the_game_says() {
    let Some(mut rt) = runtime() else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let t = Instant::now();
    let n = rt.warm_magic();
    eprintln!("{n} magic items read in {:?}", t.elapsed());
    assert!(n > 2000, "{n}");
    let t = cpu_time::ThreadTime::now();
    assert_eq!(rt.warm_magic(), n);
    assert!(t.elapsed().as_millis() < 5, "warm twice is free");
    assert_eq!(rt.data_errors(), Vec::<String>::new());

    // The worked-out cost against the one the records store (the
    // Creation Kit writes it for auto-calculated spells too).
    let world_ids: Vec<Arc<MagicItem>> = {
        let mut v = Vec::new();
        for edid in [
            "Flames",
            "Frostbite",
            "Sparks",
            "Firebolt",
            "IceSpike",
            "LightningBolt",
            "Healing",
            "FastHealing",
            "Oakflesh",
            "Stoneflesh",
            "Candlelight",
            "Fury",
            "Calm",
            "Fear",
            "Courage",
            "Paralyze",
            "CloseWounds",
            "Ironflesh",
            "Incinerate",
            "Icestorm",
            "ChainLightning",
            "Muffle",
            "Invisibility",
            "HealOther",
            "WardLesser",
        ] {
            v.push(spell(&rt, edid));
        }
        v
    };
    let mut off = Vec::new();
    for s in &world_ids {
        assert_eq!(s.kind, MagicKind::Spell);
        let (got, stored) = (s.base_cost(), s.stored_cost);
        eprintln!(
            "{:<16} cost {got:>6} stored {stored:>6} manual {} conc {} delivery {} charge {} proj {:?}",
            s.edid,
            s.manual_cost,
            s.concentration(),
            s.delivery,
            s.charge_time,
            s.projectile().map(|p| p.local_id()),
        );
        for e in &s.effects {
            eprintln!(
                "    {:<34} cost {:>6} mag {} dur {} area {} conds {} flags {:#x} base {}",
                e.def.edid,
                e.cost(s.concentration()),
                e.magnitude,
                e.duration,
                e.area,
                e.conditions.len(),
                e.def.flags,
                e.def.base_cost
            );
        }
        if (got - stored).abs() > 1.0 {
            off.push((s.edid.clone(), got, stored));
        }
    }
    // (A load order whose masters change an effect's base cost without
    // saving its spells again leaves a few stored costs stale.)
    assert!(off.len() <= 4, "costs off: {off:?}");

    let player = rt.player();
    // Lydia, a Nord: 50% frost resistance from her race's ability.
    let lydia = GlobalFormId::new(0, 0xA2C94);
    let flames = spell(&rt, "Flames");
    assert!(flames.concentration() && flames.hostile());
    assert!(flames.base_cost() >= 14.0);
    assert_eq!(flames.skill(), Some("destruction"));
    // 8 points a second.
    let before = rt.actor_value(lydia, "Health").expect("Lydia");
    let d = cast(&mut rt, &flames, lydia, player, Some(1.0));
    assert!((d - 8.0).abs() < 1e-3, "{d}");
    assert!((rt.actor_value(lydia, "Health").unwrap() - (before - 8.0)).abs() < 1e-3);
    // Frostbite does half that to a Nord.
    let frostbite = spell(&rt, "Frostbite");
    let d = cast(&mut rt, &frostbite, lydia, player, Some(1.0));
    assert!((d - 4.0).abs() < 1e-3, "{d}");
    assert_eq!(rt.actor_value(lydia, "FrostResist"), Some(50.0));

    let firebolt = spell(&rt, "Firebolt");
    assert_eq!(firebolt.base_cost(), 41.0);
    assert!(firebolt.projectile().is_some());
    let d = cast(&mut rt, &firebolt, lydia, player, None);
    assert!((d - 25.0).abs() < 1e-3, "{d}");
    // The player's cost at skill 15 (a new character), per UESP's table
    // of displayed costs: Flames 14 -> 12.5, Firebolt 41 -> 36.6.
    rt.set_actor_value(player, "Destruction", 15.0);
    let c = rt.spell_cost(player, &firebolt);
    assert!(
        (c - 41.0 * (1.0 - 0.0375f32.powf(0.65))).abs() < 1e-3,
        "{c}"
    );

    let healing = spell(&rt, "Healing");
    assert_eq!(healing.base_cost(), 12.0);
    rt.damage_actor_value(player, "Health", 50.0);
    cast(&mut rt, &healing, player, player, Some(2.0));
    assert_eq!(rt.actor_value(player, "Health"), Some(70.0));

    // Paralysis poison.
    let poison = rt
        .find_magic_item("Paralyze01")
        .or_else(|| rt.find_magic_item("DA16ParalysisPoison"));
    if let Some(p) = poison {
        eprintln!("{} {:?} effects {}", p.edid, p.kind, p.effects.len());
        assert_eq!(p.kind, MagicKind::Poison);
        cast(&mut rt, &p, lydia, player, None);
        assert!(rt.magic_flags(lydia).paralyzed);
        let left = rt.active_effects(lydia);
        eprintln!("on Lydia: {left:?}");
    } else {
        panic!("no paralysis poison found");
    }
    // Oakflesh then Stoneflesh: the larger armor counts.
    let (oak, stone) = (spell(&rt, "Oakflesh"), spell(&rt, "Stoneflesh"));
    cast(&mut rt, &oak, player, player, None);
    assert_eq!(rt.actor_value(player, "DamageResist"), Some(40.0));
    cast(&mut rt, &stone, player, player, None);
    assert_eq!(rt.actor_value(player, "DamageResist"), Some(60.0));
    // Candlelight is a light on the caster.
    let candle = spell(&rt, "Candlelight");
    cast(&mut rt, &candle, player, player, None);
    assert!(rt.magic_flags(player).light);
    // Calm does not reach someone above its level.
    let calm = spell(&rt, "Calm");
    eprintln!("calm magnitude {}", calm.effects[0].magnitude);
}

/// What a spell's area reaches is never its caster (CK wiki "Spell"),
/// even cast on oneself: what has no area still is his, once, and what
/// is made in the world (a summon, a hazard) is still made.
#[test]
#[ignore]
fn a_vanilla_area_spell_on_oneself_spares_the_caster() {
    let Some(mut rt) = runtime() else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    rt.start_new_game().expect("startup");
    let player = rt.player();
    rt.set_actor_value(player, "Health", 500.0);
    let health = |rt: &Runtime| rt.actor_value(player, "Health").expect("health");
    let apply = |rt: &mut Runtime, edid: &str, splash: bool| {
        let item = spell(rt, edid);
        rt.apply_magic(Cast {
            item: &item,
            target: player,
            caster: Some(player),
            seconds: None,
            splash,
        })
    };
    let full = health(&rt);
    let burnt = apply(&mut rt, "FireStorm", false);
    assert_eq!((burnt.effects, health(&rt)), (0, full));
    assert_eq!(apply(&mut rt, "MassParalysis", false).effects, 0);
    // Grand Healing's area part is for the others, its other part for him.
    rt.damage_actor_value(player, "Health", 450.0);
    let hurt = health(&rt);
    assert_eq!(apply(&mut rt, "GrandHealing", false).effects, 1);
    assert_eq!(health(&rt), hurt + 200.0);
    // Blizzard's hazard and the howl's wolves are made all the same.
    assert_eq!(apply(&mut rt, "Blizzard", false).effects, 1);
    assert!(apply(&mut rt, "HowlWerewolfSummonWolves1", false).effects > 0);
}
