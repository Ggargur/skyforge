//! Writes one file of the vanilla `Skyrim - *.bsa` archives in `SKYRIM_DATA`
//! to the standard output.
//!
//! `SKYRIM_DATA=<Skyrim>/Data cargo run -p sky-vfs --example vfscat -- meshes/clutter/bucket01.nif > bucket01.nif`

use std::io::Write;
use std::path::PathBuf;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).unwrap_or_default();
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
    std::io::stdout().write_all(&vfs.read(&path)?)?;
    Ok(())
}
