//! Integration test against real game data. Run with:
//! `SKYRIM_DATA=/path/to/Data cargo test --release -p sky-records -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::PathBuf;

use sky_bsa::Archive;
use sky_esp::Plugin;
use sky_records::{RecordBody, RecordView, StringTables, Typed, Weap, decode};

fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var("SKYRIM_DATA").expect("set SKYRIM_DATA to the Data directory"))
}

/// Finds `path` (lowercase, forward slashes) in the interface archive first,
/// then in any other archive, then as a loose file.
fn read_string_file(archives: &[Archive], dir: &std::path::Path, path: &str) -> Option<Vec<u8>> {
    for a in archives {
        if let Some(e) = a.get(path) {
            return a.read(e).ok().map(|c| c.into_owned());
        }
    }
    std::fs::read(dir.join(path)).ok()
}

fn load_tables(archives: &[Archive], dir: &std::path::Path, stem: &str) -> StringTables {
    let get = |ext: &str| read_string_file(archives, dir, &format!("strings/{stem}_english.{ext}"));
    let (s, d, i) = (get("strings"), get("dlstrings"), get("ilstrings"));
    StringTables::from_bytes(s.as_deref(), d.as_deref(), i.as_deref())
        .unwrap_or_else(|e| panic!("{stem}: {e}"))
}

#[test]
#[ignore]
fn decode_all_supported_records() {
    let dir = data_dir();
    // Interface archive first, then the others.
    let mut archives =
        vec![Archive::open(dir.join("Skyrim - Interface.bsa")).expect("interface bsa")];
    for n in [
        "Skyrim - Misc.bsa",
        "Update.bsa",
        "Dawnguard.bsa",
        "HearthFires.bsa",
        "Dragonborn.bsa",
    ] {
        if let Ok(a) = Archive::open(dir.join(n)) {
            archives.push(a);
        }
    }

    let mut total_failures = 0usize;
    let mut seen = std::collections::HashSet::new();
    let mut skyrim_tables = None;
    for name in [
        "Skyrim.esm",
        "Update.esm",
        "Dawnguard.esm",
        "HearthFires.esm",
        "Dragonborn.esm",
    ] {
        let plugin = Plugin::open(dir.join(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        let localized = plugin.header().is_localized();
        let stem = name.trim_end_matches(".esm").to_ascii_lowercase();
        let tables = load_tables(&archives, &dir, &stem);
        println!(
            "{name}: localized={localized} strings={} dl={} il={}",
            tables.strings.len(),
            tables.dlstrings.len(),
            tables.ilstrings.len()
        );

        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        let (mut failures, mut named, mut unresolved, mut unknown_subs) = (0usize, 0, 0, 0);
        let mut round_trip_ok = 0usize;
        for rec in plugin.records() {
            let rec = rec.unwrap_or_else(|e| panic!("{name}: {e}"));
            let body = RecordBody::new(&rec).unwrap_or_else(|e| panic!("{name}: {e}"));
            match decode(&body, localized) {
                Ok(Some(t)) => {
                    if t.subrecords_raw() == body.data() {
                        round_trip_ok += 1;
                    } else {
                        failures += 1;
                        println!(
                            "  ROUND-TRIP MISMATCH {} {:08X}",
                            rec.signature(),
                            rec.form_id()
                        );
                    }
                    *counts.entry(rec.signature().to_string()).or_default() += 1;
                    let full = match &t {
                        Typed::Weap(v) => {
                            unknown_subs += v.unknown.len();
                            v.full.as_ref()
                        }
                        Typed::Armo(v) => v.full.as_ref(),
                        Typed::Npc(v) => v.full.as_ref(),
                        Typed::Misc(v) => v.full.as_ref(),
                        Typed::Book(v) => v.full.as_ref(),
                        Typed::Alch(v) => v.full.as_ref(),
                        Typed::Ingr(v) => v.full.as_ref(),
                        _ => None,
                    };
                    if let Some(f) = full {
                        match f.resolve(&tables) {
                            Some(_) => named += 1,
                            None => unresolved += 1,
                        }
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    failures += 1;
                    let kind = format!("{} {:?} {}", e.record, e.subrecord, e.kind);
                    if seen.insert(kind) {
                        println!("  FAIL {e}");
                    }
                }
            }
        }
        println!("  decoded {counts:?}");
        println!(
            "  names resolved={named} unresolved={unresolved} weap-unknown-subs={unknown_subs} byte-identical round trips={round_trip_ok} failures={failures}"
        );
        total_failures += failures;
        if name == "Skyrim.esm" {
            skyrim_tables = Some((plugin, tables));
        }
    }

    let (plugin, tables) = skyrim_tables.expect("Skyrim.esm");

    // Landscape sanity: quadrants, VTXT positions, normals pointing up.
    let (mut lands, mut up, mut normals, mut max_layers) = (0usize, 0usize, 0usize, 0usize);
    for rec in plugin.records().filter_map(Result::ok) {
        if rec.signature() != b"LAND" {
            continue;
        }
        let body = RecordBody::new(&rec).expect("body");
        let land = sky_records::Land::decode(&body, false).expect("LAND");
        lands += 1;
        let mut per_quad = [0usize; 4];
        for l in &land.layers {
            let (q, pts) = match l {
                sky_records::LandLayer::Base { quadrant, .. } => (*quadrant, &[][..]),
                sky_records::LandLayer::Alpha {
                    quadrant, points, ..
                } => (*quadrant, &points[..]),
            };
            assert!(q < 4, "quadrant {q}");
            assert!(pts.iter().all(|p| p.position < 289));
            if !pts.is_empty() {
                per_quad[usize::from(q)] += 1;
            }
        }
        max_layers = max_layers.max(per_quad.into_iter().max().unwrap_or(0));
        for i in 0..sky_records::land::LAND_POINTS {
            if let Some(n) = land.normal(i) {
                normals += 1;
                up += usize::from(n[2] > 0);
            }
        }
    }
    println!(
        "LAND: {lands} records, max alpha layers per quadrant {max_layers}, normals with z>0 {up}/{normals}"
    );
    assert!(up as f64 > normals as f64 * 0.99, "VNML z should point up");

    // Sanity check: Iron Sword.
    let iron = plugin
        .records()
        .filter_map(Result::ok)
        .find(|r| r.signature() == b"WEAP" && r.form_id() == 0x00012EB7)
        .expect("Iron Sword record");
    let body = RecordBody::new(&iron).expect("body");
    let w = Weap::decode(&body, plugin.header().is_localized()).expect("decode");
    let name = w.full.as_ref().and_then(|f| f.resolve(&tables));
    println!(
        "WEAP 00012EB7 {} => {:?} damage={:?}",
        w.edid,
        name,
        w.data.map(|d| d.damage)
    );
    assert_eq!(name, Some("Iron Sword"));

    // Nords regenerate like UESP's defaults: HealRate 0.7, StaminaRate 5
    // (5% a second), MagickaRate 3; unarmed damage 4.
    let nord = plugin
        .records()
        .filter_map(Result::ok)
        .find(|r| r.signature() == b"RACE" && r.form_id() == 0x00013746)
        .expect("NordRace");
    let body = RecordBody::new(&nord).expect("body");
    let d = sky_records::Race::decode(&body, false)
        .expect("decode")
        .data
        .expect("DATA");
    println!("NordRace DATA {d:?}");
    assert_eq!(d.starting_health, 50.0);
    assert_eq!(
        (d.health_regen, d.stamina_regen, d.magicka_regen),
        (0.7, 5.0, 3.0)
    );
    assert_eq!(d.unarmed_damage, 4.0);
    assert_eq!(total_failures, 0, "decode failures");
}

#[test]
#[ignore]
fn climates_and_weathers_decode_and_round_trip() {
    use sky_records::weather::{TimeOfDay, WeatherColor};
    use sky_records::{Clmt, Wthr};

    let dir = data_dir();
    let plugin = Plugin::open(dir.join("Skyrim.esm")).expect("Skyrim.esm");
    let (mut climates, mut weathers, mut full_tables) = (0, 0, 0);
    for rec in plugin.records().filter_map(Result::ok) {
        let body = RecordBody::new(&rec).expect("body");
        match rec.signature().to_string().as_str() {
            "CLMT" => {
                let c = Clmt::decode(&body, false).expect("CLMT");
                assert_eq!(c.subrecords_raw(), body.data(), "{}", c.edid);
                assert!(c.timing.is_some() && !c.weathers.is_empty(), "{}", c.edid);
                climates += 1;
            }
            "WTHR" => {
                let w = Wthr::decode(&body, false).expect("WTHR");
                assert_eq!(w.subrecords_raw(), body.data(), "{}", w.edid);
                assert!(w.fog.is_some() && w.data.is_some(), "{}", w.edid);
                if w.colors.len() == 17 {
                    full_tables += 1;
                    assert_eq!(w.directional_ambient.len(), 4, "{}", w.edid);
                }
                if w.edid == "SkyrimClear" {
                    // Stars show at night only; the day sky is blue.
                    let day = w
                        .color(WeatherColor::SkyUpper, TimeOfDay::Day)
                        .expect("sky");
                    assert!(day[2] > day[0]);
                    assert_eq!(
                        w.color(WeatherColor::Stars, TimeOfDay::Night),
                        Some([255, 255, 255, 0])
                    );
                    assert_eq!(w.cloud_textures.len(), 12);
                }
                weathers += 1;
            }
            "SPGD" => {
                let p = sky_records::Spgd::decode(&body, false).expect("SPGD");
                assert_eq!(p.subrecords_raw(), body.data(), "{}", p.edid);
                let d = p.data.expect("DATA");
                assert!(d.kind <= 1, "{}: {d:?}", p.edid);
                if p.edid == "RainParticles" {
                    assert_eq!(d.gravity_velocity, 675.0);
                    assert_eq!(d.box_size, Some(1300));
                    assert!(p.texture.is_some());
                }
            }
            _ => {}
        }
    }
    println!("{climates} climates, {weathers} weathers, {full_tables} with 17 colour slots");
    assert_eq!((climates, weathers), (6, 84));
    assert!(full_tables >= 72);
}

#[test]
#[ignore]
fn grasses_decode_and_round_trip() {
    use sky_records::Gras;

    let dir = data_dir();
    let plugin = Plugin::open(dir.join("Skyrim.esm")).expect("Skyrim.esm");
    let mut n = 0;
    for rec in plugin.records().filter_map(Result::ok) {
        if rec.signature().to_string() != "GRAS" {
            continue;
        }
        let body = RecordBody::new(&rec).expect("body");
        let g = Gras::decode(&body, false).expect("GRAS");
        assert_eq!(g.subrecords_raw(), body.data(), "{}", g.edid);
        let d = g.data.expect("DATA");
        assert!(d.density <= 100 && d.water_type <= 7, "{}: {d:?}", g.edid);
        assert!(
            g.model
                .as_deref()
                .is_some_and(|m| m.to_ascii_lowercase().ends_with(".nif")),
            "{}",
            g.edid
        );
        println!(
            "{:32} dens {:3} slope {:2}..{:2} water {:4}/{} pos {:5.1} h {:4.2} c {:4.2} wave {:5.2} fl {:#x} {}",
            g.edid,
            d.density,
            d.min_slope,
            d.max_slope,
            d.units_from_water,
            d.water_type,
            d.position_range,
            d.height_range,
            d.color_range,
            d.wave_period,
            d.flags,
            g.model.as_deref().unwrap_or_default()
        );
        n += 1;
    }
    println!("{n} grasses");
    assert!(n >= 20);
}
