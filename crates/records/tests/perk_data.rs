//! Every `PERK` and `FACT` of the five masters decodes strictly, every
//! `NPC_` reads its perks and crime faction, and the perks and crime
//! factions the docs give numbers for read as they should. Run with:
//! `SKYRIM_DATA=/path/to/Data cargo test --release -p sky-records --test perk_data -- --ignored --nocapture`

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use sky_esp::Plugin;
use sky_records::perk::{PerkEffectKind, PerkParam, entry_point, function};
use sky_records::social::{FACT_CRIME_GOLD_DEFAULTS, FACT_TRACK_CRIME};
use sky_records::{Fact, Gmst, Npc, Perk, RecordBody, RecordView};

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

/// An entry point effect reduced to what the checks need.
#[derive(Debug, Clone, PartialEq)]
struct Entry {
    entry_point: u8,
    function: u8,
    value: Option<f32>,
    /// Condition function names by tab.
    tabs: Vec<(i8, Vec<String>)>,
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_perks_and_crime_factions_of_the_masters_decode_strictly() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let mut failures = 0usize;
    let mut perks = 0usize;
    let mut unknown: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_entry: BTreeMap<(u8, u8), usize> = BTreeMap::new();
    let mut param_types: BTreeMap<(u8, u8), usize> = BTreeMap::new();
    let mut tab_functions: BTreeMap<(u8, i8, String), usize> = BTreeMap::new();
    let mut kinds = [0usize; 4];
    let mut skyrim: HashMap<String, (u8, Vec<Entry>, usize)> = HashMap::new();
    let mut crime: BTreeMap<String, String> = BTreeMap::new();
    let mut facts = 0usize;
    let (mut npcs, mut with_perks, mut with_crime) = (0usize, 0usize, 0usize);
    let mut settings: BTreeMap<String, String> = BTreeMap::new();
    for name in MASTERS {
        let plugin = Plugin::open(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        let first = name == "Skyrim.esm";
        for rec in plugin.records() {
            let rec = rec.unwrap_or_else(|e| panic!("{name}: {e}"));
            let sig = rec.signature().0;
            if !matches!(&sig, b"PERK" | b"FACT" | b"NPC_" | b"GMST") {
                continue;
            }
            let body = RecordBody::new(&rec).unwrap_or_else(|e| panic!("{name}: {e}"));
            match &sig {
                b"GMST" => {
                    if let Ok(g) = Gmst::decode(&body, false) {
                        let e = g.edid.to_string();
                        let wanted = [
                            "fSneak",
                            "fDetection",
                            "fCombatSneak",
                            "iCrimeGold",
                            "fCrimeGold",
                        ]
                        .iter()
                        .any(|p| e.starts_with(p))
                            || e.starts_with("iCrime")
                            || e.starts_with("fCrime")
                            || e.contains("Detection")
                            || e.contains("Stealth")
                            || e.contains("Sneak");
                        if wanted {
                            settings.insert(e, format!("{:?}", g.value));
                        }
                    }
                }
                b"PERK" => match Perk::decode(&body, false) {
                    Ok(p) => {
                        perks += 1;
                        for s in &p.unknown {
                            *unknown.entry(format!("PERK {}", s.signature)).or_default() += 1;
                        }
                        let mut entries = Vec::new();
                        for e in &p.effects {
                            match e.kind {
                                PerkEffectKind::Quest { .. } => kinds[0] += 1,
                                PerkEffectKind::Ability { .. } => kinds[1] += 1,
                                PerkEffectKind::EntryPoint {
                                    entry_point: ep,
                                    function: f,
                                    tabs,
                                } => {
                                    kinds[2] += 1;
                                    *by_entry.entry((ep, f)).or_default() += 1;
                                    *param_types
                                        .entry((f, e.param_type.unwrap_or(255)))
                                        .or_default() += 1;
                                    assert!(
                                        entry_point::name(ep).is_some(),
                                        "{}: entry point {ep}",
                                        p.edid
                                    );
                                    let mut tabs_out = Vec::new();
                                    for (tab, conds) in &e.conditions {
                                        assert!(
                                            *tab >= 0 && (*tab as u8) < tabs.max(1),
                                            "{}: tab {tab} of {tabs}",
                                            p.edid
                                        );
                                        let names: Vec<String> = conds
                                            .iter()
                                            .map(|c| {
                                                c.function_name()
                                                    .map_or_else(|| "?".to_owned(), str::to_owned)
                                            })
                                            .collect();
                                        for n in &names {
                                            *tab_functions
                                                .entry((ep, *tab, n.clone()))
                                                .or_default() += 1;
                                        }
                                        tabs_out.push((*tab, names));
                                    }
                                    entries.push(Entry {
                                        entry_point: ep,
                                        function: f,
                                        value: match e.param {
                                            PerkParam::Float(v) => Some(v),
                                            _ => None,
                                        },
                                        tabs: tabs_out,
                                    });
                                    if let PerkParam::Raw(t, d) = &e.param {
                                        assert!(
                                            *t == 0 || d.is_empty(),
                                            "{}: EPFT {t} with {} bytes",
                                            p.edid,
                                            d.len()
                                        );
                                    }
                                }
                                PerkEffectKind::Unknown(k) => {
                                    kinds[3] += 1;
                                    eprintln!("{}: effect type {k}", p.edid);
                                }
                            }
                        }
                        if first {
                            skyrim.insert(
                                p.edid.to_string(),
                                (p.data.map_or(0, |d| d.ranks), entries, p.conditions.len()),
                            );
                        }
                    }
                    Err(e) => {
                        failures += 1;
                        eprintln!("{name}: PERK {e}");
                    }
                },
                b"FACT" => match Fact::decode(&body, false) {
                    Ok(f) => {
                        facts += 1;
                        for s in &f.unknown {
                            *unknown.entry(format!("FACT {}", s.signature)).or_default() += 1;
                        }
                        if first
                            && f.flags.unwrap_or(0) & FACT_TRACK_CRIME != 0
                            && f.edid.starts_with("CrimeFaction")
                        {
                            crime.insert(
                                f.edid.to_string(),
                                format!(
                                    "flags {:#x} defaults {} jail {:?} {:?}",
                                    f.flags.unwrap_or(0),
                                    f.flags.unwrap_or(0) & FACT_CRIME_GOLD_DEFAULTS != 0,
                                    f.jail_marker,
                                    f.crime
                                ),
                            );
                        }
                        if first && f.edid == "CrimeFactionWhiterun" {
                            assert!(f.flags.unwrap_or(0) & FACT_TRACK_CRIME != 0);
                            assert!(f.jail_marker.is_some(), "a jail marker");
                            assert!(f.crime.is_some(), "crime values");
                        }
                    }
                    Err(e) => {
                        failures += 1;
                        eprintln!("{name}: FACT {e}");
                    }
                },
                _ => match Npc::decode(&body, false) {
                    Ok(n) => {
                        npcs += 1;
                        with_perks += usize::from(!n.perks.is_empty());
                        with_crime += usize::from(n.crime_faction.is_some());
                    }
                    Err(e) => {
                        failures += 1;
                        eprintln!("{name}: NPC_ {e}");
                    }
                },
            }
        }
    }
    eprintln!(
        "{perks} PERK ({} quest, {} ability, {} entry point effects), {facts} FACT, \
         {npcs} NPC_ ({with_perks} with perks, {with_crime} with a crime faction)",
        kinds[0], kinds[1], kinds[2]
    );
    eprintln!("left raw: {unknown:?}");
    for ((ep, f), n) in &by_entry {
        eprintln!(
            "  entry {ep:2} {:<36} function {f:2}: {n}",
            entry_point::name(*ep).unwrap_or("?")
        );
    }
    eprintln!("function and EPFT: {param_types:?}");
    for ((ep, tab, name), n) in &tab_functions {
        if matches!(
            *ep,
            18 | 26 | 27 | 28 | 32 | 35 | 36 | 38 | 39 | 47 | 48 | 57 | 84 | 0
        ) {
            eprintln!("  entry {ep:2} tab {tab}: {name} x{n}");
        }
    }
    for (name, text) in &crime {
        eprintln!("  {name}: {text}");
    }
    for (name, value) in &settings {
        eprintln!("  {name} = {value}");
    }
    assert_eq!(failures, 0);
    assert_eq!(kinds[3], 0, "an effect type nobody documents");
    assert!(perks > 500 && facts > 500 && with_perks > 1000);

    // The perks the docs give numbers for (UESP, the skill pages).
    let show = |edid: &str| {
        let (ranks, entries, conditions) = skyrim
            .get(edid)
            .unwrap_or_else(|| panic!("{edid} is in Skyrim.esm"));
        eprintln!("{edid}: ranks {ranks}, {conditions} conditions, {entries:?}");
        entries.clone()
    };
    let only = |edid: &str, ep: u8, f: u8, value: f32| {
        let e = show(edid);
        let found = e
            .iter()
            .find(|e| e.entry_point == ep)
            .unwrap_or_else(|| panic!("{edid}: no entry point {ep} in {e:?}"));
        assert_eq!(found.function, f, "{edid}");
        assert!(
            (found.value.expect("a float") - value).abs() < 1e-4,
            "{edid}: {:?}",
            found.value
        );
        found.clone()
    };
    use entry_point as ep;
    // Armsman: one-handed weapons do 20% more damage.
    let armsman = only(
        "Armsman00",
        ep::MOD_ATTACK_DAMAGE,
        function::MULTIPLY_VALUE,
        1.2,
    );
    assert!(armsman.tabs.iter().any(|(t, _)| *t == 1), "a weapon tab");
    only(
        "Armsman20",
        ep::MOD_ATTACK_DAMAGE,
        function::MULTIPLY_VALUE,
        1.4,
    );
    // Overdraw: bows do 20% more damage.
    only(
        "Overdraw00",
        ep::MOD_ATTACK_DAMAGE,
        function::MULTIPLY_VALUE,
        1.2,
    );
    // Juggernaut: heavy armor rates 20% more.
    only(
        "Juggernaut00",
        ep::MOD_ARMOR_RATING,
        function::MULTIPLY_VALUE,
        1.2,
    );
    // Shield Wall: the description says 20%, the record 10%.
    only(
        "ShieldWall00",
        ep::MOD_PERCENT_BLOCKED,
        function::MULTIPLY_VALUE,
        1.1,
    );
    // Novice Destruction: novice spells cost half.
    only(
        "DestructionNovice00",
        ep::MOD_SPELL_COST,
        function::MULTIPLY_VALUE,
        0.5,
    );
    // Sneak attacks multiply: 3 x 2 x 2.5 is the dagger's 15.
    let backstab = only(
        "Backstab",
        ep::MOD_SNEAK_ATTACK_MULT,
        function::MULTIPLY_VALUE,
        2.0,
    );
    assert_eq!(backstab.tabs, [(1, vec!["IsWeaponSkillType".to_owned()])]);
    only(
        "DeadlyAim",
        ep::MOD_SNEAK_ATTACK_MULT,
        function::MULTIPLY_VALUE,
        1.5,
    );
    only(
        "AssassinsBlade",
        ep::MOD_SNEAK_ATTACK_MULT,
        function::MULTIPLY_VALUE,
        2.5,
    );
    // Stealth: 20 points harder to detect.
    only(
        "Stealth00",
        ep::MOD_DETECTION_SNEAK_SKILL,
        function::ADD_VALUE,
        20.0,
    );
    // Light armor's own armor perk.
    only(
        "AgileDefender00",
        ep::MOD_ARMOR_RATING,
        function::MULTIPLY_VALUE,
        1.2,
    );
    // Muffled Movement is an ability, not an entry point.
    assert!(show("MuffledMovement").is_empty());
}
