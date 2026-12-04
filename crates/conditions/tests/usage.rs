//! Which condition functions and alias fill types the vanilla masters use
//! in quest stage log entries and aliases. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-conditions --release --test usage -- --ignored --nocapture`.

use std::collections::BTreeMap;
use std::path::PathBuf;

use sky_records::condition::Condition;
use sky_records::quest::{AliasFillType, AliasKind, Qust};
use sky_records::{RecordView, condition::function_name};
use sky_world::World;

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

fn count(m: &mut BTreeMap<String, usize>, conditions: &[Condition<'_>]) {
    for c in conditions {
        let name = function_name(c.function)
            .map(str::to_owned)
            .unwrap_or_else(|| format!("#{}", c.function));
        *m.entry(name).or_default() += 1;
    }
}

fn print(title: &str, m: &BTreeMap<String, usize>, n: usize) {
    let mut v: Vec<_> = m.iter().collect();
    v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    let total: usize = m.values().sum();
    eprintln!("{title}: {total} over {} kinds", m.len());
    for (k, c) in v.iter().take(n) {
        eprintln!("{c:>7} {k}");
    }
}

#[test]
#[ignore]
fn condition_and_fill_usage_over_vanilla_masters() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let world = World::open(&dir, &MASTERS).expect("world");
    let mut log_all = BTreeMap::new();
    let mut log_start = BTreeMap::new();
    let mut alias_start = BTreeMap::new();
    let mut fills = BTreeMap::new();
    let mut fill_conditions = BTreeMap::new();
    let mut quests = 0;
    for id in world.ids_with_signature(*b"QUST") {
        world
            .with_record(id, |info, body| {
                let q = Qust::decode(body, info.localized).expect("QUST");
                quests += 1;
                let start = q.data.is_some_and(|d| d.start_game_enabled());
                for s in &q.stages {
                    for e in &s.log_entries {
                        count(&mut log_all, &e.conditions);
                        if start {
                            count(&mut log_start, &e.conditions);
                        }
                    }
                }
                if start {
                    for a in &q.aliases {
                        count(&mut alias_start, &a.conditions);
                        let kind = match (a.kind, a.fill()) {
                            (_, AliasFillType::Specific(_)) => "specific reference",
                            (_, AliasFillType::UniqueActor(_)) => "unique actor",
                            (_, AliasFillType::SpecificLocation(_)) => "specific location",
                            (_, AliasFillType::LocationAliasRef { .. }) => {
                                "location alias reference"
                            }
                            (_, AliasFillType::RefAliasLocation { .. }) => {
                                "reference alias location"
                            }
                            (_, AliasFillType::External { .. }) => "external alias",
                            (_, AliasFillType::Create { .. }) => "created reference",
                            (_, AliasFillType::NearAlias { .. }) => "find matching near alias",
                            (_, AliasFillType::FromEvent { .. }) => "find matching from event",
                            (AliasKind::Reference, AliasFillType::FindMatching) => {
                                "find matching reference"
                            }
                            (AliasKind::Location, AliasFillType::FindMatching) => {
                                "find matching location"
                            }
                        };
                        let opt = if a.is_optional() {
                            "optional"
                        } else {
                            "required"
                        };
                        *fills.entry(format!("{kind} ({opt})")).or_default() += 1;
                        if !a.conditions.is_empty() {
                            *fill_conditions.entry(kind.to_owned()).or_default() += 1;
                        }
                    }
                }
            })
            .expect("record")
            .ok();
    }
    eprintln!("{quests} quests");
    print("log entry conditions, all quests", &log_all, 40);
    print(
        "log entry conditions, start-game-enabled quests",
        &log_start,
        30,
    );
    print(
        "alias conditions, start-game-enabled quests",
        &alias_start,
        40,
    );
    print("alias fill types, start-game-enabled quests", &fills, 30);
    print(
        "aliases with conditions, by fill type",
        &fill_conditions,
        30,
    );
}
