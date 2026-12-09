//! Every `IDLE` and `FURN` of the five masters decodes strictly, and the
//! idle tree's links point at idles. Run with:
//! `SKYRIM_DATA=/path/to/Data cargo test --release -p sky-records --test idle_data -- --ignored --nocapture`

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

use sky_esp::Plugin;
use sky_records::{Furn, Idle, RecordBody, RecordView};

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn idles_and_furniture_of_the_masters_decode_strictly() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let mut unknown: BTreeMap<String, usize> = BTreeMap::new();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    // Skyrim.esm's idles and actions, and the parents its idles name
    // (same plugin: the FormIDs have no master byte to resolve). A root
    // idle's parent is the action (`AACT`) it plays for.
    let mut idles = HashSet::new();
    let mut parents = Vec::new();
    for name in MASTERS {
        let plugin = Plugin::open(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        for rec in plugin.records() {
            let rec = rec.unwrap_or_else(|e| panic!("{name}: {e}"));
            let sig = rec.signature().0;
            if &sig == b"AACT" && name == "Skyrim.esm" {
                idles.insert(rec.form_id());
                continue;
            }
            let body = RecordBody::new(&rec).unwrap_or_else(|e| panic!("{name}: {e}"));
            let (raw, unk) = match &sig {
                b"IDLE" => {
                    let v = Idle::decode(&body, false).unwrap_or_else(|e| panic!("{name}: {e}"));
                    if name == "Skyrim.esm" {
                        idles.insert(rec.form_id());
                        if !v.parent.is_null() {
                            parents.push(v.parent.raw());
                        }
                    }
                    (sky_records::emit_subrecords(&v.subrecords), v.unknown)
                }
                b"FURN" => {
                    let v = Furn::decode(&body, false).unwrap_or_else(|e| panic!("{name}: {e}"));
                    // A marker entry names a marker slot the furniture has.
                    for m in &v.markers {
                        assert!((0..24).contains(&m.index), "{name} {:08X}", rec.form_id());
                    }
                    (sky_records::emit_subrecords(&v.subrecords), v.unknown)
                }
                _ => continue,
            };
            *counts
                .entry(if &sig == b"IDLE" { "IDLE" } else { "FURN" })
                .or_default() += 1;
            assert_eq!(raw, body.data(), "{name} {:08X}", rec.form_id());
            for s in unk {
                *unknown
                    .entry(format!("{} {}", String::from_utf8_lossy(&sig), s.signature))
                    .or_default() += 1;
            }
        }
    }
    eprintln!("{counts:?}; undecoded subrecords: {unknown:?}");
    assert!(counts["IDLE"] > 3000 && counts["FURN"] > 500, "{counts:?}");
    let orphans = parents.iter().filter(|p| !idles.contains(p)).count();
    assert_eq!(orphans, 0, "parents that are neither idles nor actions");
    for sig in [
        "IDLE ENAM",
        "IDLE ANAM",
        "IDLE DNAM",
        "FURN MNAM",
        "FURN FNPR",
    ] {
        assert!(!unknown.contains_key(sig), "{sig} is read");
    }
}
