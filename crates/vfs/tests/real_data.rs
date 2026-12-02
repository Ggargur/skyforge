//! Needs real game data: `SKYRIM_DATA=... cargo test -p sky-vfs --release -- --ignored --nocapture`

use std::path::PathBuf;
use std::time::Instant;

use sky_vfs::Vfs;

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn mount_vanilla_archives_and_loose_dir() {
    let data = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA not set"));
    let mut bsas: Vec<PathBuf> = std::fs::read_dir(&data)
        .expect("read data dir")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            let n = p
                .file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            n.starts_with("skyrim - ") && n.ends_with(".bsa")
        })
        .collect();
    bsas.sort();
    assert_eq!(bsas.len(), 17, "expected 17 vanilla archives");

    let t = Instant::now();
    let vfs = Vfs::builder()
        .archives(&bsas)
        .loose_dir(&data)
        .build()
        .expect("build");
    let dt = t.elapsed();
    println!("unique paths: {}; index build: {dt:?}", vfs.len());

    assert!(vfs.exists("Meshes\\Actors\\Character\\Character Assets\\skeleton.nif"));
    let bytes = vfs
        .read("meshes/actors/character/character assets/skeleton.nif")
        .expect("read skeleton");
    println!(
        "skeleton.nif: {} bytes, source {:?}",
        bytes.len(),
        vfs.source("meshes/actors/character/character assets/skeleton.nif")
    );
    assert!(bytes.starts_with(b"Gamebryo File Format"));
}
