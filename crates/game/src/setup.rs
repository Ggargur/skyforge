//! Everything the viewer needs to show one interior cell, assembled from the
//! data directory.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use sky_loadorder::GlobalFormId;
use sky_render::{Instance, Lighting, PointLight, WaterPlane, WaterStyle};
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
    /// The water types water activators name (see
    /// [`crate::water::water_types`]).
    pub water_types: Vec<(u64, Arc<WaterStyle>)>,
    pub spawn: Spawn,
    /// References with a missing or undecodable base record.
    pub problems: usize,
    /// The cell as [`crate::travel`] keeps it.
    pub interior: InteriorData,
    /// Collision layers and movement values for the walking player.
    pub physics: crate::physics::PhysicsData,
    /// How long assembling took.
    pub elapsed: Duration,
}

/// One interior cell assembled for the viewer: what [`CellSetup`] carries
/// besides the plugins and archives, so a load door can bring another
/// interior in later.
#[derive(Debug, Clone)]
pub struct InteriorData {
    pub cell: GlobalFormId,
    pub edid: String,
    /// Every reference, for the script host.
    pub refs: Vec<adapt::CellRef>,
    /// Instances and lights by the record flags, without scripts.
    pub instances: Vec<Instance>,
    pub lights: Vec<PointLight>,
    /// Sun, ambient and fog (`XCLL`); no point lights.
    pub lighting: Lighting,
    pub water: Option<WaterPlane>,
    pub spawn: adapt::Spawn,
    pub problems: usize,
}

impl InteriorData {
    /// Model paths of the cell (deduplicated), for prefetching.
    pub fn models(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .refs
            .iter()
            .filter_map(|r| r.draw.as_ref())
            .flat_map(|d| adapt::model_files(&d.model, d.actor.as_deref()))
            .chain(
                self.instances
                    .iter()
                    .flat_map(|i| adapt::model_files(&i.model, i.actor.as_deref())),
            )
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

/// Assembles interior `cell` of `world` (on a worker thread: it reads
/// every reference record of the cell).
pub fn assemble_interior(
    world: &World<'_>,
    cell: GlobalFormId,
    water: WaterOptions,
) -> Result<InteriorData> {
    // Before the actors are made: a cell the player has been away from
    // long enough resets now (see `sky_world::leveling`).
    world.cell_assembled(cell);
    let scene = world
        .interior_cell(cell)
        .with_context(|| format!("assembling cell {cell:?}"))?;
    let lighting = Lighting {
        image_space: scene.image_space.map(|g| crate::water::place_grade(&g)),
        ..adapt::cell_lighting(scene.lighting.as_ref())
    };
    let lights = adapt::point_lights(&scene);
    let mut art = crate::spell_art::SpellArt::default();
    let attach = crate::spell_art::ground_art_of(world, &mut art);
    let instances = adapt::instances_with(&scene, &attach);
    let mut refs = adapt::cell_refs_with(
        &scene,
        &world.cell_refs(scene.id).unwrap_or_default(),
        &attach,
    );
    crate::names::set_pick_roles(world, &mut refs);
    crate::objects::mark_furniture(world, &mut refs);
    crate::objects::attach(&|p| world.read_asset(p), &mut refs);
    let water_plane = scene.water.filter(|_| water.interior_planes).and_then(|w| {
        let style = crate::water::style_of(world, w.water_type?)?;
        let pts = instances
            .iter()
            .map(|i| i.transform.w_axis.truncate().truncate());
        let bounds = pts.fold(None, |b: Option<(glam::Vec2, glam::Vec2)>, p| {
            Some(b.map_or((p, p), |(lo, hi)| (lo.min(p), hi.max(p))))
        });
        Some(crate::water::interior_plane(w.height, style, bounds))
    });
    Ok(InteriorData {
        cell: scene.id,
        edid: scene.edid.clone(),
        refs,
        instances,
        lights,
        lighting,
        water: water_plane,
        spawn: adapt::spawn(&scene),
        problems: scene.problems().count(),
    })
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
    let sources = load::Sources::from_data(data, plugins_txt, ini)?;
    load_cell_from(&sources, cell, water)
}

/// [`load_cell_with`] from any [`Sources`](load::Sources), such as a
/// launcher instance's merged view.
pub fn load_cell_from(
    sources: &load::Sources,
    cell: &str,
    water: WaterOptions,
) -> Result<CellSetup> {
    let t0 = Instant::now();
    // The index and the VFS are independent: build them side by side.
    let (world, vfs) = std::thread::scope(|s| {
        let vfs = s.spawn(|| sources.build_vfs());
        let world = sources.open_world();
        (world, vfs.join())
    });
    let vfs = Arc::new(vfs.map_err(|_| anyhow::anyhow!("vfs thread panicked"))??);
    // NPCs without a FaceGen head file get one built from head parts.
    let world = Arc::new(
        world?
            .with_asset_probe(crate::load::asset_probe(&vfs))
            .with_asset_reader(crate::load::asset_reader(&vfs)),
    );
    // Load doors look cells up from the frame loop: build the tables here.
    world.prepare_lookups();
    let id = world
        .interior_id(cell)
        .ok_or_else(|| anyhow!("no interior cell {cell}"))
        .with_context(|| format!("assembling cell {cell}"))?;
    let data = assemble_interior(&world, id, water)?;
    Ok(CellSetup::from_interior(world, vfs, data, t0.elapsed()))
}

impl CellSetup {
    /// The setup of the assembled interior `data` over `world` and `vfs`:
    /// its lights, water and spawn, and the physics and water styles the
    /// load order gives.
    pub fn from_interior(
        world: Arc<World<'static>>,
        vfs: Arc<Vfs>,
        data: InteriorData,
        elapsed: Duration,
    ) -> CellSetup {
        let mut lighting = data.lighting.clone();
        lighting.points = data.lights.clone();
        CellSetup {
            physics: crate::physics::PhysicsData::read(&world),
            water: data.water.clone(),
            mesh_water: crate::water::default_style(&world),
            water_types: crate::water::water_types(&world),
            edid: data.edid.clone(),
            vfs,
            instances: data.instances.clone(),
            refs: data.refs.clone(),
            world,
            lighting,
            spawn: data.spawn,
            problems: data.problems,
            interior: data,
            elapsed,
        }
    }
}
