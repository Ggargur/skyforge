//! Every `AVIF` of the five masters decodes strictly, and the eighteen
//! skills have their learning values (`AVSK`) and a perk tree whose
//! nodes lead only to nodes it has. Run with:
//! `SKYRIM_DATA=/path/to/Data cargo test --release -p sky-records --test avif_data -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::PathBuf;

use sky_esp::Plugin;
use sky_records::{Avif, RecordBody, RecordView};

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

/// The skills' editor ids (Illusion's is the old school's name).
const SKILLS: [&str; 18] = [
    "AVOneHanded",
    "AVTwoHanded",
    "AVMarksman",
    "AVBlock",
    "AVSmithing",
    "AVHeavyArmor",
    "AVLightArmor",
    "AVPickpocket",
    "AVLockpicking",
    "AVSneak",
    "AVAlchemy",
    "AVSpeechcraft",
    "AVAlteration",
    "AVConjuration",
    "AVDestruction",
    "AVMysticism",
    "AVRestoration",
    "AVEnchanting",
];

/// A skill's learning values, node count, perk count and problems.
type Skill = (Option<[f32; 4]>, usize, usize, Vec<String>);

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_skills_of_the_masters_have_learning_values_and_perk_trees() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let mut records = 0usize;
    // The last version of each skill: (learning, nodes, perks, max index).
    let mut skills: BTreeMap<String, Skill> = BTreeMap::new();
    for name in MASTERS {
        let plugin = Plugin::open(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        let localized = plugin.header().is_localized();
        for rec in plugin.records() {
            let rec = rec.unwrap_or_else(|e| panic!("{name}: {e}"));
            if rec.signature().0 != *b"AVIF" {
                continue;
            }
            let body = RecordBody::new(&rec).unwrap_or_else(|e| panic!("{name}: {e}"));
            let a = Avif::decode(&body, localized)
                .unwrap_or_else(|e| panic!("{name} {:08X}: {e}", rec.form_id()));
            records += 1;
            assert!(a.unknown.is_empty(), "{}: {:?}", a.edid, a.unknown);
            if !SKILLS.iter().any(|s| s.eq_ignore_ascii_case(&a.edid)) {
                continue;
            }
            let mut problems = Vec::new();
            let indices: Vec<u32> = a.nodes.iter().map(|n| n.index).collect();
            for n in &a.nodes {
                for c in &n.children {
                    if !indices.contains(c) {
                        problems.push(format!("node {} leads to missing {c}", n.index));
                    }
                }
            }
            if a.nodes.first().is_some_and(|n| !n.perk.is_null()) {
                problems.push("the first node has a perk".into());
            }
            let perks = a.nodes.iter().filter(|n| !n.perk.is_null()).count();
            skills.insert(
                a.edid.to_string(),
                (
                    a.skill
                        .map(|s| [s.use_mult, s.use_offset, s.improve_mult, s.improve_offset]),
                    a.nodes.len(),
                    perks,
                    problems,
                ),
            );
        }
    }
    eprintln!("{records} AVIF records");
    for s in SKILLS {
        let (learn, nodes, perks, problems) = skills
            .get(s)
            .unwrap_or_else(|| panic!("{s} missing"))
            .clone();
        eprintln!("{s}: AVSK {learn:?}, {nodes} nodes, {perks} perks");
        let learn = learn.unwrap_or_else(|| panic!("{s} has no AVSK"));
        assert!(learn[0] > 0.0 && learn[2] > 0.0, "{s}: {learn:?}");
        // Light Armor has the fewest: six nodes (ranks share one).
        assert!(perks >= 6, "{s}: {perks} perks");
        assert!(problems.is_empty(), "{s}: {problems:?}");
    }
    // UESP "Skyrim:Leveling": One-handed 6.3, 0, 2, 0; Sneak 11.25, 0,
    // 0.5, 120; Lockpicking's use offset 10.
    let one = skills["AVOneHanded"].0.unwrap();
    assert_eq!(one, [6.3, 0.0, 2.0, 0.0]);
    let sneak = skills["AVSneak"].0.unwrap();
    assert_eq!(sneak, [11.25, 0.0, 0.5, 120.0]);
    assert_eq!(skills["AVLockpicking"].0.unwrap()[1], 10.0);
}
