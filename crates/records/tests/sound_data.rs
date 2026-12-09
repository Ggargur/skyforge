//! Real-data checks for the sound records. Run with:
//! `SKYRIM_DATA=/path/to/Data cargo test --release -p sky-records --test sound_data -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::PathBuf;

use sky_bsa::Archive;
use sky_esp::Plugin;
use sky_records::sound::{
    MUST_PALETTE, MUST_SILENT, MUST_SINGLE, SNDR_STANDARD, havok_material_id,
};
use sky_records::{
    Aspc, Dobj, Fstp, Fsts, Ipct, Ipds, Matt, Musc, Must, RecordBody, RecordView, Regn, Revb, Snct,
    Sndr, Sopm, Soun,
};

/// `Data\Sound\FX\x.wav` -> `sound/fx/x.wav`; paths without `Data\`
/// are relative to `Data\Sound\`.
fn vfs_path(stored: &str) -> String {
    let p = stored.replace('\\', "/").to_ascii_lowercase();
    let p = p.trim_start_matches('/');
    // A few vanilla paths are absolute build paths (`C:\...\Data\Sound\`).
    let p = p.rfind("/data/").map_or(p, |i| &p[i + 1..]);
    match p.strip_prefix("data/") {
        Some(rest) => rest.to_string(),
        None if p.starts_with("sound/") || p.starts_with("music/") => p.to_string(),
        None => format!("sound/{p}"),
    }
}

#[test]
#[ignore]
fn sound_records_decode_and_their_files_exist() {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("set SKYRIM_DATA"));
    let sounds = Archive::open(dir.join("Skyrim - Sounds.bsa")).expect("sounds bsa");
    let mut extra = Vec::new();
    for n in [
        "Dawnguard.bsa",
        "HearthFires.bsa",
        "Dragonborn.bsa",
        "Update.bsa",
    ] {
        if let Ok(a) = Archive::open(dir.join(n)) {
            extra.push(a);
        }
    }
    let exists = |p: &str| {
        let xwm = p.strip_suffix(".wav").map(|s| format!("{s}.xwm"));
        std::iter::once(&sounds)
            .chain(&extra)
            .any(|a| a.get(p).is_some() || xwm.as_deref().is_some_and(|x| a.get(x).is_some()))
    };
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let (mut files, mut missing, mut looping, mut tracks, mut silent) = (0, Vec::new(), 0, 0, 0);
    let mut tags: BTreeMap<String, usize> = BTreeMap::new();
    let mut region_sounds = 0;
    let mut havok_ids: Vec<(u32, String)> = Vec::new();
    let mut combat_music = None;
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
            let body = RecordBody::new(&rec).expect("body");
            let sig = rec.signature().to_string();
            macro_rules! check {
                ($t:ident) => {{
                    let v = $t::decode(&body, loc).unwrap_or_else(|e| panic!("{name} {sig}: {e}"));
                    assert_eq!(
                        v.subrecords_raw(),
                        body.data(),
                        "{sig} {:08X}",
                        rec.form_id()
                    );
                    v
                }};
            }
            let key: &'static str = match sig.as_str() {
                "SOUN" => {
                    assert!(check!(Soun).descriptor.is_some());
                    "SOUN"
                }
                "SNDR" => {
                    let s = check!(Sndr);
                    assert_eq!(s.kind, Some(SNDR_STANDARD));
                    if s.is_looping() {
                        looping += 1;
                    }
                    for f in &s.files {
                        files += 1;
                        let p = vfs_path(f);
                        if !exists(&p) {
                            missing.push(format!("{f} -> {p}"));
                        }
                    }
                    "SNDR"
                }
                "SNCT" => {
                    let c = check!(Snct);
                    assert!(c.volume.is_some_and(|v| (0.0..=1.0).contains(&v)));
                    "SNCT"
                }
                "SOPM" => {
                    let m = check!(Sopm);
                    if let Some(a) = m.attenuation {
                        assert!(a.min_distance >= 0.0 && a.max_distance >= a.min_distance);
                    }
                    "SOPM"
                }
                "MUSC" => {
                    check!(Musc);
                    "MUSC"
                }
                "MUST" => {
                    let t = check!(Must);
                    let kind = t.kind.expect("CNAM");
                    assert!([MUST_PALETTE, MUST_SINGLE, MUST_SILENT].contains(&kind));
                    if kind == MUST_SILENT {
                        silent += 1;
                    }
                    if let Some(f) = &t.file {
                        tracks += 1;
                        let p = vfs_path(f);
                        if !exists(&p) {
                            missing.push(p);
                        }
                    }
                    "MUST"
                }
                "ASPC" => {
                    check!(Aspc);
                    "ASPC"
                }
                "REGN" => {
                    let r = check!(Regn);
                    region_sounds += r.sound().map_or(0, |s| s.sounds.len());
                    "REGN"
                }
                "FSTS" => {
                    let s = check!(Fsts);
                    let n: u32 = s.counts.expect("XCNT").iter().sum();
                    assert_eq!(n as usize, s.footsteps.len(), "{}", s.edid);
                    "FSTS"
                }
                "FSTP" => {
                    let p = check!(Fstp);
                    *tags
                        .entry(p.tag.as_deref().unwrap_or("").to_string())
                        .or_default() += 1;
                    "FSTP"
                }
                "IPDS" => {
                    check!(Ipds);
                    "IPDS"
                }
                "IPCT" => {
                    check!(Ipct);
                    "IPCT"
                }
                "MATT" => {
                    let m = check!(Matt);
                    let n = m.name.as_deref().expect("MNAM");
                    havok_ids.push((havok_material_id(n), m.edid.to_string()));
                    "MATT"
                }
                "REVB" => {
                    let r = check!(Revb);
                    let d = r.data.expect("DATA");
                    assert!(d.decay_hf_ratio > 0 && d.density <= 100, "{}", r.edid);
                    "REVB"
                }
                "DOBJ" => {
                    let d = check!(Dobj);
                    if name == "Skyrim.esm" {
                        combat_music = d.get(b"BTMS");
                    }
                    "DOBJ"
                }
                _ => continue,
            };
            *counts.entry(key).or_default() += 1;
        }
    }
    println!("{counts:?}");
    println!(
        "{files} SNDR files ({looping} looping descriptors), {tracks} track files, {silent} silent tracks"
    );
    println!("{region_sounds} region sounds");
    let top: Vec<_> = tags.iter().filter(|(_, n)| **n > 2).collect();
    println!("FSTP tags used more than twice: {top:?}");
    println!(
        "{} missing files, e.g. {:?}",
        missing.len(),
        &missing[..missing.len().min(60)]
    );
    assert!(counts["SNDR"] > 3000 && counts["SOUN"] > 1000 && counts["MUST"] > 300);
    assert!(counts["MATT"] > 70 && counts["REVB"] >= 10);
    // MUSCombat.
    assert_eq!(combat_music.map(|f| f.raw()), Some(0x3418E));
    // nif.xml's SkyrimHavokMaterial values name these materials.
    for (id, edid) in [
        (3_741_512_247u32, "MaterialStone"),
        (131_151_687, "MaterialBrokenStone"),
        (1_848_600_814, "MaterialGrass"),
        (500_811_281, "MaterialWoodMedium"),
        (3_106_094_762, "MaterialDirt"),
        (398_949_039, "MaterialSnow"),
        (1_886_078_335, "MaterialStoneAsStairs"),
    ] {
        let found: Vec<&str> = havok_ids
            .iter()
            .filter(|(i, _)| *i == id)
            .map(|(_, e)| e.as_str())
            .collect();
        assert!(
            !found.is_empty(),
            "no MATT for Havok material {id} ({edid})"
        );
        println!("Havok material {id}: {found:?}");
    }
    assert!(
        missing.len() * 100 < files,
        "more than 1% of sound files missing"
    );
}
