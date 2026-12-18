//! Every `SCEN` of the five masters decodes, and what it holds is
//! consistent: phases, actions inside the phases, packages and topics
//! that exist. Run with:
//! `SKYRIM_DATA=/path/to/Data cargo test --release -p sky-records --test scene_data -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::PathBuf;

use sky_esp::Plugin;
use sky_records::scene::{ACTION_DIALOGUE, ACTION_PACKAGE, ACTION_TIMER};
use sky_records::{RecordBody, RecordView, Scen};

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn scenes_of_the_masters_decode_strictly() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let mut kinds: BTreeMap<u16, usize> = BTreeMap::new();
    let mut unknown: BTreeMap<String, usize> = BTreeMap::new();
    let mut scenes = 0;
    for name in MASTERS {
        let plugin = Plugin::open(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        for rec in plugin.records() {
            let rec = rec.unwrap_or_else(|e| panic!("{name}: {e}"));
            if &rec.signature().0 != b"SCEN" {
                continue;
            }
            let id = rec.form_id();
            let body = RecordBody::new(&rec).unwrap_or_else(|e| panic!("{name}: {e}"));
            let s = Scen::decode(&body, false).unwrap_or_else(|e| panic!("{name} {id:08X}: {e}"));
            scenes += 1;
            assert_eq!(
                sky_records::emit_subrecords(&s.subrecords),
                body.data(),
                "{name} {id:08X}"
            );
            for u in &s.unknown {
                *unknown.entry(u.signature.to_string()).or_default() += 1;
            }
            assert!(s.quest.is_some(), "{name} {id:08X} has a quest");
            for a in &s.actions {
                *kinds.entry(a.kind).or_default() += 1;
                // An action runs inside the scene's phases.
                if !s.phases.is_empty() {
                    assert!(
                        a.start_phase <= a.end_phase && (a.end_phase as usize) < s.phases.len(),
                        "{name} {id:08X} action {} phases {}..{} of {}",
                        a.index,
                        a.start_phase,
                        a.end_phase,
                        s.phases.len()
                    );
                }
                match a.kind {
                    ACTION_DIALOGUE => assert!(a.topic.is_some(), "{name} {id:08X}"),
                    ACTION_PACKAGE => assert!(!a.packages.is_empty(), "{name} {id:08X}"),
                    ACTION_TIMER => assert!(a.seconds.is_some(), "{name} {id:08X}"),
                    _ => {}
                }
            }
        }
    }
    eprintln!("{scenes} scenes; actions by type {kinds:?}; undecoded: {unknown:?}");
    assert!(scenes > 1500, "{scenes}");
    assert!(unknown.is_empty(), "{unknown:?}");
}
