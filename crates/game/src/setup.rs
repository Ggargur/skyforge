//! Everything the viewer needs to show one interior cell, assembled from the
//! data directory.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use sky_render::{Instance, Lighting};
use sky_vfs::Vfs;
use sky_world::World;

use crate::adapt::{self, Fog, Spawn};
use crate::load;

/// A cell ready to hand to the renderer.
pub struct CellSetup {
    pub edid: String,
    pub vfs: Arc<Vfs>,
    pub instances: Vec<Instance>,
    /// Sun, ambient and every visible point light of the cell.
    pub lighting: Lighting,
    pub fog: Option<Fog>,
    pub spawn: Spawn,
    /// References with a missing or undecodable base record.
    pub problems: usize,
    /// How long assembling took.
    pub elapsed: Duration,
}

/// Loads the five masters plus `plugins_txt`, mounts archives and loose files
/// and assembles the interior `cell`.
pub fn load_cell(
    data: &Path,
    plugins_txt: Option<&Path>,
    ini: Option<&Path>,
    cell: &str,
) -> Result<CellSetup> {
    let t0 = Instant::now();
    let plugins = load::resolve_plugins(data, plugins_txt)?;
    let names: Vec<&str> = plugins.iter().map(String::as_str).collect();
    // The index and the VFS are independent: build them side by side.
    let (world, vfs) = std::thread::scope(|s| {
        let vfs = s.spawn(|| load::build_vfs(data, &plugins, ini));
        let world = World::open(data, &names).context("indexing plugins");
        (world, vfs.join())
    });
    let world = world?;
    let vfs = vfs.map_err(|_| anyhow::anyhow!("vfs thread panicked"))??;
    let scene = world
        .interior(cell)
        .with_context(|| format!("assembling cell {cell}"))?;
    let (mut lighting, fog) = adapt::cell_lighting(scene.lighting.as_ref());
    lighting.points = adapt::point_lights(&scene);
    Ok(CellSetup {
        edid: scene.edid.clone(),
        vfs: Arc::new(vfs),
        instances: adapt::instances(&scene),
        lighting,
        fog,
        spawn: adapt::spawn(&scene),
        problems: scene.problems().count(),
        elapsed: t0.elapsed(),
    })
}
