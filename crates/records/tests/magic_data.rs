//! Every `MGEF`, `SPEL`, `ENCH`, `SCRL` and `CSTY` of the five masters
//! decodes strictly, and the spells the docs give numbers for read as
//! they should. Run with:
//! `SKYRIM_DATA=/path/to/Data cargo test --release -p sky-records --test magic_data -- --ignored --nocapture`

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use sky_esp::Plugin;
use sky_records::magic::{
    MGEF_DETRIMENTAL, MGEF_HOSTILE, MGEF_RECOVER, archetype, casting, delivery, effect_items,
    spell_type,
};
use sky_records::{Alch, Csty, Ench, Mgef, RecordBody, RecordView, Scrl, Spel, Weap};

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

/// What the checks below need of an `MGEF`.
#[derive(Debug, Clone)]
struct Fx {
    edid: String,
    flags: u32,
    archetype: u32,
    av: i32,
    second_av: i32,
    resist: i32,
    casting: u32,
    delivery: u32,
    projectile: u32,
    associated: u32,
    scripted: bool,
    /// The functions of its own conditions.
    conditions: Vec<String>,
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
#[allow(clippy::type_complexity)]
fn the_magic_records_of_the_masters_decode_strictly() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let mut failures = 0usize;
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut archetypes: BTreeMap<u32, usize> = BTreeMap::new();
    let mut unknown: BTreeMap<String, usize> = BTreeMap::new();
    // Skyrim.esm's own records, by form id and by editor id.
    let mut effects: HashMap<u32, Fx> = HashMap::new();
    let mut spells: HashMap<String, (u32, Vec<(u32, f32, u32, u32, usize)>, [u32; 5], f32)> =
        HashMap::new();
    let mut enchants: HashMap<u32, (String, i32, i32, u32, u32, u32, usize)> = HashMap::new();
    let mut staves = Vec::new();
    let mut poisons = Vec::new();
    let mut styles = 0usize;
    for name in MASTERS {
        let plugin = Plugin::open(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        let skyrim = name == "Skyrim.esm";
        for rec in plugin.records() {
            let rec = rec.unwrap_or_else(|e| panic!("{name}: {e}"));
            let sig = rec.signature().0;
            if !matches!(
                &sig,
                b"MGEF" | b"SPEL" | b"ENCH" | b"SCRL" | b"CSTY" | b"WEAP" | b"ALCH"
            ) {
                continue;
            }
            let body = RecordBody::new(&rec).unwrap_or_else(|e| panic!("{name}: {e}"));
            let mut note = |subs: &[sky_esp::Subrecord<'_>]| {
                for s in subs {
                    *unknown
                        .entry(format!("{} {}", String::from_utf8_lossy(&sig), s.signature))
                        .or_default() += 1;
                }
            };
            let ok = match &sig {
                b"MGEF" => Mgef::decode(&body, false).map(|v| {
                    *counts.entry("MGEF").or_default() += 1;
                    note(&v.unknown);
                    let d = v.data.expect("every MGEF has DATA");
                    *archetypes.entry(d.archetype).or_default() += 1;
                    assert!(d.casting <= 3 && d.delivery <= 4, "{}", v.edid);
                    assert!(d.actor_value >= -1 && d.actor_value < 200, "{}", v.edid);
                    assert!(d.base_cost.is_finite() && d.base_cost >= 0.0, "{}", v.edid);
                    if skyrim {
                        effects.insert(
                            v.form_id,
                            Fx {
                                edid: v.edid.to_string(),
                                flags: d.flags,
                                archetype: d.archetype,
                                av: d.actor_value,
                                second_av: d.second_actor_value,
                                resist: d.resist,
                                casting: d.casting,
                                delivery: d.delivery,
                                projectile: d.projectile.raw(),
                                associated: d.associated.raw(),
                                scripted: v.unknown.iter().any(|s| s.signature.0 == *b"VMAD"),
                                conditions: v
                                    .conditions
                                    .iter()
                                    .map(|c| {
                                        c.function_name()
                                            .map_or(c.function.to_string(), str::to_owned)
                                    })
                                    .collect(),
                            },
                        );
                    }
                    v.subrecords_raw() == body.data()
                }),
                b"SPEL" => Spel::decode(&body, false).map(|v| {
                    *counts.entry("SPEL").or_default() += 1;
                    note(&v.unknown);
                    let d = v.data.expect("every SPEL has SPIT");
                    assert!(d.casting <= 3 && d.delivery <= 4, "{}", v.edid);
                    if skyrim {
                        spells.insert(
                            v.edid.to_lowercase(),
                            (
                                v.form_id,
                                v.effects
                                    .iter()
                                    .map(|e| {
                                        (
                                            e.effect.raw(),
                                            e.magnitude,
                                            e.area,
                                            e.duration,
                                            e.conditions.len(),
                                        )
                                    })
                                    .collect(),
                                [d.cost, d.flags, d.spell_type, d.casting, d.delivery],
                                d.charge_time,
                            ),
                        );
                    }
                    v.subrecords_raw() == body.data()
                }),
                b"ENCH" => Ench::decode(&body, false).map(|v| {
                    *counts.entry("ENCH").or_default() += 1;
                    note(&v.unknown);
                    let d = v.data.expect("every ENCH has ENIT");
                    if skyrim {
                        enchants.insert(
                            v.form_id,
                            (
                                v.edid.to_string(),
                                d.cost,
                                d.amount,
                                d.casting,
                                d.delivery,
                                d.enchant_type,
                                v.effects.len(),
                            ),
                        );
                    }
                    v.subrecords_raw() == body.data()
                }),
                b"SCRL" => Scrl::decode(&body, false).map(|v| {
                    *counts.entry("SCRL").or_default() += 1;
                    note(&v.unknown);
                    assert!(v.data.is_some() && !v.effects.is_empty(), "{}", v.edid);
                    v.subrecords_raw() == body.data()
                }),
                b"CSTY" => Csty::decode(&body, false).map(|v| {
                    *counts.entry("CSTY").or_default() += 1;
                    if let Some(g) = v.general {
                        styles += 1;
                        assert!(g.magic.is_finite() && g.melee.is_finite(), "{}", v.edid);
                    }
                    v.subrecords_raw() == body.data()
                }),
                b"WEAP" => Weap::decode(&body, false).map(|v| {
                    if skyrim && let Some(e) = v.enchantment {
                        *counts.entry("WEAP with EITM").or_default() += 1;
                        let staff = v.stats.is_some_and(|s| s.animation_type == 8);
                        if staff {
                            staves.push((v.edid.to_string(), e.raw(), v.enchantment_amount));
                        }
                    }
                    true
                }),
                _ => Alch::decode(&body, false).map(|v| {
                    if skyrim && v.edid.eq_ignore_ascii_case("Paralyze01") {
                        let items = effect_items(&v.subrecords).expect("effects");
                        poisons.push((
                            v.data.map_or(0, |d| d.flags),
                            items
                                .iter()
                                .map(|e| (e.effect.raw(), e.magnitude, e.duration))
                                .collect::<Vec<_>>(),
                        ));
                    }
                    true
                }),
            };
            match ok {
                Ok(true) => {}
                Ok(false) => {
                    failures += 1;
                    println!(
                        "  ROUND-TRIP MISMATCH {} {:08X}",
                        rec.signature(),
                        rec.form_id()
                    );
                }
                Err(e) => {
                    failures += 1;
                    println!("  FAIL {e}");
                }
            }
        }
    }
    println!("decoded {counts:?}; {styles} combat styles with general data");
    println!("archetypes {archetypes:?}");
    println!("subrecords the views leave raw: {unknown:?}");
    assert_eq!(failures, 0);
    assert!(counts["MGEF"] > 1500 && counts["SPEL"] > 1300, "{counts:?}");
    assert!(counts["ENCH"] > 700 && counts["SCRL"] > 50 && counts["CSTY"] > 50);

    let show = |name: &str| {
        let (id, fx, d, charge) = spells.get(&name.to_lowercase()).unwrap_or_else(|| {
            let mut like: Vec<&String> = spells
                .keys()
                .filter(|k| k.to_lowercase().contains(&name.to_lowercase()[..4]))
                .collect();
            like.sort();
            panic!("no spell {name}; {like:?}")
        });
        println!(
            "{name} {id:06X}: cost {} flags {:#x} type {} casting {} delivery {} charge {charge}",
            d[0], d[1], d[2], d[3], d[4]
        );
        for (e, mag, area, dur, conds) in fx {
            let f = &effects[e];
            println!(
                "    {} mag {mag} area {area} dur {dur} conditions {conds}: archetype {} av {} \
                 second {} resist {} flags {:#x} casting {} delivery {} proj {:06X} assoc {:06X} scripted {} own conditions {:?}",
                f.edid,
                f.archetype,
                f.av,
                f.second_av,
                f.resist,
                f.flags,
                f.casting,
                f.delivery,
                f.projectile,
                f.associated,
                f.scripted,
                f.conditions
            );
        }
        (fx.clone(), *d)
    };

    // UESP Skyrim:Flames: 8 points a second, 14 magicka a second, a
    // concentration spell aimed.
    let (fx, d) = show("Flames");
    assert_eq!((d[3], d[4]), (casting::CONCENTRATION, delivery::AIMED));
    assert_eq!(d[2], spell_type::SPELL);
    assert_eq!(fx[0].1, 8.0);
    let flames = &effects[&fx[0].0];
    assert_eq!(flames.archetype, archetype::VALUE_MODIFIER);
    // Health, resisted by fire resistance.
    assert_eq!((flames.av, flames.resist), (24, 41));
    assert!(flames.flags & MGEF_HOSTILE != 0 && flames.flags & MGEF_DETRIMENTAL != 0);
    assert!(flames.flags & MGEF_RECOVER == 0);
    assert!(flames.projectile != 0);

    // UESP Skyrim:Firebolt: 25 points, 41 magicka, fire and forget.
    let (fx, d) = show("Firebolt");
    assert_eq!((d[3], d[4]), (casting::FIRE_AND_FORGET, delivery::AIMED));
    assert_eq!(fx[0].1, 25.0);
    assert_eq!(d[0], 41);

    // UESP Skyrim:Healing: 10 points a second on oneself.
    let (fx, d) = show("Healing");
    assert_eq!((d[3], d[4]), (casting::CONCENTRATION, delivery::SELF));
    assert_eq!(fx[0].1, 10.0);
    let heal = &effects[&fx[0].0];
    assert_eq!((heal.archetype, heal.av), (archetype::VALUE_MODIFIER, 24));
    assert!(heal.flags & (MGEF_HOSTILE | MGEF_DETRIMENTAL) == 0);

    // Sparks: health and, at half, magicka.
    let (fx, _) = show("Sparks");
    let sparks = &effects[&fx[0].0];
    assert_eq!(sparks.archetype, archetype::DUAL_VALUE_MODIFIER);
    assert_eq!((sparks.av, sparks.second_av, sparks.resist), (24, 25, 42));

    let (fx, _) = show("Oakflesh");
    assert_eq!(effects[&fx[0].0].archetype, archetype::PEAK_VALUE_MODIFIER);
    let (fx, _) = show("Calm");
    assert_eq!(effects[&fx[0].0].archetype, archetype::CALM);
    let (fx, _) = show("Fear");
    assert_eq!(effects[&fx[0].0].archetype, archetype::DEMORALIZE);
    let (fx, _) = show("Fury");
    assert_eq!(effects[&fx[0].0].archetype, archetype::FRENZY);
    let (fx, _) = show("Candlelight");
    assert_eq!(effects[&fx[0].0].archetype, archetype::LIGHT);
    let (fx, _) = show("FlameCloak");
    let cloak = &effects[&fx[0].0];
    assert_eq!(cloak.archetype, archetype::CLOAK);
    assert!(cloak.associated != 0, "a cloak casts a spell");
    let (fx, _) = show("ConjureFrostAtronach");
    let summon = &effects[&fx[0].0];
    assert_eq!(summon.archetype, archetype::SUMMON_CREATURE);
    assert!(summon.associated != 0, "a summon names its creature");
    let (fx, _) = show("Paralyze");
    assert_eq!(effects[&fx[0].0].archetype, archetype::PARALYSIS);
    show("FastHealing");
    show("Fireball");
    show("IceSpike");
    show("LightningBolt");
    show("WardLesser");
    show("VampireDrain01");
    show("Frostbite");

    // The paralysis poison paralyses.
    println!("ParalysisPoison: {poisons:?}");
    let (flags, items) = &poisons[0];
    assert!(flags & sky_records::magic::ALCH_POISON != 0);
    assert_eq!(effects[&items[0].0].archetype, archetype::PARALYSIS);
    assert!(items[0].2 > 0, "for some seconds");

    // Weapon enchantments.
    for (id, e) in enchants.iter().filter(|(_, e)| {
        [
            "EnchWeaponFireDamage01",
            "EnchWeaponAbsorbHealth01",
            "StaffEnchFirebolt",
        ]
        .contains(&e.0.as_str())
    }) {
        println!("ENCH {id:06X} {e:?}");
    }
    staves.sort();
    println!(
        "{} staves, e.g. {:?}",
        staves.len(),
        &staves[..staves.len().min(6)]
    );
    assert!(staves.len() > 20);
    for (name, ench, amount) in &staves {
        assert!(enchants.contains_key(ench) || *ench >> 24 != 0, "{name}");
        assert!(amount.is_some(), "{name} holds a charge");
    }
}
