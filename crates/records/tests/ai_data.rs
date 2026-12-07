//! Every `NAVM`, `NAVI` and `PACK` of the five masters decodes strictly:
//! each field the views read is consumed whole (a short or long field is an
//! error). The views keep the raw subrecords, so re-emitting them is only a
//! check that nothing is dropped, not of the field layouts. Run with:
//! `SKYRIM_DATA=/path/to/Data cargo test --release -p sky-records --test ai_data -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::PathBuf;

use sky_esp::Plugin;
use sky_records::package::InputValue;
use sky_records::{Navi, Navm, Pack, RecordBody, RecordView, Typed};

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn navmeshes_and_packages_of_the_masters_decode_strictly() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let mut failures = 0usize;
    let mut unknown: BTreeMap<String, usize> = BTreeMap::new();
    let mut procedures: BTreeMap<String, usize> = BTreeMap::new();
    let mut speeds: BTreeMap<u8, usize> = BTreeMap::new();
    let mut locations: BTreeMap<i32, usize> = BTreeMap::new();
    let mut kinds: BTreeMap<u8, usize> = BTreeMap::new();
    let (mut tris, mut verts, mut links, mut doors) = (0usize, 0usize, 0usize, 0usize);
    for name in MASTERS {
        let plugin = Plugin::open(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        let t0 = std::time::Instant::now();
        for rec in plugin.records() {
            let rec = rec.unwrap_or_else(|e| panic!("{name}: {e}"));
            let sig = rec.signature().0;
            if !matches!(&sig, b"NAVM" | b"NAVI" | b"PACK") {
                continue;
            }
            let body = RecordBody::new(&rec).unwrap_or_else(|e| panic!("{name}: {e}"));
            let typed = match &sig {
                b"NAVM" => Navm::decode(&body, false).map(|v| {
                    if let Some(g) = &v.geometry {
                        tris += g.triangle_count();
                        verts += g.vertex_count();
                        links += g.edge_link_count();
                        doors += g.door_triangles().count();
                    }
                    *counts.entry("NAVM").or_default() += 1;
                    Typed::Navm(v)
                }),
                b"NAVI" => Navi::decode(&body, false).map(|v| {
                    *counts.entry("NAVI").or_default() += 1;
                    *counts.entry("NVMI").or_default() += v.infos.len();
                    Typed::Navi(v)
                }),
                _ => Pack::decode(&body, false).map(|v| {
                    *counts.entry("PACK").or_default() += 1;
                    if let Some(g) = v.general {
                        *speeds.entry(g.preferred_speed).or_default() += 1;
                        *kinds.entry(g.kind).or_default() += 1;
                    }
                    for p in v.procedures() {
                        *procedures.entry(p.to_owned()).or_default() += 1;
                    }
                    for i in &v.inputs {
                        if let InputValue::Location(l) = i.value {
                            *locations.entry(l.kind).or_default() += 1;
                        }
                    }
                    Typed::Pack(v)
                }),
            };
            match typed {
                Ok(t) => {
                    for s in match &t {
                        Typed::Navm(v) => &v.unknown,
                        Typed::Navi(v) => &v.unknown,
                        Typed::Pack(v) => &v.unknown,
                        _ => unreachable!(),
                    } {
                        *unknown
                            .entry(format!("{} {}", String::from_utf8_lossy(&sig), s.signature))
                            .or_default() += 1;
                    }
                    if t.subrecords_raw() != body.data() {
                        failures += 1;
                        eprintln!("RAW SUBRECORDS LOST {:08X}", rec.form_id());
                    }
                }
                Err(e) => {
                    failures += 1;
                    eprintln!("{name}: {e}");
                }
            }
        }
        eprintln!("{name}: {counts:?} in {:.2?}", t0.elapsed());
    }
    eprintln!(
        "navmesh totals: {verts} vertices, {tris} triangles, {links} edge links, {doors} door triangles"
    );
    eprintln!("undecoded subrecords: {unknown:?}");
    eprintln!("package kinds (PKDT type): {kinds:?}");
    eprintln!("preferred speeds: {speeds:?}");
    eprintln!("location kinds: {locations:?}");
    eprintln!("procedures in templates: {procedures:?}");
    assert_eq!(failures, 0);
    assert!(
        !unknown.contains_key("PACK QNAM"),
        "the owner quest is decoded"
    );
}
