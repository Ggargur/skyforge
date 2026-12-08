//! Real-data decode and round trip of dialogue records. Run with:
//! `SKYRIM_DATA=/path/to/Data cargo test --release -p sky-records --test dialogue_data -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::PathBuf;

use sky_esp::Plugin;
use sky_records::dialogue::{SUBTYPE_HELLO, SUBTYPE_IDLE, SUBTYPE_SHARED_INFO};
use sky_records::{Dial, Dlbr, Info, RecordBody, RecordView, Vtyp};

#[test]
#[ignore]
fn dialogue_records_decode_and_round_trip() {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("set SKYRIM_DATA"));
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut subtypes: BTreeMap<String, usize> = BTreeMap::new();
    for name in [
        "Skyrim.esm",
        "Update.esm",
        "Dawnguard.esm",
        "HearthFires.esm",
        "Dragonborn.esm",
    ] {
        let plugin = Plugin::open(dir.join(name)).expect("plugin");
        let loc = plugin.header().is_localized();
        for rec in plugin.records().filter_map(Result::ok) {
            let sig = rec.signature().to_string();
            let body = RecordBody::new(&rec).expect("body");
            let id = rec.form_id();
            let (raw, unknown) = match sig.as_str() {
                "DIAL" => {
                    let v = Dial::decode(&body, loc).expect("DIAL");
                    *subtypes
                        .entry(String::from_utf8_lossy(&v.subtype()).into_owned())
                        .or_default() += 1;
                    (v.subrecords_raw(), v.unknown.len())
                }
                "INFO" => {
                    let v = Info::decode(&body, loc).expect("INFO");
                    for r in &v.responses {
                        assert!(r.number >= 1, "INFO {id:08X} response number 0");
                    }
                    if !v.responses.is_empty() {
                        *counts.entry("INFO with responses".into()).or_default() += 1;
                    }
                    (v.subrecords_raw(), v.unknown.len())
                }
                "DLBR" => {
                    let v = Dlbr::decode(&body, loc).expect("DLBR");
                    assert!(v.start.is_some(), "DLBR {id:08X} without a start");
                    (v.subrecords_raw(), v.unknown.len())
                }
                "VTYP" => {
                    let v = Vtyp::decode(&body, loc).expect("VTYP");
                    (v.subrecords_raw(), v.unknown.len())
                }
                _ => continue,
            };
            assert_eq!(raw, body.data(), "{sig} {id:08X}");
            if unknown > 0 {
                *counts.entry(format!("{sig} with unknown")).or_default() += 1;
            }
            *counts.entry(sig).or_default() += 1;
        }
    }
    println!("{counts:?}");
    println!("subtypes: {subtypes:?}");
    assert!(counts["DIAL"] > 19_000 && counts["INFO"] > 40_000);
    assert!(counts["DLBR"] > 3000 && counts["VTYP"] > 150);
    // Leftover subrecords are consumed, so nothing is unknown.
    assert!(!counts.contains_key("INFO with unknown"));
    let name = |s: [u8; 4]| String::from_utf8_lossy(&s).into_owned();
    assert!(subtypes[&name(SUBTYPE_HELLO)] > 100);
    assert!(subtypes[&name(SUBTYPE_IDLE)] > 40);
    assert!(subtypes[&name(SUBTYPE_SHARED_INFO)] > 100);
}
