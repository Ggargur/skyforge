//! Distant LOD streaming (#25): which LOD blocks to draw around the camera,
//! loading them on worker threads and swapping levels without holes or
//! overlap.
//!
//! * [`select`] is the pure level rule: a quadtree over the worldspace's
//!   LOD grid, a block split into its four children while the camera is
//!   closer to it than the distance of the children's level: level 4
//!   within `fBlockLevel0Distance`, level 8 within `fBlockLevel1Distance`,
//!   level 16 within `fBlockMaximumDistance`, level 32 beyond. They are the
//!   inis' `[TerrainManager]` values ([`LodDistances`]; the High preset's,
//!   35000, 70000 and 250000, without them). Distances are measured to the
//!   nearest point of the block.
//! * [`swap`] decides when blocks change level: an old block stays drawn
//!   until every new block that overlaps it is ready, then they swap in the
//!   same frame. So moving never opens a hole and two levels never draw
//!   the same ground.
//! * [`LodStream`] runs both every frame; loads never block the caller.
//!   A block's `.btr` and `.bto` load together; the tree billboards
//!   (`.btt`) have a stream of their own ([`LodStream::trees`]) with its
//!   distance, `fTreeLoadDistance`. The scene dissolves swapped blocks
//!   into each other.
//!
//! LOD under the cells loaded at full detail is hidden: object segments
//! per cell, level-4 water per cell, terrain per pixel (see
//! `sky_render::lod`). Level 4 covers the loaded cells once settled (the
//! level-0 distance is raised to cover the unload distance), but a coarser
//! block can be under them while the finer ones load (after a long jump),
//! so its objects are cut up by cell too.
//!
//! The world map draws the same worldspace at other distances
//! ([`LodStream::set_distances`]). The stream keeps what each of the two
//! wanted loaded while the other is up, so that the switch back is
//! immediate; only the map's first opening waits for loads, with the old
//! land drawn until then.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Read;
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use glam::{Vec2, Vec3};
use sky_render::lod::{
    CELL_SIZE, Grid, LodBlock, LodKind, LodMesh, LodSettings, LodWater, merge_water, parse_lod,
};
use sky_render::lod_trees::{
    TreeBillboards, TreeTypes, parse_tree_block, parse_tree_list, tree_atlas_path, tree_list_path,
};
use sky_render::{Scene, WaterPlane, WaterStyle};
use sky_vfs::Vfs;

/// `fTreeLoadDistance` of the High preset (`High.ini`).
pub const DEFAULT_TREE_DISTANCE: f32 = 75000.0;

/// Distances (game units) at which blocks split into the next finer level.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LodDistances {
    /// Level 4 within this (`fBlockLevel0Distance`).
    pub level0: f32,
    /// Level 8 within this (`fBlockLevel1Distance`).
    pub level1: f32,
    /// Level 16 within this, level 32 beyond (`fBlockMaximumDistance`).
    pub maximum: f32,
}

impl Default for LodDistances {
    /// The original's defaults (`High.ini`).
    fn default() -> Self {
        LodDistances {
            level0: 35000.0,
            level1: 70000.0,
            maximum: 250000.0,
        }
    }
}

impl LodDistances {
    /// The world map's: one level for the whole map, the objects' locked
    /// one (`uLockedObjectMapLOD`, 16; see [`crate::world_map`]), which
    /// has both terrain and objects. TODO(unverified): the game locks the
    /// terrain at 32 (`uLockedTerrainLOD`); ours is one level.
    pub const MAP: LodDistances = LodDistances {
        level0: 0.0,
        level1: 0.0,
        maximum: f32::MAX,
    };

    /// Level 4 within `reach`, only coarser blocks beyond: what the tree
    /// stream selects by (`fTreeLoadDistance`; see [`LodStream::trees`]).
    pub fn trees(reach: f32) -> LodDistances {
        LodDistances {
            level0: reach,
            level1: reach,
            maximum: reach,
        }
    }

    /// Raises the level-0 distance so level 4 covers every cell within
    /// `cells` (Chebyshev) of the camera's cell: the loaded grid.
    pub fn covering(mut self, cells: i32) -> LodDistances {
        let reach = (cells as f32 + 1.0) * CELL_SIZE * std::f32::consts::SQRT_2;
        self.level0 = self.level0.max(reach);
        self.level1 = self.level1.max(self.level0);
        self.maximum = self.maximum.max(self.level1);
        self
    }

    /// Distance below which a block splits into children of `child_level`.
    fn split(&self, child_level: u32, min_level: u32) -> f32 {
        match (child_level / min_level.max(1)).trailing_zeros() {
            0 => self.level0,
            1 => self.level1,
            _ => self.maximum,
        }
    }
}

/// The blocks to draw for a camera at `eye`: they tile the LOD grid
/// without overlap, finest near the camera.
pub fn select(s: &LodSettings, eye: Vec2, d: &LodDistances) -> BTreeSet<LodBlock> {
    fn visit(
        b: LodBlock,
        s: &LodSettings,
        eye: Vec2,
        d: &LodDistances,
        out: &mut BTreeSet<LodBlock>,
    ) {
        if b.level > s.min_level && b.distance(eye) < d.split(b.level / 2, s.min_level) {
            for c in b.children() {
                visit(c, s, eye, d, out);
            }
        } else {
            out.insert(b);
        }
    }
    let top = s.max_level as i32;
    let n = (s.stride as i32 + top - 1) / top;
    let mut out = BTreeSet::new();
    for by in 0..n.max(1) {
        for bx in 0..n.max(1) {
            let b = LodBlock::new(
                s.max_level,
                s.south_west.0 + bx * top,
                s.south_west.1 + by * top,
            );
            visit(b, s, eye, d, &mut out);
        }
    }
    out
}

/// How far things are drawn, from the game's ini settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewDistances {
    /// `[TerrainManager]` `fBlockLevel0Distance`, `fBlockLevel1Distance`
    /// and `fBlockMaximumDistance`.
    pub lod: LodDistances,
    /// `[TerrainManager] fTreeLoadDistance`.
    pub trees: f32,
    /// `[Grass] fGrassStartFadeDistance`.
    pub grass_fade: f32,
    /// `[Display]` `fShadowDistance`, `iShadowMapResolution`, `iNumSplits`
    /// and `fFirstSliceDistance`.
    pub shadows: sky_render::ShadowSettings,
}

impl Default for ViewDistances {
    /// The High preset's.
    fn default() -> Self {
        ViewDistances {
            lod: LodDistances::default(),
            trees: DEFAULT_TREE_DISTANCE,
            grass_fade: sky_render::grass::DEFAULT_GRASS_FADE_START,
            shadows: sky_render::ShadowSettings::default(),
        }
    }
}

/// A larger `SkyrimPrefs.ini` is not read past this.
const MAX_PREFS: u64 = 1024 * 1024;

impl ViewDistances {
    /// The values `text` sets; the High preset's for those it lacks or
    /// gives no number for. The upper bounds are the port's own, above
    /// the Ultra preset's (60000, 90000, 250000, 75000, 7000, and 10000
    /// with 4096 texels for the shadows), so that an edited ini cannot ask
    /// for the whole map at full detail.
    pub fn from_ini(text: &str) -> ViewDistances {
        let values = crate::settings::ini_values(text);
        let read = |key: &str, default: f32, max: f32| {
            let v = values.get(key).and_then(|v| v.parse::<f32>().ok());
            v.filter(|v| v.is_finite())
                .map_or(default, |v| v.clamp(0.0, max))
        };
        let d = ViewDistances::default();
        let block =
            |name: &str, default, max| read(&format!("terrainmanager/{name}"), default, max);
        ViewDistances {
            lod: LodDistances {
                level0: block("fblocklevel0distance", d.lod.level0, 150_000.0),
                level1: block("fblocklevel1distance", d.lod.level1, 250_000.0),
                maximum: block("fblockmaximumdistance", d.lod.maximum, 1_000_000.0),
            },
            trees: block("ftreeloaddistance", d.trees, 250_000.0),
            grass_fade: read("grass/fgrassstartfadedistance", d.grass_fade, 20_000.0),
            shadows: sky_render::ShadowSettings {
                distance: read("display/fshadowdistance", d.shadows.distance, 20_000.0),
                resolution: read(
                    "display/ishadowmapresolution",
                    d.shadows.resolution as f32,
                    8192.0,
                ) as u32,
                splits: read("display/inumsplits", d.shadows.splits as f32, 4.0) as u32,
                first: read("display/ffirstslicedistance", d.shadows.first, 20_000.0),
            },
        }
    }

    /// From the game's `ini` (`Skyrim.ini`, the player's or an
    /// instance's) and the `SkyrimPrefs.ini` beside it, which goes over
    /// it: the game writes these settings there.
    pub fn read(ini: Option<&Path>) -> ViewDistances {
        read_inis(ini).map_or_else(ViewDistances::default, |t| ViewDistances::from_ini(&t))
    }
}

/// The text of the game's `ini` and of the `SkyrimPrefs.ini` beside it,
/// in that order, as far as they can be read; `None` without an `ini`.
pub fn read_inis(ini: Option<&Path>) -> Option<String> {
    let text = |p: &Path| {
        let mut bytes = Vec::new();
        let file = std::fs::File::open(p).ok()?;
        file.take(MAX_PREFS).read_to_end(&mut bytes).ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    };
    let ini = ini?;
    let both = [ini.to_path_buf(), ini.with_file_name("SkyrimPrefs.ini")];
    let both: Vec<String> = both.iter().filter_map(|p| text(p)).collect();
    Some(both.join("\n"))
}

/// Blocks to start and stop drawing this frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Swap {
    pub show: Vec<LodBlock>,
    pub hide: Vec<LodBlock>,
}

/// Groups the blocks leaving (`shown` but not `wanted`) and arriving
/// (`wanted` but not `shown`) by overlap; a group swaps once all its
/// arriving blocks are `ready`. A group with no arriving block (out of
/// range) goes at once; one with no leaving block (new ground) comes as
/// soon as it is ready.
pub fn swap(
    shown: &BTreeSet<LodBlock>,
    wanted: &BTreeSet<LodBlock>,
    ready: impl Fn(&LodBlock) -> bool,
) -> Swap {
    let old: Vec<LodBlock> = shown.difference(wanted).copied().collect();
    let new: Vec<LodBlock> = wanted.difference(shown).copied().collect();
    let n = old.len() + new.len();
    let mut parent: Vec<usize> = (0..n).collect();
    fn find(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    for (i, o) in old.iter().enumerate() {
        for (j, w) in new.iter().enumerate() {
            if o.overlaps(w) {
                let (a, b) = (find(&mut parent, i), find(&mut parent, old.len() + j));
                parent[a] = b;
            }
        }
    }
    let mut blocked = vec![false; n];
    for (j, w) in new.iter().enumerate() {
        if !ready(w) {
            let r = find(&mut parent, old.len() + j);
            blocked[r] = true;
        }
    }
    let mut out = Swap::default();
    for (i, o) in old.iter().enumerate() {
        if !blocked[find(&mut parent, i)] {
            out.hide.push(*o);
        }
    }
    for (j, w) in new.iter().enumerate() {
        if !blocked[find(&mut parent, old.len() + j)] {
            out.show.push(*w);
        }
    }
    out
}

/// Where LOD goes: the scene, or a recording in tests.
pub trait LodSink {
    /// Uploads `mesh` under `key`, not drawn until shown.
    fn add_lod(&mut self, key: u64, mesh: LodMesh);
    fn remove_lod(&mut self, key: u64);
    fn show_lod(&mut self, key: u64, shown: bool);
    /// Ends every dissolve now: what is shown draws whole, what is hidden
    /// not at all.
    fn cut_lod_fades(&mut self);
    /// Uploaded with every texture on the GPU (or failed): showing it
    /// draws what it will look like.
    fn lod_ready(&self, key: u64) -> bool;
    /// Cells drawn at full detail: LOD under them is hidden.
    fn set_lod_hidden(&mut self, cells: &HashSet<Grid>);
    fn add_lod_water(&mut self, key: u64, plane: WaterPlane);
    fn remove_lod_water(&mut self, key: u64);
}

impl LodSink for Scene {
    fn add_lod(&mut self, key: u64, mesh: LodMesh) {
        Scene::add_lod(self, key, mesh);
    }
    fn remove_lod(&mut self, key: u64) {
        Scene::remove_lod(self, key);
    }
    fn show_lod(&mut self, key: u64, shown: bool) {
        Scene::show_lod(self, key, shown);
    }
    fn cut_lod_fades(&mut self) {
        Scene::cut_lod_fades(self);
    }
    fn lod_ready(&self, key: u64) -> bool {
        Scene::lod_ready(self, key)
    }
    fn set_lod_hidden(&mut self, cells: &HashSet<Grid>) {
        Scene::set_lod_hidden(self, cells.iter().copied());
    }
    fn add_lod_water(&mut self, key: u64, plane: WaterPlane) {
        Scene::add_water(self, key, plane);
    }
    fn remove_lod_water(&mut self, key: u64) {
        Scene::remove_water(self, key);
    }
}

/// Scene key of one file of a block.
pub fn mesh_key(b: LodBlock, kind: LodKind) -> u64 {
    let k = match kind {
        LodKind::Terrain => 0,
        LodKind::Objects => 1,
        LodKind::Trees => 2,
    };
    (b.key() << 2) | k
}

/// Scene water key of piece `i` of a block's LOD water. The top bit keeps
/// it apart from cell water keys (`terrain_key`, whose high half is a cell
/// x between -32768 and 32767 cells and never 0x8000_xxxx).
pub fn water_key(b: LodBlock, i: usize) -> u64 {
    (1 << 63) | (b.key() << 16) | (i as u64 & 0xFFFF)
}

/// What a worker made of one block.
#[derive(Debug, Default)]
pub struct LoadedLod {
    pub meshes: Vec<LodMesh>,
    pub errors: Vec<String>,
}

/// Which LOD a worldspace draws: its own, or its parent's when it
/// inherits LOD (`WhiterunWorld` draws `Tamriel`'s).
#[derive(Debug, Clone)]
pub struct LodSource {
    /// EditorID of the worldspace whose files are drawn.
    pub world: String,
    pub settings: LodSettings,
    pub water: Option<Arc<WaterStyle>>,
}

/// The LOD worldspace, settings and water style of `ws`; `None` without
/// a `lodsettings` file. The water is the LOD water type (`NAM3`), else
/// the worldspace's, else the default water.
pub fn source(
    world: &sky_world::World<'_>,
    vfs: &Vfs,
    ws: sky_loadorder::GlobalFormId,
) -> Option<LodSource> {
    let lod = world.lod_worldspace(ws).ok()?;
    let settings = LodSettings::parse(&vfs.read(&LodSettings::path(&lod.edid)).ok()?)?;
    let water = lod
        .lod_water
        .or_else(|| world.worldspace_water(lod.id))
        .or_else(|| world.default_water())
        .and_then(|id| crate::water::style_of(world, id));
    Some(LodSource {
        world: lod.edid,
        settings,
        water,
    })
}

/// The tree types of `world` (`<world>.lst`); `None` when it has no tree
/// LOD.
pub fn tree_types(vfs: &Vfs, world: &str) -> Result<Option<TreeTypes>, String> {
    let path = tree_list_path(world);
    if !vfs.exists(&path) {
        return Ok(None);
    }
    let bytes = vfs.read(&path).map_err(|e| format!("{path}: {e}"))?;
    let list = parse_tree_list(&bytes).map_err(|e| format!("{path}: {e}"))?;
    Ok(Some(TreeTypes::new(&list)))
}

/// A block's `.btt` alone, when it has one.
fn load_trees(vfs: &Vfs, world: &str, b: LodBlock, types: &TreeTypes) -> LoadedLod {
    let mut out = LoadedLod::default();
    let path = b.trees_path(world);
    if vfs.exists(&path) {
        let r = vfs
            .read(&path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| parse_tree_block(&bytes).map_err(|e| e.to_string()));
        match r {
            Ok(refs) => {
                if let Some(t) = TreeBillboards::build(&refs, types, &tree_atlas_path(world)) {
                    out.meshes.push(LodMesh::trees(b, t));
                }
            }
            Err(e) => out.errors.push(format!("{path}: {e}")),
        }
    }
    out
}

/// Reads and converts a block's `.btr`, `.bto` and `.btt` (whichever
/// exist), reading the tree types for the `.btt` (see [`load_block_with`]).
pub fn load_block(vfs: &Vfs, world: &str, b: LodBlock) -> LoadedLod {
    let mut errors = Vec::new();
    let types = if vfs.exists(&b.trees_path(world)) {
        tree_types(vfs, world).unwrap_or_else(|e| {
            errors.push(e);
            None
        })
    } else {
        None
    };
    let mut out = load_block_with(vfs, world, b, types.as_ref());
    out.errors.extend(errors);
    out
}

/// [`load_block`] with the worldspace's tree types already read; without
/// them the `.btt` is skipped.
pub fn load_block_with(
    vfs: &Vfs,
    world: &str,
    b: LodBlock,
    trees: Option<&TreeTypes>,
) -> LoadedLod {
    let mut out = trees.map_or_else(LoadedLod::default, |t| load_trees(vfs, world, b, t));
    for (kind, path) in [
        (LodKind::Terrain, b.terrain_path(world)),
        (LodKind::Objects, b.objects_path(world)),
    ] {
        if !vfs.exists(&path) {
            continue;
        }
        let r = vfs
            .read(&path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| parse_lod(&bytes, kind, b).map_err(|e| e.to_string()));
        match r {
            Ok(m) => out.meshes.push(m),
            Err(e) => out.errors.push(format!("{path}: {e}")),
        }
    }
    out
}

enum Slot {
    Loading,
    Loaded {
        keys: Vec<u64>,
        /// Per-cell pieces (finest level) or merged rectangles.
        water: Vec<LodWater>,
        merged: Vec<(Vec2, Vec2, f32)>,
        /// Frame it was last wanted, for eviction.
        used: u64,
    },
}

/// Streaming parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LodConfig {
    pub distances: LodDistances,
    /// Loads queued on the workers at once.
    pub max_in_flight: usize,
    /// Loaded blocks kept while not wanted (moving back needs no reload),
    /// besides those of the other view (see [`LodStream::set_distances`]).
    pub cache: usize,
}

impl Default for LodConfig {
    fn default() -> Self {
        LodConfig {
            distances: LodDistances::default(),
            max_in_flight: 8,
            cache: 48,
        }
    }
}

/// Streams the LOD blocks of one worldspace around the camera.
pub struct LodStream {
    world: String,
    settings: LodSettings,
    cfg: LodConfig,
    water: Option<Arc<WaterStyle>>,
    jobs: Option<Sender<LodBlock>>,
    done: Receiver<(LodBlock, LoadedLod)>,
    workers: Vec<JoinHandle<()>>,
    blocks: HashMap<LodBlock, Slot>,
    in_flight: usize,
    shown: BTreeSet<LodBlock>,
    wanted: BTreeSet<LodBlock>,
    /// What the other distances wanted, kept loaded for the switch back.
    kept: BTreeSet<LodBlock>,
    /// The distances switched and their blocks are not all shown yet:
    /// swaps cut instead of dissolving.
    cut: bool,
    last_cell: Option<Grid>,
    hidden: HashSet<Grid>,
    water_keys: HashSet<u64>,
    water_dirty: bool,
    frame: u64,
    failures: Vec<(LodBlock, String)>,
}

impl LodStream {
    /// Streams `world`'s terrain and object LOD from `vfs` with `threads`
    /// workers; its trees have a stream of their own ([`Self::trees`]).
    pub fn new(
        vfs: Arc<Vfs>,
        world: &str,
        settings: LodSettings,
        water: Option<Arc<WaterStyle>>,
        cfg: LodConfig,
        threads: usize,
    ) -> LodStream {
        let w = world.to_lowercase();
        LodStream::with_loader(&w.clone(), settings, water, cfg, threads, move |b| {
            load_block_with(&vfs, &w, b, None)
        })
    }

    /// Streams `world`'s tree LOD (level-4 `.btt`, which no coarser level
    /// has) out to `reach`, whatever level its ground is drawn at there;
    /// `None` when it has no tree LOD.
    pub fn trees(
        vfs: Arc<Vfs>,
        world: &str,
        settings: LodSettings,
        reach: f32,
        threads: usize,
    ) -> Option<LodStream> {
        let w = world.to_lowercase();
        // The tree types are read once; a broken list only loses the trees.
        let types = tree_types(&vfs, &w).unwrap_or_else(|e| {
            eprintln!("lod: {e}");
            None
        })?;
        let cfg = LodConfig {
            distances: LodDistances::trees(reach),
            ..LodConfig::default()
        };
        let finest = settings.min_level;
        let loader = move |b: LodBlock| {
            if b.level == finest {
                load_trees(&vfs, &w, b, &types)
            } else {
                LoadedLod::default()
            }
        };
        Some(LodStream::with_loader(
            world, settings, None, cfg, threads, loader,
        ))
    }

    /// [`new`](Self::new) with a custom block loader.
    pub fn with_loader<F>(
        world: &str,
        settings: LodSettings,
        water: Option<Arc<WaterStyle>>,
        cfg: LodConfig,
        threads: usize,
        loader: F,
    ) -> LodStream
    where
        F: Fn(LodBlock) -> LoadedLod + Send + Sync + 'static,
    {
        let (job_tx, job_rx) = channel::<LodBlock>();
        let (done_tx, done_rx) = channel();
        let job_rx = Arc::new(Mutex::new(job_rx));
        let loader = Arc::new(loader);
        let workers = (0..threads.max(1))
            .map(|_| {
                let rx = Arc::clone(&job_rx);
                let tx = done_tx.clone();
                let loader = Arc::clone(&loader);
                std::thread::spawn(move || {
                    loop {
                        let job = match rx.lock() {
                            Ok(guard) => guard.recv(),
                            Err(_) => return,
                        };
                        let Ok(b) = job else { return };
                        let r =
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| loader(b)))
                                .unwrap_or_else(|_| LoadedLod {
                                    meshes: Vec::new(),
                                    errors: vec!["LOD loader panicked".to_owned()],
                                });
                        if tx.send((b, r)).is_err() {
                            return;
                        }
                    }
                })
            })
            .collect();
        LodStream {
            world: world.to_lowercase(),
            settings,
            cfg,
            water,
            jobs: Some(job_tx),
            done: done_rx,
            workers,
            blocks: HashMap::new(),
            in_flight: 0,
            shown: BTreeSet::new(),
            wanted: BTreeSet::new(),
            kept: BTreeSet::new(),
            cut: false,
            last_cell: None,
            hidden: HashSet::new(),
            water_keys: HashSet::new(),
            water_dirty: false,
            frame: 0,
            failures: Vec::new(),
        }
    }

    /// Splits by `distances` from the next update: the other view (the
    /// world map, or the world again). What the last distances wanted stays
    /// loaded until the next switch, and until the new blocks are all shown
    /// they swap in without dissolving, as the view jumps.
    pub fn set_distances(&mut self, distances: LodDistances) {
        if self.cfg.distances != distances {
            self.kept.clone_from(&self.wanted);
            self.cut = true;
            self.cfg.distances = distances;
            self.last_cell = None;
        }
    }

    /// The LOD worldspace (lowercase EditorID).
    pub fn world(&self) -> &str {
        &self.world
    }

    /// Blocks drawn now.
    pub fn shown(&self) -> &BTreeSet<LodBlock> {
        &self.shown
    }

    /// Blocks the camera wants.
    pub fn wanted(&self) -> &BTreeSet<LodBlock> {
        &self.wanted
    }

    /// Every wanted block is drawn (nothing left to swap).
    pub fn settled(&self) -> bool {
        !self.wanted.is_empty() && self.shown == self.wanted
    }

    pub fn in_flight(&self) -> usize {
        self.in_flight
    }

    /// Blocks loaded (shown or kept).
    pub fn loaded(&self) -> usize {
        self.blocks
            .values()
            .filter(|s| matches!(s, Slot::Loaded { .. }))
            .count()
    }

    /// Files that failed to load.
    pub fn failures(&self) -> &[(LodBlock, String)] {
        &self.failures
    }

    fn ready(&self, b: &LodBlock, sink: &dyn LodSink) -> bool {
        match self.blocks.get(b) {
            Some(Slot::Loaded { keys, .. }) => keys.iter().all(|k| sink.lod_ready(*k)),
            _ => false,
        }
    }

    /// One frame: applies finished loads, queues new ones, swaps levels
    /// and hides LOD under `hidden` (the cells drawn at full detail) for a
    /// camera at `eye`. Never blocks. Returns whether anything shown
    /// changed.
    pub fn update(&mut self, sink: &mut dyn LodSink, eye: Vec3, hidden: &HashSet<Grid>) -> bool {
        self.frame += 1;
        let cell = (
            (eye.x / CELL_SIZE).floor() as i32,
            (eye.y / CELL_SIZE).floor() as i32,
        );
        if self.last_cell != Some(cell) {
            self.last_cell = Some(cell);
            self.wanted = select(&self.settings, eye.truncate(), &self.cfg.distances);
        }
        while let Ok((b, loaded)) = self.done.try_recv() {
            self.in_flight = self.in_flight.saturating_sub(1);
            for e in loaded.errors {
                self.failures.push((b, e));
            }
            let mut keys = Vec::new();
            let mut water = Vec::new();
            for m in loaded.meshes {
                water.extend(m.water.iter().copied());
                if !m.is_empty() {
                    let k = mesh_key(b, m.kind);
                    keys.push(k);
                    sink.add_lod(k, m);
                }
            }
            let merged = if b.level > self.settings.min_level {
                merge_water(&water)
            } else {
                Vec::new()
            };
            self.blocks.insert(
                b,
                Slot::Loaded {
                    keys,
                    water,
                    merged,
                    used: self.frame,
                },
            );
        }
        // Mark wanted blocks used; queue the missing ones nearest first.
        let mut missing: Vec<(f32, LodBlock)> = Vec::new();
        for b in &self.wanted {
            match self.blocks.get_mut(b) {
                Some(Slot::Loaded { used, .. }) => *used = self.frame,
                Some(Slot::Loading) => {}
                None => missing.push((b.distance(eye.truncate()), *b)),
            }
        }
        missing.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, b) in missing {
            if self.in_flight >= self.cfg.max_in_flight {
                break;
            }
            if let Some(tx) = &self.jobs
                && tx.send(b).is_ok()
            {
                self.in_flight += 1;
                self.blocks.insert(b, Slot::Loading);
            }
        }
        if *hidden != self.hidden {
            self.hidden = hidden.clone();
            sink.set_lod_hidden(&self.hidden);
            self.water_dirty = true;
        }
        let s = swap(&self.shown, &self.wanted, |b| self.ready(b, sink));
        let changed = !s.show.is_empty() || !s.hide.is_empty();
        for b in &s.hide {
            self.shown.remove(b);
            if let Some(Slot::Loaded { keys, .. }) = self.blocks.get(b) {
                for k in keys {
                    sink.show_lod(*k, false);
                }
            }
        }
        for b in &s.show {
            self.shown.insert(*b);
            if let Some(Slot::Loaded { keys, .. }) = self.blocks.get(b) {
                for k in keys {
                    sink.show_lod(*k, true);
                }
            }
        }
        if self.cut {
            sink.cut_lod_fades();
            self.cut = !self.settled();
        }
        self.water_dirty |= changed;
        if self.water_dirty {
            self.water_dirty = false;
            self.sync_water(sink);
        }
        self.evict(sink);
        changed
    }

    /// Adds and removes LOD water planes to match the shown blocks.
    fn sync_water(&mut self, sink: &mut dyn LodSink) {
        let Some(style) = self.water.clone() else {
            return;
        };
        let mut want: HashMap<u64, WaterPlane> = HashMap::new();
        for b in &self.shown {
            let Some(Slot::Loaded { water, merged, .. }) = self.blocks.get(b) else {
                continue;
            };
            let plane = |min: Vec2, max: Vec2, height: f32| WaterPlane {
                min,
                max,
                height,
                style: Arc::clone(&style),
            };
            if b.level > self.settings.min_level {
                for (i, (min, max, h)) in merged.iter().enumerate() {
                    want.insert(water_key(*b, i), plane(*min, *max, *h));
                }
            } else {
                for (i, w) in water.iter().enumerate() {
                    if !self.hidden.contains(&w.cell) {
                        want.insert(water_key(*b, i), plane(w.min, w.max, w.height));
                    }
                }
            }
        }
        let gone: Vec<u64> = self
            .water_keys
            .iter()
            .filter(|k| !want.contains_key(k))
            .copied()
            .collect();
        for k in gone {
            sink.remove_lod_water(k);
            self.water_keys.remove(&k);
        }
        for (k, p) in want {
            if self.water_keys.insert(k) {
                sink.add_lod_water(k, p);
            }
        }
    }

    /// Drops the least recently wanted blocks beyond the cache size.
    fn evict(&mut self, sink: &mut dyn LodSink) {
        let mut spare: Vec<(u64, LodBlock)> = self
            .blocks
            .iter()
            .filter(|(b, _)| {
                !self.wanted.contains(b) && !self.shown.contains(b) && !self.kept.contains(b)
            })
            .filter_map(|(b, s)| match s {
                Slot::Loaded { used, .. } => Some((*used, *b)),
                Slot::Loading => None,
            })
            .collect();
        if spare.len() <= self.cfg.cache {
            return;
        }
        spare.sort_unstable();
        let n = spare.len() - self.cfg.cache;
        for (_, b) in spare.into_iter().take(n) {
            if let Some(Slot::Loaded { keys, .. }) = self.blocks.remove(&b) {
                for k in keys {
                    sink.remove_lod(k);
                }
            }
        }
    }

    /// Takes everything this stream put in `sink` out of it.
    pub fn clear(&mut self, sink: &mut dyn LodSink) {
        for (_, s) in self.blocks.drain() {
            if let Slot::Loaded { keys, .. } = s {
                for k in keys {
                    sink.remove_lod(k);
                }
            }
        }
        for k in self.water_keys.drain() {
            sink.remove_lod_water(k);
        }
        self.shown.clear();
        self.wanted.clear();
        self.kept.clear();
        self.cut = false;
        self.last_cell = None;
        self.in_flight = 0;
        // Loads still running land in `blocks` as fresh entries next
        // update; drain what already finished so they do not.
        while self.done.try_recv().is_ok() {}
    }
}

impl Drop for LodStream {
    /// Closes the job queue and detaches the workers: each finishes the
    /// load it is on, finds the queue closed and exits, so dropping the
    /// stream (leaving the worldspace) never waits for loads.
    fn drop(&mut self) {
        self.jobs = None;
        self.workers.clear();
    }
}

#[cfg(test)]
#[path = "lod_tests.rs"]
mod tests;
