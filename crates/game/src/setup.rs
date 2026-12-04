//! Everything the viewer needs to show one interior cell, assembled from the
//! data directory.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use sky_render::{Instance, Lighting, WaterPlane, WaterStyle};
use sky_vfs::Vfs;
use sky_world::World;

use crate::adapt::{self, Spawn};
use crate::load;
use crate::water::WaterOptions;

/// A cell ready to hand to the renderer.
pub struct CellSetup {
    pub edid: String,
    pub vfs: Arc<Vfs>,
    pub instances: Vec<Instance>,
    /// Every reference of the cell, for the script host (which then shows
    /// them instead of `instances` and the lights in `lighting`).
    pub refs: Vec<adapt::CellRef>,
    /// The loaded plugins, for the script runtime.
    pub world: Arc<World<'static>>,
    /// Sun, ambient, fog and every visible point light of the cell.
    pub lighting: Lighting,
    /// The cell's water plane, when it has water.
    pub water: Option<WaterPlane>,
    /// Style for NIF water meshes (`DefaultWater`).
    pub mesh_water: Option<Arc<WaterStyle>>,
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
    load_cell_with(data, plugins_txt, ini, cell, WaterOptions::default())
}

/// [`load_cell`] with the opt-in water features of `water`.
pub fn load_cell_with(
    data: &Path,
    plugins_txt: Option<&Path>,
    ini: Option<&Path>,
    cell: &str,
    water: WaterOptions,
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
    let world = Arc::new(world?);
    let vfs = vfs.map_err(|_| anyhow::anyhow!("vfs thread panicked"))??;
    let scene = world
        .interior(cell)
        .with_context(|| format!("assembling cell {cell}"))?;
    let mut lighting = adapt::cell_lighting(scene.lighting.as_ref());
    lighting.points = adapt::point_lights(&scene);
    let instances = adapt::instances(&scene);
    let refs = adapt::cell_refs(&scene, &world.cell_refs(scene.id).unwrap_or_default());
    let water_plane = scene.water.filter(|_| water.interior_planes).and_then(|w| {
        let style = crate::water::style_of(&world, w.water_type?)?;
        let pts = instances
            .iter()
            .map(|i| i.transform.w_axis.truncate().truncate());
        let bounds = pts.fold(None, |b: Option<(glam::Vec2, glam::Vec2)>, p| {
            Some(b.map_or((p, p), |(lo, hi)| (lo.min(p), hi.max(p))))
        });
        Some(crate::water::interior_plane(w.height, style, bounds))
    });
    Ok(CellSetup {
        water: water_plane,
        mesh_water: crate::water::default_style(&world),
        edid: scene.edid.clone(),
        vfs: Arc::new(vfs),
        instances,
        refs,
        world,
        lighting,
        spawn: adapt::spawn(&scene),
        problems: scene.problems().count(),
        elapsed: t0.elapsed(),
    })
}
