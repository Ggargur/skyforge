//! Exterior worldspaces: per-cell loading on worker threads (instances,
//! lights, landscape mesh) and the glue that streams them into a
//! [`Scene`](sky_render::Scene) around the camera.
//!
//! A stream can be *detached*: it keeps streaming cells around a point on
//! its workers but hands nothing to the scene or the script host. That is
//! how the exterior behind a load door is prefetched, and how the exterior
//! the player just left stays resident for a while.
//! [`ExteriorStream::attach`] hands every loaded cell over in one call;
//! [`ExteriorStream::detach`] takes them all back out.

use std::collections::hash_map::RandomState;
use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use glam::{Mat4, Vec2, Vec3};
use sky_loadorder::GlobalFormId;
use sky_render::terrain::{
    TerrainInput, TerrainLayer, TerrainMesh, TerrainQuadInput, TerrainTexture, build_terrain,
};
use sky_render::{
    GrassBatch, GrassInstance, GrassMesh, Instance, Lighting, PointLight, WaterPlane,
};
use sky_vfs::Vfs;
use sky_world::grass::{GrassCell, GrassSettings};
use sky_world::{LandTexture, Landscape, World};

use crate::adapt::{self, CellRef};
use crate::frame_parts;
use crate::load;
use crate::scripts::{CellKey, ScriptHost};
use crate::sink::SceneSink;
use crate::stream::{CellStreamer, Grid, StreamConfig, StreamEvents};

/// Camera height above the highest point of the start cell.
pub const SPAWN_CLEARANCE: f32 = 300.0;

fn texture(t: &LandTexture) -> TerrainTexture {
    TerrainTexture {
        diffuse: t.diffuse.clone(),
        normal: t.normal.clone(),
    }
}

/// Converts a resolved `LAND` to the renderer's landscape input for grid
/// cell `grid`. `None` without heights.
pub fn terrain_input(land: &Landscape, grid: Grid) -> Option<TerrainInput> {
    let heights = land.heights.clone()?;
    Some(TerrainInput {
        origin: Vec2::new(grid.0 as f32, grid.1 as f32) * sky_world::CELL_SIZE,
        heights,
        normals: land.normals.clone(),
        colors: land.colors.clone(),
        quadrants: std::array::from_fn(|i| {
            let q = &land.quadrants[i];
            TerrainQuadInput {
                base: texture(&q.base),
                layers: q
                    .layers
                    .iter()
                    .map(|l| TerrainLayer {
                        texture: texture(&l.texture),
                        opacity: l.opacity.clone(),
                    })
                    .collect(),
                hidden: q.hidden,
            }
        }),
    })
}

/// The lowest and highest heights of `land`'s vertices that belong to a
/// quadrant the cell shows (a vertex on a quadrant's edge belongs to
/// both sides); `None` without heights or with every quadrant hidden.
pub fn visible_height_range(land: &Landscape) -> Option<(f32, f32)> {
    const SIDE: usize = 33;
    const MID: usize = SIDE / 2;
    let heights = land.heights.as_ref()?;
    let shown = |q: usize| land.quadrants.get(q).is_some_and(|q| !q.hidden);
    let mut range: Option<(f32, f32)> = None;
    for (i, &h) in heights.iter().enumerate().take(SIDE * SIDE) {
        let (row, col) = (i / SIDE, i % SIDE);
        let rows = [(row <= MID, 0), (row >= MID, 2)];
        let cols = [(col <= MID, 0), (col >= MID, 1)];
        let visible = rows
            .iter()
            .any(|&(r, rq)| r && cols.iter().any(|&(c, cq)| c && shown(rq + cq)));
        if visible {
            range = Some(range.map_or((h, h), |(lo, hi)| (lo.min(h), hi.max(h))));
        }
    }
    range
}

/// Sway speed (radians per second) of a grass with `GRAS` wave period
/// `period`. The period's unit is not documented; reading it as frames at
/// 60 per second gives vanilla grass a cycle of 1 to 10 seconds.
/// UNVERIFIED.
pub fn grass_wave_rate(period: f32) -> f32 {
    if period > 0.0 {
        std::f32::consts::TAU * 60.0 / period
    } else {
        0.0
    }
}

/// A cell's placed grass as the renderer's instances, one batch per model
/// (grasses sharing a model share a batch). `None` without grass.
pub fn grass_mesh(cell: &GrassCell) -> Option<GrassMesh> {
    let mut batches: Vec<GrassBatch> = Vec::new();
    // Grass type to batch.
    let slots: Vec<usize> = cell
        .types
        .iter()
        .map(|t| {
            batches
                .iter()
                .position(|b| b.model == t.model)
                .unwrap_or_else(|| {
                    batches.push(GrassBatch {
                        model: t.model.clone(),
                        instances: Vec::new(),
                    });
                    batches.len() - 1
                })
        })
        .collect();
    for i in &cell.instances {
        let t = usize::from(i.grass);
        let (Some(&slot), Some(ty)) = (slots.get(t), cell.types.get(t)) else {
            continue;
        };
        batches[slot].instances.push(GrassInstance::new(
            i.position,
            i.yaw,
            [i.scale[0], i.scale[2]],
            grass_wave_rate(ty.data.wave_period),
            i.up,
            i.phase - std::f32::consts::PI,
            i.color,
        ));
    }
    GrassMesh::new(batches)
}

/// One exterior cell ready for the renderer.
#[derive(Debug, Clone, Default)]
pub struct LoadedCell {
    pub edid: String,
    pub instances: Vec<Instance>,
    pub lights: Vec<PointLight>,
    pub terrain: Option<TerrainMesh>,
    /// The landscape's grass, when the load placed it.
    pub grass: Option<GrassMesh>,
    /// The cell's water plane, when it has water that can show.
    pub water: Option<WaterPlane>,
    /// Highest landscape point, for placing the camera.
    pub max_height: Option<f32>,
    /// With scripts on: every reference of the cell, for the script host.
    /// Then `instances` and `lights` are empty: the host shows them.
    pub refs: Vec<CellRef>,
    /// The `CELL` record (None for an empty cell the worldspace lacks).
    pub cell: Option<GlobalFormId>,
}

/// Assembles grid cell `(x, y)` of `world` (an empty cell when the
/// worldspace has none there). Runs on worker threads.
pub fn load_cell(world: &World<'_>, ws: GlobalFormId, x: i32, y: i32) -> Result<LoadedCell> {
    load_cell_with_refs(world, ws, x, y, false)
}

/// [`load_cell`]; with `with_refs` the instances and lights come as
/// [`LoadedCell::refs`] for the script host instead.
pub fn load_cell_with_refs(
    world: &World<'_>,
    ws: GlobalFormId,
    x: i32,
    y: i32,
    with_refs: bool,
) -> Result<LoadedCell> {
    load_cell_full(world, ws, x, y, with_refs, None)
}

/// [`load_cell_with_refs`], placing the landscape's grass too when
/// `grass` is set.
pub fn load_cell_full(
    world: &World<'_>,
    ws: GlobalFormId,
    x: i32,
    y: i32,
    with_refs: bool,
    grass: Option<&GrassSettings>,
) -> Result<LoadedCell> {
    // Before the actors are made: a cell the player has been away from
    // long enough resets now (see `sky_world::leveling`).
    let id = world.exterior_id(ws, x, y);
    if let Some(id) = id {
        world.cell_assembled(id);
    }
    let Some(cell) = world.exterior(ws, x, y)? else {
        return Ok(LoadedCell::default());
    };
    // A worldspace flagged "No Grass" (walled cities) grows none.
    let grass = grass.filter(|_| !world.worldspace_no_grass(ws));
    let grass = grass.zip(cell.land.as_ref()).and_then(|(settings, land)| {
        let water = cell.scene.water.map(|w| w.height);
        grass_mesh(&world.cell_grass(land, (x, y), water, settings))
    });
    let terrain = cell
        .land
        .as_ref()
        .and_then(|l| terrain_input(l, (x, y)))
        .map(|i| build_terrain(&i));
    // Hidden quadrants are not there: they neither carry the spawn nor
    // hide the water (#151).
    let range = cell.land.as_ref().and_then(visible_height_range);
    let max_height = range.map(|r| r.1);
    let land_min = range.map(|r| r.0);
    let water = cell.scene.water.and_then(|w| {
        if !crate::water::plane_visible(w.height, land_min) {
            return None;
        }
        let id = w.water_type?;
        let style = crate::water::style_of(world, id)?;
        Some(crate::water::exterior_plane(&w, style, (x, y)))
    });
    let (instances, lights, refs) = if with_refs {
        // Actors and other references without a model are not in the
        // scene; scripts attach to them too.
        let extra = world.cell_refs(cell.scene.id).unwrap_or_default();
        let mut art = crate::spell_art::SpellArt::default();
        let attach = crate::spell_art::ground_art_of(world, &mut art);
        let mut refs = adapt::cell_refs_with(&cell.scene, &extra, &attach);
        crate::names::set_pick_roles(world, &mut refs);
        crate::objects::mark_furniture(world, &mut refs);
        crate::objects::attach(&|p| world.read_asset(p), &mut refs);
        (Vec::new(), Vec::new(), refs)
    } else {
        let mut art = crate::spell_art::SpellArt::default();
        let attach = crate::spell_art::ground_art_of(world, &mut art);
        (
            adapt::instances_with(&cell.scene, &attach),
            adapt::point_lights(&cell.scene),
            Vec::new(),
        )
    };
    Ok(LoadedCell {
        water,
        edid: cell.scene.edid.clone(),
        instances,
        lights,
        terrain,
        grass,
        max_height,
        refs,
        cell: id,
    })
}

/// A worldspace opened for streaming.
pub struct ExteriorSetup {
    pub world: Arc<World<'static>>,
    pub worldspace: GlobalFormId,
    pub edid: String,
    pub vfs: Arc<Vfs>,
    /// Style for NIF water meshes (`DefaultWater`).
    pub mesh_water: Option<Arc<sky_render::WaterStyle>>,
    /// The water types water activators name (see
    /// [`crate::water::water_types`]).
    pub water_types: Vec<(u64, Arc<sky_render::WaterStyle>)>,
    /// Collision layers and movement values for the walking player.
    pub physics: crate::physics::PhysicsData,
    /// Camera start: above the centre of the start cell, facing north.
    pub spawn: adapt::Spawn,
    /// Indexing and mounting time.
    pub elapsed: Duration,
}

/// Loads the five masters plus `plugins_txt`, mounts archives and loose
/// files, and finds `worldspace`; the camera starts above cell `at`.
pub fn open_worldspace(
    data: &Path,
    plugins_txt: Option<&Path>,
    ini: Option<&Path>,
    worldspace: &str,
    at: Grid,
) -> Result<ExteriorSetup> {
    let sources = load::Sources::from_data(data, plugins_txt, ini)?;
    open_worldspace_from(&sources, worldspace, at)
}

/// [`open_worldspace`] from any [`Sources`](load::Sources), such as a
/// launcher instance's merged view.
pub fn open_worldspace_from(
    sources: &load::Sources,
    worldspace: &str,
    at: Grid,
) -> Result<ExteriorSetup> {
    let t0 = Instant::now();
    let (world, vfs) = std::thread::scope(|s| {
        let vfs = s.spawn(|| sources.build_vfs());
        let world = sources.open_world();
        (world, vfs.join())
    });
    let vfs = Arc::new(vfs.map_err(|_| anyhow!("vfs thread panicked"))??);
    // NPCs without a FaceGen head file get one built from head parts.
    let world = world?
        .with_asset_probe(crate::load::asset_probe(&vfs))
        .with_asset_reader(crate::load::asset_reader(&vfs));
    // Load doors look cells up from the frame loop: build the tables here.
    world.prepare_lookups();
    let ws = world
        .worldspace_id(worldspace)
        .ok_or_else(|| anyhow!("no worldspace {worldspace}"))?;
    let info = world.worldspace(ws)?;
    let start = load_cell(&world, ws, at.0, at.1)?;
    let ground = start.max_height.or(info.default_land_height).unwrap_or(0.0);
    let centre = (Vec2::new(at.0 as f32, at.1 as f32) + 0.5) * sky_world::CELL_SIZE;
    let mesh_water = crate::water::default_style(&world);
    let water_types = crate::water::water_types(&world);
    let physics = crate::physics::PhysicsData::read(&world);
    Ok(ExteriorSetup {
        physics,
        mesh_water,
        water_types,
        world: Arc::new(world),
        worldspace: ws,
        edid: info.edid,
        vfs,
        spawn: adapt::Spawn {
            position: centre.extend(ground + SPAWN_CLEARANCE),
            yaw: std::f32::consts::FRAC_PI_2,
            from_marker: false,
        },
        elapsed: t0.elapsed(),
    })
}

/// Key of a cell's landscape in the [`Scene`](sky_render::Scene).
pub fn terrain_key(g: Grid) -> u64 {
    (u64::from(g.0 as u32) << 32) | u64::from(g.1 as u32)
}

type Loaded = Result<LoadedCell, String>;

/// Matrix bits identifying a placed instance exactly.
fn instance_key(i: &Instance) -> (String, [u32; 16]) {
    (
        i.model.clone(),
        i.transform.to_cols_array().map(f32::to_bits),
    )
}

/// Takes exactly `instances` out of `scene` (one placed instance each,
/// matched by model and matrix bits, so identical stacked duplicates
/// elsewhere stay).
pub fn remove_instances(scene: &mut dyn SceneSink, instances: &[Instance]) {
    if instances.is_empty() {
        return;
    }
    let mut drop: HashMap<(String, [u32; 16]), usize> = HashMap::new();
    for i in instances {
        *drop.entry(instance_key(i)).or_default() += 1;
    }
    scene.retain_instances(&mut |model, m: &Mat4| {
        let key = (model.to_owned(), m.to_cols_array().map(f32::to_bits));
        match drop.get_mut(&key) {
            Some(n) if *n > 0 => {
                *n -= 1;
                false
            }
            _ => true,
        }
    });
}

/// The models `c`'s statics are drawn with (actors are not in any LOD).
fn static_models(c: &LoadedCell) -> Vec<String> {
    let placed = c.instances.iter().filter(|i| i.actor.is_none());
    let refs = c.refs.iter().filter_map(|r| r.draw.as_ref());
    let mut models: Vec<String> = placed
        .map(|i| i.model.clone())
        .chain(refs.filter(|d| d.actor.is_none()).map(|d| d.model.clone()))
        .collect();
    // A primitive is a collision shape with nothing to draw.
    models.retain(|m| !sky_world::is_primitive_model(m));
    models.sort_unstable();
    models.dedup();
    models
}

/// The console's `slowdisk` (ours): the most milliseconds a load of an
/// exterior cell is held back, shared by a game's streams; 0 for none.
pub type SlowDisk = Arc<AtomicU32>;

/// Sleeps a random part of `slow`'s time, on a loader thread.
fn hold_back(slow: &AtomicU32, cell: Grid) {
    let most = u64::from(slow.load(Ordering::Relaxed));
    if most > 0 {
        let random = RandomState::new().hash_one(cell);
        std::thread::sleep(Duration::from_millis(random % (most + 1)));
    }
}

/// Streams exterior cells into a scene around the camera.
pub struct ExteriorStream {
    worldspace: GlobalFormId,
    streamer: CellStreamer<(Grid, Loaded)>,
    /// Loaded cells; their terrain, water and references are kept so the
    /// stream can be detached and attached again.
    cells: HashMap<Grid, LoadedCell>,
    lights_dirty: bool,
    failures: Vec<(Grid, String)>,
    /// Grids whose load failed while in range: settled (nothing will
    /// arrive for them) until they leave the range.
    failed: HashSet<Grid>,
    attached: bool,
    /// Cells in the scene some of whose models have not been seen there
    /// yet, with those models ([`ExteriorStream::lod_waiting_cells`]).
    awaiting: HashMap<Grid, Vec<String>>,
}

impl ExteriorStream {
    /// Starts `threads` cell loaders over `world`'s worldspace `ws`.
    pub fn new(
        world: Arc<World<'static>>,
        ws: GlobalFormId,
        cfg: StreamConfig,
        threads: usize,
    ) -> ExteriorStream {
        ExteriorStream::with_refs(world, ws, cfg, threads, false)
    }

    /// [`new`](Self::new) for a script host: cells carry their references
    /// ([`LoadedCell::refs`]) and are applied with
    /// [`update_scripted`](Self::update_scripted).
    pub fn with_refs(
        world: Arc<World<'static>>,
        ws: GlobalFormId,
        cfg: StreamConfig,
        threads: usize,
        scripted: bool,
    ) -> ExteriorStream {
        ExteriorStream::with_slow_disk(world, ws, cfg, threads, scripted, SlowDisk::default())
    }

    /// [`with_refs`](Self::with_refs), its loads held back as `slow` says.
    pub fn with_slow_disk(
        world: Arc<World<'static>>,
        ws: GlobalFormId,
        cfg: StreamConfig,
        threads: usize,
        scripted: bool,
        slow: SlowDisk,
    ) -> ExteriorStream {
        let streamer = CellStreamer::new(cfg, threads, move |x, y| {
            hold_back(&slow, (x, y));
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                load_cell_full(&world, ws, x, y, scripted, cfg.grass.as_ref())
                    .map_err(|e| format!("{e:#}"))
            }))
            .unwrap_or_else(|_| Err("cell loader panicked".to_owned()));
            ((x, y), r)
        });
        ExteriorStream {
            worldspace: ws,
            streamer,
            cells: HashMap::new(),
            lights_dirty: false,
            failures: Vec::new(),
            failed: HashSet::new(),
            attached: true,
            awaiting: HashMap::new(),
        }
    }

    /// [`with_refs`](Self::with_refs), detached: cells stream on the
    /// workers but reach the scene only on [`attach`](Self::attach).
    pub fn detached(
        world: Arc<World<'static>>,
        ws: GlobalFormId,
        cfg: StreamConfig,
        threads: usize,
        scripted: bool,
    ) -> ExteriorStream {
        ExteriorStream::with_refs(world, ws, cfg, threads, scripted).unattached()
    }

    /// The stream detached from the start ([`detached`](Self::detached)).
    pub fn unattached(mut self) -> ExteriorStream {
        self.attached = false;
        self
    }

    pub fn worldspace(&self) -> GlobalFormId {
        self.worldspace
    }

    pub fn is_attached(&self) -> bool {
        self.attached
    }

    /// Streams around `at` without touching any scene (a detached
    /// stream's update). Never blocks.
    pub fn prefetch(&mut self, at: Vec3, dt: f32) {
        let StreamEvents { loaded, unloaded } = self.streamer.update(at.truncate(), dt);
        for g in unloaded {
            self.cells.remove(&g);
            self.failed.remove(&g);
        }
        for (_, (g, cell)) in loaded {
            match cell {
                Ok(c) if self.streamer.loaded().contains(&g) => {
                    self.cells.insert(g, c);
                }
                Ok(_) => {}
                Err(e) => {
                    if self.streamer.loaded().contains(&g) {
                        self.failed.insert(g);
                    }
                    self.failures.push((g, e));
                }
            }
        }
    }

    /// Hands every loaded cell to `scene` (and its references to `host`),
    /// then streams normally.
    pub fn attach(&mut self, scene: &mut dyn SceneSink, mut host: Option<&mut ScriptHost>) {
        if self.attached {
            return;
        }
        self.attached = true;
        let mut grids: Vec<Grid> = self.cells.keys().copied().collect();
        grids.sort_unstable();
        for g in grids {
            if let Some(c) = self.cells.get(&g) {
                Self::show(scene, host.as_deref_mut(), g, c);
                self.awaiting.insert(g, static_models(c));
                self.lights_dirty |= !c.lights.is_empty();
            }
        }
    }

    /// Takes every loaded cell out of `scene` (and `host`); they stay
    /// loaded here.
    pub fn detach(&mut self, scene: &mut dyn SceneSink, mut host: Option<&mut ScriptHost>) {
        if !self.attached {
            return;
        }
        self.attached = false;
        let mut grids: Vec<Grid> = self.cells.keys().copied().collect();
        grids.sort_unstable();
        for g in grids {
            self.hide(scene, host.as_deref_mut(), g, false);
        }
        self.lights_dirty = true;
    }

    /// Whether every cell within `radius` (Chebyshev) of the cell holding
    /// `at` is settled: loaded, or failed to load.
    pub fn ready_around(&self, at: Vec3, radius: i32) -> bool {
        let c = crate::stream::grid_of(at.truncate());
        (-radius..=radius).all(|dy| {
            (-radius..=radius).all(|dx| {
                let g = (c.0 + dx, c.1 + dy);
                self.cells.contains_key(&g) || self.failed.contains(&g)
            })
        })
    }

    /// Grids in range whose load failed.
    pub fn failed_grids(&self) -> impl Iterator<Item = Grid> + '_ {
        self.failed.iter().copied()
    }

    /// Model and texture paths of every loaded cell (what a prefetch should
    /// make resident).
    pub fn assets(&self) -> (Vec<String>, Vec<String>) {
        let mut models: Vec<String> = Vec::new();
        let mut textures: Vec<String> = Vec::new();
        for c in self.cells.values() {
            models.extend(
                c.instances
                    .iter()
                    .flat_map(|i| adapt::model_files(&i.model, i.actor.as_deref())),
            );
            models.extend(
                c.refs
                    .iter()
                    .filter_map(|r| r.draw.as_ref())
                    .flat_map(|d| adapt::model_files(&d.model, d.actor.as_deref())),
            );
            if let Some(t) = &c.terrain {
                textures.extend(t.texture_paths());
            }
        }
        models.sort_unstable();
        models.dedup();
        textures.sort_unstable();
        textures.dedup();
        (models, textures)
    }

    /// Grids shown in the scene: the loaded cells while attached, none
    /// while detached.
    pub fn loaded_grids(&self) -> Vec<Grid> {
        if !self.attached {
            return Vec::new();
        }
        let mut grids: Vec<Grid> = self.cells.keys().copied().collect();
        grids.sort_unstable();
        grids
    }

    /// Cells whose full-detail landscape is in the scene (none while
    /// detached): distant LOD is hidden under them. A cell without
    /// landscape keeps its LOD, so the ground never opens.
    pub fn lod_hidden_cells(&self) -> HashSet<Grid> {
        if !self.attached {
            return HashSet::new();
        }
        self.cells
            .iter()
            .filter(|(_, c)| c.terrain.is_some())
            .map(|(g, _)| *g)
            .collect()
    }

    /// Cells in the scene still waiting for a model: their LOD objects and
    /// trees stay until every one has arrived or failed. A model once seen
    /// is not asked about again, so a cell that is complete stays so.
    pub fn lod_waiting_cells(&mut self, scene: &mut dyn SceneSink) -> HashSet<Grid> {
        self.awaiting.retain(|_, models| {
            models.retain(|m| scene.model_coming(m));
            !models.is_empty()
        });
        self.awaiting.keys().copied().collect()
    }

    /// References of every loaded cell, for [`ScriptHost::warm`].
    pub fn reference_ids(&self) -> Vec<GlobalFormId> {
        self.cells
            .values()
            .flat_map(|c| c.refs.iter().map(|r| r.id))
            .collect()
    }

    fn show(scene: &mut dyn SceneSink, host: Option<&mut ScriptHost>, g: Grid, c: &LoadedCell) {
        frame_parts::noted("cell land", 1, || {
            if let Some(t) = &c.terrain {
                scene.add_terrain(terrain_key(g), t.clone());
            }
            if let Some(w) = &c.water {
                scene.add_water(terrain_key(g), w.clone());
            }
            if let Some(grass) = &c.grass {
                scene.add_grass(terrain_key(g), grass.clone());
            }
        });
        frame_parts::noted("cell refs", c.refs.len(), || match host {
            Some(h) => h.cell_loaded_in(CellKey::Grid(g), c.cell, c.refs.clone()),
            None => scene.add_instances(c.instances.clone()),
        });
    }

    /// Applies finished loads and unloads to `scene` for a camera at
    /// `camera`; never blocks. Returns whether the set of cells changed.
    pub fn update(&mut self, scene: &mut dyn SceneSink, camera: Vec3, dt: f32) -> bool {
        self.step(scene, None, camera, dt)
    }

    /// [`update`](Self::update) with the script host owning the instances
    /// and lights: loaded cells give it their references, unloaded ones
    /// are dropped from it. Needs a stream made with `scripted = true`.
    pub fn update_scripted(
        &mut self,
        scene: &mut dyn SceneSink,
        host: &mut ScriptHost,
        camera: Vec3,
        dt: f32,
    ) -> bool {
        self.step(scene, Some(host), camera, dt)
    }

    fn step(
        &mut self,
        scene: &mut dyn SceneSink,
        mut host: Option<&mut ScriptHost>,
        camera: Vec3,
        dt: f32,
    ) -> bool {
        if !self.attached {
            self.prefetch(camera, dt);
            return false;
        }
        let StreamEvents { loaded, unloaded } = self.streamer.update(camera.truncate(), dt);
        let changed = !loaded.is_empty() || !unloaded.is_empty();
        for g in unloaded {
            frame_parts::noted("cells out", 1, || {
                self.hide(scene, host.as_deref_mut(), g, true)
            });
            self.failed.remove(&g);
        }
        for (_, (g, cell)) in loaded {
            match cell {
                Ok(c) => {
                    if !self.streamer.loaded().contains(&g) {
                        continue;
                    }
                    Self::show(scene, host.as_deref_mut(), g, &c);
                    self.awaiting.insert(g, static_models(&c));
                    self.lights_dirty |= !c.lights.is_empty();
                    self.cells.insert(g, c);
                }
                Err(e) => {
                    if self.streamer.loaded().contains(&g) {
                        self.failed.insert(g);
                    }
                    self.failures.push((g, e));
                }
            }
        }
        changed
    }

    /// Takes cell `g` out of the scene (and the host); with `forget` it is
    /// dropped here too.
    fn hide(
        &mut self,
        scene: &mut dyn SceneSink,
        host: Option<&mut ScriptHost>,
        g: Grid,
        forget: bool,
    ) {
        scene.remove_terrain(terrain_key(g));
        scene.remove_water(terrain_key(g));
        scene.remove_grass(terrain_key(g));
        self.awaiting.remove(&g);
        if let Some(h) = host {
            h.cell_unloaded(CellKey::Grid(g));
            if forget {
                self.cells.remove(&g);
            }
            return;
        }
        let instances = if forget {
            match self.cells.remove(&g) {
                Some(c) => {
                    self.lights_dirty |= !c.lights.is_empty();
                    c.instances
                }
                None => return,
            }
        } else {
            match self.cells.get(&g) {
                Some(c) => c.instances.clone(),
                None => return,
            }
        };
        remove_instances(scene, &instances);
    }

    /// Point lights of every loaded cell (none while detached), when they
    /// changed since the last call.
    pub fn take_lights(&mut self) -> Option<Vec<PointLight>> {
        if !std::mem::take(&mut self.lights_dirty) {
            return None;
        }
        if !self.attached {
            return Some(Vec::new());
        }
        Some(
            self.cells
                .values()
                .flat_map(|c| c.lights.iter().copied())
                .collect(),
        )
    }

    /// Whether the full (2k+1)² grid around `camera` is loaded and handed
    /// to the scene.
    pub fn grid_resident(&self, camera: Vec3) -> bool {
        self.streamer.grid_resident(camera.truncate())
    }

    pub fn cells_loaded(&self) -> usize {
        self.cells.len()
    }

    pub fn in_flight(&self) -> usize {
        self.streamer.in_flight()
    }

    /// Cells that failed to assemble, with the reason.
    pub fn failures(&self) -> &[(Grid, String)] {
        &self.failures
    }

    /// The default exterior lighting until weather drives the sun: neutral
    /// daylight with no point lights.
    pub fn default_lighting() -> Lighting {
        Lighting::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_world::{Quadrant, TextureLayer};

    fn lt(name: &str) -> LandTexture {
        LandTexture {
            ltex: None,
            diffuse: format!("textures/landscape/{name}.dds"),
            normal: None,
        }
    }

    #[test]
    fn a_cell_does_not_wait_for_a_primitive() {
        let at = |m: &str| Instance::new(m, glam::Mat4::IDENTITY);
        let cell = LoadedCell {
            edid: String::new(),
            instances: vec![at("meshes/a.nif"), at("primitive:box:1,2,3:12")],
            lights: Vec::new(),
            terrain: None,
            grass: None,
            water: None,
            max_height: None,
            refs: Vec::new(),
            cell: None,
        };
        assert_eq!(static_models(&cell), ["meshes/a.nif"]);
    }

    #[test]
    fn hidden_quadrants_do_not_count_towards_the_land_height_range() {
        // South-west quadrant low (-500), north-east high (900), the rest
        // at 100; the shared edges at 100.
        let heights: Vec<f32> = (0..1089)
            .map(|i| match (i / 33, i % 33) {
                (r, c) if r < 16 && c < 16 => -500.0,
                (r, c) if r > 16 && c > 16 => 900.0,
                _ => 100.0,
            })
            .collect();
        let mut land = Landscape {
            id: GlobalFormId::new(0, 1),
            heights: Some(heights),
            normals: None,
            colors: None,
            quadrants: std::array::from_fn(|_| Quadrant {
                base: lt("dirt02"),
                layers: Vec::new(),
                hidden: false,
            }),
        };
        assert_eq!(visible_height_range(&land), Some((-500.0, 900.0)));
        land.hide([true, false, false, true]);
        assert_eq!(visible_height_range(&land), Some((100.0, 100.0)));
        land.hide([true, false, false, false]);
        assert_eq!(visible_height_range(&land), Some((100.0, 900.0)));
        land.hide([true; 4]);
        assert_eq!(visible_height_range(&land), None);
        land.hide([false; 4]);
        land.heights = None;
        assert_eq!(visible_height_range(&land), None);
    }

    #[test]
    fn terrain_keys_are_unique_per_grid() {
        let keys: std::collections::HashSet<u64> = (-3..3)
            .flat_map(|x| (-3..3).map(move |y| terrain_key((x, y))))
            .collect();
        assert_eq!(keys.len(), 36);
    }

    #[test]
    fn landscape_converts_to_terrain_input_at_the_cell_origin() {
        let mut land = Landscape {
            id: GlobalFormId::new(0, 1),
            heights: Some(vec![5.0; 1089]),
            normals: None,
            colors: None,
            quadrants: std::array::from_fn(|_| Quadrant {
                base: lt("dirt02"),
                layers: Vec::new(),
                hidden: false,
            }),
        };
        land.quadrants[2].layers.push(TextureLayer {
            texture: lt("snow"),
            layer: 0,
            opacity: vec![0.5; 289],
        });
        let i = terrain_input(&land, (4, -3)).expect("input");
        assert_eq!(i.origin, Vec2::new(16384.0, -12288.0));
        assert_eq!(
            i.quadrants[2].layers[0].texture.diffuse,
            "textures/landscape/snow.dds"
        );
        assert_eq!(i.quadrants[0].base.diffuse, "textures/landscape/dirt02.dds");
        assert!(i.quadrants.iter().all(|q| !q.hidden));
        land.hide([false, false, true, false]);
        let i = terrain_input(&land, (4, -3)).expect("input");
        let hidden: Vec<bool> = i.quadrants.iter().map(|q| q.hidden).collect();
        assert_eq!(hidden, [false, false, true, false]);
        land.heights = None;
        assert!(terrain_input(&land, (0, 0)).is_none());
    }
}
