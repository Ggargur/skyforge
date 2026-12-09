//! Real-data round trip for factions, relationships, form lists, leveled
//! item lists and the lock/location subrecords of placed references. Run with:
//! `SKYRIM_DATA=/path/to/Data cargo test --release -p sky-records --test social_data -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::PathBuf;

use sky_esp::Plugin;
use sky_records::{Achr, Fact, Flst, Lvli, Npc, RecordBody, RecordView, Refr, Rela};

#[test]
#[ignore]
fn social_records_decode_and_round_trip() {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("set SKYRIM_DATA"));
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for name in [
        "Skyrim.esm",
        "Update.esm",
        "Dawnguard.esm",
        "HearthFires.esm",
        "Dragonborn.esm",
    ] {
        let plugin = Plugin::open(dir.join(name)).expect("plugin");
        for rec in plugin.records().filter_map(Result::ok) {
            let sig = rec.signature().to_string();
            if !["FACT", "RELA", "FLST", "LVLI", "REFR", "ACHR", "NPC_"].contains(&sig.as_str()) {
                continue;
            }
            let body = RecordBody::new(&rec).expect("body");
            let (raw, extra) = match sig.as_str() {
                "FACT" => {
                    let v = Fact::decode(&body, false).expect("FACT");
                    if let Some(vv) = v.vendor.filter(|_| v.vendor_chest.is_some()) {
                        *counts
                            .entry(format!(
                                "VENV stolen={} invert={}",
                                vv.buys_stolen, vv.not_in_list
                            ))
                            .or_default() += 1;
                        if vv.buys_stolen {
                            eprintln!("fence {:08X} {}", rec.form_id(), v.edid);
                        }
                    }
                    (v.subrecords_raw(), v.relations.len())
                }
                "RELA" => {
                    let v = Rela::decode(&body, false).expect("RELA");
                    assert!(v.rank.is_some_and(|r| r <= 8), "{:08X}", rec.form_id());
                    (v.subrecords_raw(), 0)
                }
                "FLST" => {
                    let v = Flst::decode(&body, false).expect("FLST");
                    (v.subrecords_raw(), v.forms.len())
                }
                "LVLI" => {
                    let v = Lvli::decode(&body, false).expect("LVLI");
                    (v.subrecords_raw(), v.entries.len())
                }
                "REFR" => {
                    let v = Refr::decode(&body, false).expect("REFR");
                    (v.subrecords_raw(), usize::from(v.0.lock.is_some()))
                }
                "ACHR" => {
                    let v = Achr::decode(&body, false).expect("ACHR");
                    (
                        v.subrecords_raw(),
                        usize::from(v.0.persistent_location.is_some()),
                    )
                }
                _ => {
                    let v = Npc::decode(&body, false).expect("NPC_");
                    (v.subrecords_raw(), v.factions.len())
                }
            };
            assert_eq!(raw, body.data(), "{sig} {:08X}", rec.form_id());
            *counts.entry(sig).or_default() += 1;
            if extra > 0 {
                *counts.entry("with data".to_owned()).or_default() += 1;
            }
        }
    }
    println!("{counts:?}");
    assert!(counts["FACT"] > 1000 && counts["RELA"] > 500 && counts["FLST"] > 1000);
}
