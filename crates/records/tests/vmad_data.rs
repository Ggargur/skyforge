//! Every `VMAD` and `QUST` of the vanilla masters decodes and round-trips.
//! `SKYRIM_DATA=/path/to/Data cargo test --release -p sky-records --test vmad_data -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::PathBuf;

use sky_esp::{Plugin, Subrecords};
use sky_records::quest::Qust;
use sky_records::vmad::{Fragments, vmad_of};
use sky_records::{RecordBody, RecordView};

#[test]
#[ignore]
fn every_vanilla_vmad_round_trips() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let mut failures = Vec::new();
    for name in [
        "Skyrim.esm",
        "Update.esm",
        "Dawnguard.esm",
        "HearthFires.esm",
        "Dragonborn.esm",
    ] {
        let plugin = Plugin::open(dir.join(name)).expect("open");
        let localized = plugin.header().is_localized();
        let mut by_sig: BTreeMap<String, usize> = BTreeMap::new();
        let (mut quests, mut stage_frags, mut alias_scripts) = (0, 0, 0);
        for rec in plugin.records() {
            let rec = rec.expect("record");
            let body = RecordBody::new(&rec).expect("body");
            let raw = Subrecords::new(body.data())
                .filter_map(Result::ok)
                .find(|s| s.signature.0 == *b"VMAD")
                .map(|s| s.data);
            match vmad_of(&body) {
                Ok(Some(v)) => {
                    *by_sig.entry(body.signature.to_string()).or_default() += 1;
                    if Some(v.encode().as_slice()) != raw {
                        failures.push(format!("{name} {:08X}: re-encode differs", body.form_id));
                    }
                    if let Some(Fragments::Quest(q)) = &v.fragments {
                        stage_frags += q.stages.len();
                        alias_scripts += q.aliases.iter().map(|a| a.scripts.len()).sum::<usize>();
                    }
                }
                Ok(None) => {}
                Err(e) => failures.push(format!("{name}: {e}")),
            }
            if body.signature.0 == *b"QUST" {
                match Qust::decode(&body, localized) {
                    Ok(q) => {
                        quests += 1;
                        assert_eq!(q.subrecords_raw(), body.data());
                    }
                    Err(e) => failures.push(format!("{name}: {e}")),
                }
            }
        }
        eprintln!(
            "{name}: VMAD by record {by_sig:?}; QUST {quests}, stage fragments {stage_frags}, alias scripts {alias_scripts}"
        );
    }
    for f in failures.iter().take(20) {
        eprintln!("{f}");
    }
    assert!(failures.is_empty(), "{} failures", failures.len());
}
