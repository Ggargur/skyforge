//! Real game data. Run with:
//! `SKYRIM_DATA=/path/to/Data cargo test --release -p sky-world --test texture_paths -- --ignored --nocapture`

use std::collections::BTreeMap;
use std::path::PathBuf;

use sky_esp::Plugin;
use sky_world::normalize_texture_path;
use sky_world::water::water_texture_path;

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

/// Texture paths vanilla records reference that no vanilla archive holds.
const MISSING_IN_VANILLA: &[&str] = &[
    // Human mouth and werewolf texture sets that point at files the archives never held (the shipped assets use other names).
    "textures/actors/character/character assets/blankdetailmap.dds",
    "textures/actors/character/mouth/teethlowerhuman.dds",
    "textures/actors/character/mouth/teethlowerhuman_darkelf.dds",
    "textures/actors/character/mouth/teethupperhuman.dds",
    "textures/actors/character/mouth/teethupperhuman_darkelf.dds",
    "textures/actors/character/mouth/tonguehuman.dds",
    "textures/actors/character/mouth/tonguehuman_darkelf.dds",
    "textures/actors/character/werewolffemale/femalebody.dds",
    "textures/actors/character/werewolffemale/femalehands.dds",
    "textures/actors/character/werewolffemale/femalehead.dds",
    "textures/actors/character/werewolfmale/malebody.dds",
    "textures/actors/character/werewolfmale/malehands.dds",
    "textures/actors/character/werewolfmale/malehead.dds",
    "textures/actors/character/werewolfmale/malehead_msn.dds",
    // Wolf test texture set left in the records.
    "textures/actors/wolf/wolftest2_n.dds",
    // Cloud layers (Skyrim, Oblivion and Fallout 3 era names) whose texture files were never shipped:
    // every one sits in a layer its weather's NAM1 disables (but in the unused TESTCloudyRain),
    // so the game never reads them (#175).
    "textures/sky/oblivioncloudcloudylower01.dds",
    "textures/sky/oblivioncloudcloudyupper01.dds",
    "textures/sky/skyrimclouds02.dds",
    "textures/sky/skyrimclouds03.dds",
    "textures/sky/skyrimclouds04.dds",
    "textures/sky/skyrimclouds05.dds",
    "textures/sky/skyrimclouds06.dds",
    "textures/sky/wastelandcloudhorizon01.dds",
    "textures/sky/wastelandcloudhorizon02.dds",
    // First-person steel weapon texture sets: the files were never shipped.
    "textures/weapons/steel/1stpersonsteeldagger.dds",
    "textures/weapons/steel/1stpersonsteeldagger_n.dds",
    "textures/weapons/steel/1stpersonsteelmace.dds",
    "textures/weapons/steel/1stpersonsteelmace_n.dds",
    "textures/weapons/steel/1stpersonsteelsword.dds",
    "textures/weapons/steel/1stpersonsteelsword_n.dds",
];

fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var("SKYRIM_DATA").expect("set SKYRIM_DATA to the Data directory"))
}

fn vanilla_vfs(dir: &std::path::Path) -> sky_vfs::Vfs {
    let mut bsas: Vec<PathBuf> = std::fs::read_dir(dir)
        .expect("read data dir")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            let n = p
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            n.ends_with(".bsa")
                && (n.starts_with("skyrim - ")
                    || ["update", "dawnguard", "hearthfires", "dragonborn"]
                        .iter()
                        .any(|m| n.starts_with(m)))
        })
        .collect();
    bsas.sort();
    sky_vfs::Vfs::builder()
        .archives(&bsas)
        .build()
        .expect("vfs")
}

/// Normalised texture path of a texture subrecord, `None` for other
/// subrecords.
fn texture_ref(record: &[u8; 4], sub: &[u8; 4], text: &str) -> Option<String> {
    let is_txst = record == b"TXST" && sub[..3] == *b"TX0" && (b'0'..=b'7').contains(&sub[3]);
    let is_watr = record == b"WATR" && matches!(sub, b"NNAM" | b"NAM2" | b"NAM3" | b"NAM4");
    let is_clmt = record == b"CLMT" && matches!(sub, b"FNAM" | b"GNAM");
    let is_wthr = record == b"WTHR" && sub[1..] == *b"0TX" && sub[0] >= b'0';
    if text.trim().is_empty() || text.chars().any(char::is_control) {
        return None;
    }
    if is_watr {
        Some(water_texture_path(text))
    } else if is_txst || is_clmt || is_wthr {
        Some(normalize_texture_path(text))
    } else {
        None
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_record_texture_path_resolves_or_is_known_missing() {
    let dir = data_dir();
    let vfs = vanilla_vfs(&dir);
    let mut refs = 0usize;
    let mut missing: BTreeMap<String, String> = BTreeMap::new();
    for name in MASTERS {
        let plugin = Plugin::open(dir.join(name)).expect("open plugin");
        for rec in plugin.records().flatten() {
            let Ok(subs) = rec.subrecords() else { continue };
            for s in subs.flatten() {
                let Some(t) = texture_ref(&rec.signature().0, &s.signature.0, &s.as_zstring())
                else {
                    continue;
                };
                refs += 1;
                if !vfs.exists(&t) {
                    missing
                        .entry(t)
                        .or_insert_with(|| format!("{name} {} {}", rec.signature(), s.signature));
                }
            }
        }
    }
    let unexpected: Vec<_> = missing
        .iter()
        .filter(|(t, _)| !MISSING_IN_VANILLA.contains(&t.as_str()))
        .collect();
    let stale: Vec<_> = MISSING_IN_VANILLA
        .iter()
        .filter(|t| !missing.contains_key(**t))
        .collect();
    println!(
        "{refs} record texture references, {} distinct missing ({} allowlisted)",
        missing.len(),
        MISSING_IN_VANILLA.len()
    );
    for (t, ex) in &unexpected {
        println!("  UNEXPECTED {t}  e.g. {ex}");
    }
    for t in &stale {
        println!("  STALE allowlist entry {t}");
    }
    assert!(unexpected.is_empty(), "unexpected missing textures");
    assert!(stale.is_empty(), "allowlist entries that now resolve");
}
