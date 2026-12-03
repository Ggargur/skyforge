//! Real-data checks; run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-pex --release -- --ignored --nocapture`.

use sky_bsa::Archive;
use sky_pex::{Opcode, Pex};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

const VANILLA: [&str; 4] = [
    "Update.bsa",
    "Dawnguard.bsa",
    "HearthFires.bsa",
    "Dragonborn.bsa",
];

fn data_dir() -> Option<PathBuf> {
    std::env::var_os("SKYRIM_DATA").map(PathBuf::from)
}

fn vanilla_archives(dir: &Path) -> Vec<PathBuf> {
    let mut v = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with("Skyrim - ") && name.ends_with(".bsa")
                || VANILLA.contains(&name.as_str())
            {
                v.push(e.path());
            }
        }
    }
    v.sort();
    v
}

#[test]
#[ignore]
fn every_vanilla_pex_parses_and_round_trips() {
    let Some(dir) = data_dir() else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let mut total = 0usize;
    let mut failures = Vec::new();
    let mut hist: BTreeMap<Opcode, u64> = BTreeMap::new();
    let (mut t_parse, mut t_write) = (0.0f64, 0.0f64);
    for path in vanilla_archives(&dir) {
        let archive = Archive::open(&path).expect("open archive");
        let mut n = 0;
        for entry in archive.files() {
            if !entry.path().ends_with(".pex") {
                continue;
            }
            n += 1;
            total += 1;
            let data = archive.read(entry).expect("read entry");
            let t = Instant::now();
            let parsed = Pex::parse(&data);
            t_parse += t.elapsed().as_secs_f64();
            match parsed {
                Err(e) => failures.push(format!("{}: parse: {e}", entry.path())),
                Ok(pex) => {
                    let t = Instant::now();
                    let out = pex.write().expect("write");
                    t_write += t.elapsed().as_secs_f64();
                    if out[..] != data[..] {
                        failures.push(format!("{}: round trip differs", entry.path()));
                    }
                    for o in &pex.objects {
                        let funcs = o
                            .states
                            .iter()
                            .flat_map(|s| s.functions.iter().map(|f| &f.function))
                            .chain(
                                o.properties
                                    .iter()
                                    .flat_map(|p| p.getter().into_iter().chain(p.setter())),
                            );
                        for f in funcs {
                            for i in &f.instructions {
                                if let Err(e) = i.validate_args() {
                                    failures.push(format!("{}: {e}", entry.path()));
                                }
                                *hist.entry(i.op).or_default() += 1;
                            }
                        }
                    }
                }
            }
        }
        eprintln!("{}: {n} pex", path.display());
    }
    eprintln!("total {total} pex, {} failures", failures.len());
    eprintln!("parse {t_parse:.3}s, write {t_write:.3}s");
    for (op, n) in &hist {
        eprintln!("{:>20} {n}", op.mnemonic());
    }
    for f in failures.iter().take(20) {
        eprintln!("FAIL {f}");
    }
    assert!(total > 0, "no .pex found");
    assert!(failures.is_empty(), "{} failures", failures.len());
}

fn read_script(dir: &Path, name: &str) -> Vec<u8> {
    let archive = Archive::open(dir.join("Skyrim - Misc.bsa")).expect("open Misc.bsa");
    let entry = archive.get(name).expect("script present");
    archive.read(entry).expect("read").into_owned()
}

#[test]
#[ignore]
fn disassembles_well_known_scripts() {
    let Some(dir) = data_dir() else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let data = read_script(&dir, "scripts/defaultequipitemonload.pex");
    let pex = Pex::parse(&data).expect("parse");
    let text = sky_pex::disassemble(&pex);
    eprintln!("{text}");
    assert!(text.contains(".object defaultEquipItemOnLoad"));
    assert!(text.contains("CallMethod"));

    let data = read_script(&dir, "scripts/actor.pex");
    let pex = Pex::parse(&data).expect("parse");
    let text = sky_pex::disassemble(&pex);
    assert!(text.contains(".object Actor ObjectReference"));
    let obj = pex.find_object("actor").expect("Actor object");
    let state = pex.find_state(obj, "").expect("default state");
    let scripted = pex
        .find_function(state, "GetActorBase")
        .expect("GetActorBase");
    assert!(!scripted.is_native() && !scripted.instructions.is_empty());
    let native = pex
        .find_function(state, "SetIntimidated")
        .expect("SetIntimidated");
    assert!(native.is_native() && native.instructions.is_empty());
    assert!(text.contains(".function SetIntimidated native"));
    assert!(!text.contains(".function GetActorBase native"));

    // Truncation sweep over a real script: always an error, never a panic.
    for n in (0..data.len()).step_by(7) {
        assert!(Pex::parse(&data[..n]).is_err());
    }
}
