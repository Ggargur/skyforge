//! Lists the files of the vanilla archives in `SKYRIM_DATA` under a
//! folder prefix, sorted.
//!
//! `cargo run -p sky-vfs --example vfsls -- meshes/actors/character/_1stperson`

use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let prefix = std::env::args().nth(1).unwrap_or_default();
    let data = PathBuf::from(std::env::var("SKYRIM_DATA")?);
    let mut archives: Vec<PathBuf> = std::fs::read_dir(&data)?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("Skyrim - ") && n.ends_with(".bsa"))
        })
        .collect();
    archives.sort();
    let vfs = sky_vfs::Vfs::builder().archives(archives).build()?;
    let mut names: Vec<&str> = vfs.list(&prefix).collect();
    names.sort_unstable();
    for n in names {
        println!("{n}");
    }
    Ok(())
}
