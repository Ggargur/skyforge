//! Loading screens over the vanilla masters. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it load_screens_real:: -- --ignored --nocapture`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use sky_papyrus::{MemoryLog, MemorySource};
use sky_records::RecordView;
use sky_records::load_screen::Lscr;
use sky_runtime::Runtime;
use sky_runtime::load_screens::load_screens;
use sky_world::World;

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_loading_screen_decodes_and_some_can_be_shown() {
    let dir = PathBuf::from(std::env::var_os("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    let ids = world.ids_with_signature(*b"LSCR");
    let mut unknown = BTreeSet::new();
    let mut fields: BTreeMap<&str, usize> = BTreeMap::new();
    let mut functions: BTreeMap<String, usize> = BTreeMap::new();
    let screens = load_screens(&world);
    for c in screens.iter().flat_map(|s| &s.conditions) {
        *functions.entry(c.function_name()).or_default() += 1;
    }
    for &id in &ids {
        world
            .with_record(id, |info, body| {
                let s = Lscr::decode(body, info.localized).expect("decodes");
                unknown.extend(s.unknown.iter().map(|u| format!("{:?}", u.signature)));
                for (name, there) in [
                    ("DESC", s.description.is_some()),
                    ("NNAM", s.model.is_some()),
                    ("SNAM", s.scale.is_some()),
                    ("RNAM", s.rotation.is_some()),
                    ("ONAM", s.rotation_limits.is_some()),
                    ("XNAM", s.offset.is_some()),
                    ("MOD2", s.camera_path.is_some()),
                ] {
                    *fields.entry(name).or_default() += usize::from(there);
                }
                if let Some([low, high]) = s.rotation_limits {
                    assert!(low <= high, "{id:?}: {low} {high}");
                }
                if let Some(f) = s.scale {
                    assert!(f.is_finite() && f > 0.0, "{id:?}: {f}");
                }
            })
            .expect("record")
            .expect("body");
    }
    println!("{} LSCR, {} with a text", ids.len(), screens.len());
    println!("fields: {fields:?}");
    println!("conditions: {functions:?}");
    assert!(ids.len() > 100, "{}", ids.len());
    assert!(unknown.is_empty(), "{unknown:?}");
    assert!(fields["DESC"] > 100 && fields["NNAM"] > 100);

    let mut rt = Runtime::new(world, MemorySource::default(), MemoryLog::default());
    rt.start_new_game().expect("startup");
    let shown: BTreeSet<_> = (0..2000)
        .filter_map(|_| rt.pick_load_screen(&screens))
        .collect();
    println!("{} screens hold at a new game", shown.len());
    assert!(shown.len() > 20, "{}", shown.len());
}
