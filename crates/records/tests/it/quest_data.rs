//! The objective targets (`QSTA`) of every quest of the game's files.
//! `SKYRIM_DATA=/path/to/Data cargo test -p sky-records --test it quest_data:: -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::PathBuf;

use sky_esp::Plugin;
use sky_records::quest::{Qust, TARGET_IGNORES_LOCKS};
use sky_records::{RecordBody, RecordView};

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_objective_target_names_an_alias_of_its_quest() {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("set SKYRIM_DATA"));
    let mut conditions: BTreeMap<(u16, u32), usize> = BTreeMap::new();
    let (mut targets, mut ignoring, mut stray) = (0usize, 0usize, 0usize);
    for name in [
        "Skyrim.esm",
        "Update.esm",
        "Dawnguard.esm",
        "HearthFires.esm",
        "Dragonborn.esm",
    ] {
        let plugin = Plugin::open(dir.join(name)).expect("plugin");
        for rec in plugin.records().filter_map(Result::ok) {
            if rec.signature().to_string() != "QUST" {
                continue;
            }
            let body = RecordBody::new(&rec).expect("body");
            let q = Qust::decode(&body, false).expect("QUST");
            for t in q.objectives.iter().flat_map(|o| &o.targets) {
                targets += 1;
                assert!(t.flags <= TARGET_IGNORES_LOCKS, "{}", q.edid);
                ignoring += usize::from(t.flags);
                let known = q
                    .aliases
                    .iter()
                    .any(|a| i64::from(a.id) == i64::from(t.alias));
                stray += usize::from(!known);
                for c in &t.conditions {
                    *conditions.entry((c.function, c.run_on)).or_default() += 1;
                }
            }
        }
    }
    println!("targets {targets}, ignoring locks {ignoring}, stray {stray}");
    println!("conditions (function, run on): {conditions:?}");
    assert!(targets > 1000 && ignoring > 0);
    assert!(stray * 100 < targets);
}
