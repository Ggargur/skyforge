//! Distant LOD of exterior worldspaces: terrain (`.btr`), objects (`.bto`)
//! and LOD water, as documented by the community LOD tools (xLODGen,
//! DynDOLOD) and the UESP file format pages.
//!
//! # Files
//!
//! * `lodsettings/<world>.lod` (16 bytes): south-west cell x and y (`i16`
//!   each), stride in cells (`i32`), lowest and highest LOD level (`i32`
//!   each, 4 and 32 in vanilla).
//! * `meshes/terrain/<world>/<world>.<level>.<x>.<y>.btr`: terrain of the
//!   block of `level`×`level` cells whose south-west cell is `(x, y)`.
//!   Blocks of a level sit on a grid of `level` cells starting at the
//!   settings' south-west cell. Vertices are block-local (the shape's
//!   scale applies, the block origin `(x, y) × 4096` does not appear in the
//!   file). A shape named `land` with its own diffuse and model-space normal
//!   map (`textures/terrain/<world>/<world>.<level>.<x>.<y>[_n].dds`), and
//!   water quads under a node named `WATER` with no shader: one quad per
//!   cell at that cell's water height.
//! * `meshes/terrain/<world>/objects/<world>.<level>.<x>.<y>.bto`: object
//!   LOD of the same block, levels 4 to 16. Shapes carry a world
//!   transform (translation = block origin) and use the object atlas.
//! * `meshes/terrain/<world>/trees/<world>.4.<x>.<y>.btt`: tree billboards
//!   of level-4 blocks (see [`crate::lod_trees`]).
//!
//! # Hiding under loaded cells
//!
//! Level-4 object and water shapes are `BSSubIndexTriShape`s with one
//! segment per cell: segment `i` covers cell `(x + i / 4, y + i % 4)`
//! (column-major, checked on vanilla data). The renderer leaves out the
//! segments of loaded cells. Terrain LOD has no segments: it is hidden per
//! pixel over loaded cells instead (see `lod.wgsl`).

use std::ops::Range;

use glam::{Mat4, Vec2, Vec3};
use sky_nif::{Block, Mesh, Nif, SegmentData, TriShapeKind};

use crate::lod_trees::TreeBillboards;
use crate::mesh::{Aabb, PackedMesh, pack_mesh};
use crate::{Material, Result};

/// Game units per cell side.
pub const CELL_SIZE: f32 = 4096.0;

/// A cell's grid coordinates.
pub type Grid = (i32, i32);

/// The contents of `lodsettings/<world>.lod`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LodSettings {
    /// South-west cell of the LOD grid.
    pub south_west: Grid,
    /// Width of the LOD grid in cells.
    pub stride: u32,
    /// Finest and coarsest LOD level (cells per block side).
    pub min_level: u32,
    pub max_level: u32,
}

impl LodSettings {
    /// Vanilla Tamriel's settings, for worldspaces without a `.lod` file.
    pub const DEFAULT: LodSettings = LodSettings {
        south_west: (-96, -96),
        stride: 256,
        min_level: 4,
        max_level: 32,
    };

    /// Parses a `.lod` file; `None` when it is too short or the levels
    /// are not powers of two with `min <= max`.
    pub fn parse(b: &[u8]) -> Option<LodSettings> {
        let i16_at = |o: usize| Some(i16::from_le_bytes(b.get(o..o + 2)?.try_into().ok()?));
        let i32_at = |o: usize| Some(i32::from_le_bytes(b.get(o..o + 4)?.try_into().ok()?));
        let s = LodSettings {
            south_west: (i32::from(i16_at(0)?), i32::from(i16_at(2)?)),
            stride: u32::try_from(i32_at(4)?).ok()?,
            min_level: u32::try_from(i32_at(8)?).ok()?,
            max_level: u32::try_from(i32_at(12)?).ok()?,
        };
        let ok = s.min_level.is_power_of_two()
            && s.max_level.is_power_of_two()
            && s.min_level <= s.max_level
            && s.max_level <= 256;
        ok.then_some(s)
    }

    /// VFS path of a worldspace's settings.
    pub fn path(world: &str) -> String {
        format!("lodsettings/{}.lod", world.to_lowercase())
    }

    /// LOD levels from finest to coarsest (4, 8, 16, 32 in vanilla).
    pub fn levels(&self) -> impl Iterator<Item = u32> + '_ {
        std::iter::successors(Some(self.min_level), |l| l.checked_mul(2))
            .take_while(|l| *l <= self.max_level)
    }

    /// The level-`level` block containing `cell`.
    pub fn block_at(&self, level: u32, cell: Grid) -> LodBlock {
        let l = level as i32;
        let snap = |c: i32, o: i32| o + (c - o).div_euclid(l) * l;
        LodBlock {
            level,
            x: snap(cell.0, self.south_west.0),
            y: snap(cell.1, self.south_west.1),
        }
    }
}

/// One LOD block: `level`×`level` cells from south-west cell `(x, y)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LodBlock {
    pub level: u32,
    pub x: i32,
    pub y: i32,
}

impl LodBlock {
    pub fn new(level: u32, x: i32, y: i32) -> LodBlock {
        LodBlock { level, x, y }
    }

    /// `meshes/terrain/<world>/<world>.<level>.<x>.<y>.btr`.
    pub fn terrain_path(&self, world: &str) -> String {
        let w = world.to_lowercase();
        format!(
            "meshes/terrain/{w}/{w}.{}.{}.{}.btr",
            self.level, self.x, self.y
        )
    }

    /// `meshes/terrain/<world>/objects/<world>.<level>.<x>.<y>.bto`.
    pub fn objects_path(&self, world: &str) -> String {
        let w = world.to_lowercase();
        format!(
            "meshes/terrain/{w}/objects/{w}.{}.{}.{}.bto",
            self.level, self.x, self.y
        )
    }

    /// World position of the south-west corner.
    pub fn origin(&self) -> Vec2 {
        Vec2::new(self.x as f32, self.y as f32) * CELL_SIZE
    }

    /// Side length in game units.
    pub fn size(&self) -> f32 {
        self.level as f32 * CELL_SIZE
    }

    pub fn contains_cell(&self, c: Grid) -> bool {
        let l = self.level as i32;
        (self.x..self.x + l).contains(&c.0) && (self.y..self.y + l).contains(&c.1)
    }

    /// Whether the two blocks share any cell.
    pub fn overlaps(&self, o: &LodBlock) -> bool {
        let (a, b) = (self.level as i32, o.level as i32);
        self.x < o.x + b && o.x < self.x + a && self.y < o.y + b && o.y < self.y + a
    }

    /// Distance in the XY plane from `p` to the block's square (0 inside).
    pub fn distance(&self, p: Vec2) -> f32 {
        let min = self.origin();
        let max = min + Vec2::splat(self.size());
        (p.clamp(min, max) - p).length()
    }

    /// The four blocks of the next finer level covering this one.
    pub fn children(&self) -> [LodBlock; 4] {
        let h = (self.level / 2).max(1);
        let s = h as i32;
        [(0, 0), (s, 0), (0, s), (s, s)].map(|(dx, dy)| LodBlock::new(h, self.x + dx, self.y + dy))
    }

    /// A stable 36-bit key: log2 of the level, then x and y (16 bits each).
    pub fn key(&self) -> u64 {
        (u64::from(self.level.trailing_zeros()) << 32)
            | (u64::from(self.x as u16) << 16)
            | u64::from(self.y as u16)
    }
}

/// Which file of a block a mesh came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LodKind {
    /// `.btr`: block-local vertices; the block origin is added.
    Terrain,
    /// `.bto`: shapes carry their own world transform.
    Objects,
    /// `.btt`: tree billboards (see [`crate::lod_trees`]).
    Trees,
}

/// One drawable LOD shape in world space.
#[derive(Debug, Clone, PartialEq)]
pub struct LodShape {
    /// World-space vertices (the shape transform and block origin applied).
    pub mesh: PackedMesh,
    /// Index ranges by the cell they belong to, for hiding the shape under
    /// loaded cells; empty when the shape has no per-cell segments.
    pub cells: Vec<(Grid, Range<u32>)>,
    pub diffuse: Option<String>,
    pub normal: Option<String>,
    pub model_space_normals: bool,
    /// Alpha-test threshold (0..1) when the shape alpha-tests.
    pub alpha_test: Option<f32>,
    pub two_sided: bool,
    /// Terrain: hidden per pixel over loaded cells.
    pub clip_loaded: bool,
    pub bounds: Aabb,
}

impl LodShape {
    /// The index ranges to draw with the cells for which `hidden` is true
    /// left out, adjacent ranges merged.
    pub fn visible_ranges(&self, hidden: impl Fn(Grid) -> bool) -> Vec<Range<u32>> {
        visible_ranges(&self.cells, self.mesh.indices.len() as u32, hidden)
    }
}

/// [`LodShape::visible_ranges`] from the shape's cell ranges and index
/// count.
pub fn visible_ranges(
    cells: &[(Grid, Range<u32>)],
    index_count: u32,
    hidden: impl Fn(Grid) -> bool,
) -> Vec<Range<u32>> {
    if cells.is_empty() {
        return std::iter::once(0..index_count).collect();
    }
    let mut sorted: Vec<&(Grid, Range<u32>)> = cells.iter().collect();
    sorted.sort_by_key(|(_, r)| r.start);
    let mut out: Vec<Range<u32>> = Vec::new();
    for (c, r) in sorted {
        if hidden(*c) || r.is_empty() {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.end == r.start => last.end = r.end,
            _ => out.push(r.clone()),
        }
    }
    out
}

/// A LOD water rectangle within one cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LodWater {
    pub cell: Grid,
    pub min: Vec2,
    pub max: Vec2,
    pub height: f32,
}

/// Everything one LOD file of a block draws.
#[derive(Debug, Clone, PartialEq)]
pub struct LodMesh {
    pub block: LodBlock,
    pub kind: LodKind,
    pub shapes: Vec<LodShape>,
    pub water: Vec<LodWater>,
    /// Tree billboards (`.btt` only).
    pub trees: Option<TreeBillboards>,
}

impl LodMesh {
    /// The tree billboards of `block`.
    pub fn trees(block: LodBlock, trees: TreeBillboards) -> LodMesh {
        LodMesh {
            block,
            kind: LodKind::Trees,
            shapes: Vec::new(),
            water: Vec::new(),
            trees: Some(trees),
        }
    }

    /// Nothing to draw (water aside).
    pub fn is_empty(&self) -> bool {
        self.shapes.is_empty() && self.trees.is_none()
    }

    /// Every texture the shapes and trees bind (deduplicated).
    pub fn texture_paths(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .shapes
            .iter()
            .flat_map(|s| s.diffuse.iter().chain(&s.normal).cloned())
            .chain(self.trees.iter().map(|t| t.atlas.clone()))
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// Vertex, index and instance bytes on the GPU.
    pub fn gpu_bytes(&self) -> u64 {
        self.shapes.iter().map(|s| s.mesh.gpu_bytes()).sum::<u64>()
            + self.trees.as_ref().map_or(0, TreeBillboards::gpu_bytes)
    }
}

/// One shape of a LOD file before conversion.
#[derive(Debug, Clone)]
pub struct SourceShape {
    pub mesh: Mesh,
    pub material: Material,
    /// `BSSubIndexTriShape` segments (index offset and triangle count).
    pub segments: Vec<SegmentData>,
    /// No shader, or a water shader: LOD water.
    pub water: bool,
}

/// Parses a `.btr`/`.bto` file of `block`.
pub fn parse_lod(bytes: &[u8], kind: LodKind, block: LodBlock) -> Result<LodMesh> {
    let nif = Nif::parse(bytes)?;
    let mut shapes = Vec::new();
    for mesh in nif.meshes() {
        let mesh = mesh?;
        let segments = match nif.block(mesh.block) {
            Some(Block::TriShape(t)) => match &t.kind {
                TriShapeKind::BSSubIndexTriShape { segments } => segments.clone(),
                _ => Vec::new(),
            },
            _ => Vec::new(),
        };
        let material = Material::for_mesh(&nif, &mesh);
        let water = nif.resolve(mesh.shader_property).is_none()
            || material.shading == crate::material::Shading::Water;
        shapes.push(SourceShape {
            mesh,
            material,
            segments,
            water,
        });
    }
    build_lod(shapes, kind, block)
}

/// Converts the shapes of one LOD file of `block` to world space.
pub fn build_lod(shapes: Vec<SourceShape>, kind: LodKind, block: LodBlock) -> Result<LodMesh> {
    let offset = match kind {
        LodKind::Terrain => block.origin().extend(0.0),
        LodKind::Objects | LodKind::Trees => Vec3::ZERO,
    };
    let mut out = LodMesh {
        block,
        kind,
        shapes: Vec::new(),
        water: Vec::new(),
        trees: None,
    };
    for s in shapes {
        let xf = Mat4::from_translation(offset) * crate::mesh::transform_to_mat4(&s.mesh.transform);
        if s.water {
            if kind == LodKind::Terrain {
                out.water.extend(water_rects(&s.mesh, &xf));
            }
            continue;
        }
        let mut packed = pack_mesh(&s.mesh)?;
        let rot = glam::Mat3::from_mat4(xf);
        for v in &mut packed.vertices {
            v.position = xf.transform_point3(Vec3::from(v.position)).into();
            v.normal = (rot * Vec3::from(v.normal))
                .try_normalize()
                .unwrap_or(Vec3::Z)
                .into();
            let t = (rot * Vec3::from_slice(&v.tangent[..3]))
                .try_normalize()
                .unwrap_or(Vec3::ZERO);
            v.tangent = [t.x, t.y, t.z, v.tangent[3]];
        }
        packed.transform = Mat4::IDENTITY;
        let Some(bounds) =
            Aabb::from_points(packed.vertices.iter().map(|v| Vec3::from(v.position)))
        else {
            continue;
        };
        packed.bounds = Some(bounds);
        let mut cells = segment_cells(&s.segments, block, packed.indices.len() as u32);
        if cells.is_empty() && kind == LodKind::Objects {
            cells = regroup_by_cell(&packed.vertices, &mut packed.indices, block);
        }
        let m = &s.material;
        out.shapes.push(LodShape {
            cells,
            diffuse: m.textures.diffuse.clone(),
            normal: m.textures.normal.clone(),
            model_space_normals: m.model_space_normals,
            alpha_test: m.alpha.test.map(|t| t.threshold),
            two_sided: m.two_sided,
            clip_loaded: kind == LodKind::Terrain,
            bounds,
            mesh: packed,
        });
    }
    Ok(out)
}

/// Index ranges per cell from per-cell segments; empty unless there is
/// exactly one segment per cell of the block.
fn segment_cells(
    segments: &[SegmentData],
    block: LodBlock,
    index_count: u32,
) -> Vec<(Grid, Range<u32>)> {
    let l = block.level as usize;
    if l < 2 || segments.len() != l * l {
        return Vec::new();
    }
    segments
        .iter()
        .enumerate()
        .filter(|(_, s)| s.num_triangles > 0)
        .map(|(i, s)| {
            let start = s.index.min(index_count);
            let end = s
                .index
                .saturating_add(s.num_triangles.saturating_mul(3))
                .min(index_count);
            let cell = (block.x + (i / l) as i32, block.y + (i % l) as i32);
            (cell, start..end)
        })
        .collect()
}

/// Per-cell index ranges for an object shape without per-cell segments
/// (every level above 4, and generated LOD may split or omit them): its
/// triangles reordered by the block cell under their centre. Vertices are
/// in world space.
fn regroup_by_cell(
    vertices: &[crate::mesh::Vertex],
    indices: &mut crate::mesh::Indices,
    block: LodBlock,
) -> Vec<(Grid, Range<u32>)> {
    use crate::mesh::Indices;
    let l = block.level as i32;
    if l < 2 {
        return Vec::new();
    }
    let flat: Vec<u32> = match indices {
        Indices::U16(v) => v.iter().map(|&i| u32::from(i)).collect(),
        Indices::U32(v) => v.clone(),
    };
    let tris = flat.as_chunks::<3>().0;
    let cell_of = |t: &[u32; 3]| -> i32 {
        let c = t
            .iter()
            .filter_map(|&i| vertices.get(i as usize))
            .map(|v| Vec2::new(v.position[0], v.position[1]))
            .sum::<Vec2>()
            / 3.0;
        let g = (c / CELL_SIZE).floor().as_ivec2();
        // Saturating: a broken file's position casts to the ends of i32.
        let dx = g.x.saturating_sub(block.x).clamp(0, l - 1);
        let dy = g.y.saturating_sub(block.y).clamp(0, l - 1);
        dx * l + dy
    };
    let mut order: Vec<(i32, usize)> = tris
        .iter()
        .enumerate()
        .map(|(i, t)| (cell_of(t), i))
        .collect();
    order.sort_by_key(|&(c, i)| (c, i));
    let sorted = order.iter().flat_map(|&(_, i)| tris[i]);
    match indices {
        Indices::U16(v) => *v = sorted.map(|i| i as u16).collect(),
        Indices::U32(v) => *v = sorted.collect(),
    }
    let mut out: Vec<(Grid, Range<u32>)> = Vec::new();
    for (k, &(c, _)) in order.iter().enumerate() {
        let cell = (block.x + c / l, block.y + c % l);
        let at = (k * 3) as u32;
        match out.last_mut() {
            Some((last, r)) if *last == cell => r.end = at + 3,
            _ => out.push((cell, at..at + 3)),
        }
    }
    out
}

/// Water rectangles of a water shape, split at cell borders. Triangles are
/// paired into axis-aligned quads (two triangles with the same bounds);
/// any other triangle counts as its bounding rectangle.
fn water_rects(mesh: &Mesh, xf: &Mat4) -> Vec<LodWater> {
    let world: Vec<Vec3> = mesh
        .positions
        .iter()
        .map(|p| xf.transform_point3(Vec3::from(*p)))
        .collect();
    let tri_box = |t: &[u16; 3]| -> Option<(Vec2, Vec2, f32)> {
        let p: Vec<Vec3> = t
            .iter()
            .map(|&i| world.get(usize::from(i)).copied())
            .collect::<Option<_>>()?;
        let min = p
            .iter()
            .fold(Vec2::splat(f32::MAX), |a, v| a.min(v.truncate()));
        let max = p
            .iter()
            .fold(Vec2::splat(f32::MIN), |a, v| a.max(v.truncate()));
        let z = p.iter().map(|v| v.z).sum::<f32>() / 3.0;
        Some((min, max, z))
    };
    let tris = mesh.indices.as_chunks::<3>().0;
    let mut rects: Vec<(Vec2, Vec2, f32)> = Vec::new();
    let mut i = 0;
    while i < tris.len() {
        let Some(a) = tri_box(&tris[i]) else {
            i += 1;
            continue;
        };
        let pair = tris.get(i + 1).and_then(tri_box);
        match pair {
            Some(b)
                if (a.0 - b.0).abs().max_element() < 1.0
                    && (a.1 - b.1).abs().max_element() < 1.0 =>
            {
                rects.push((a.0, a.1, (a.2 + b.2) * 0.5));
                i += 2;
            }
            _ => {
                rects.push(a);
                i += 1;
            }
        }
    }
    let mut out = Vec::new();
    for (min, max, z) in rects {
        if (max - min).min_element() <= 0.0 {
            continue;
        }
        let c0 = (min / CELL_SIZE).floor().as_ivec2();
        let c1 = ((max / CELL_SIZE).ceil().as_ivec2() - 1).max(c0);
        for cy in c0.y..=c1.y {
            for cx in c0.x..=c1.x {
                let cmin = Vec2::new(cx as f32, cy as f32) * CELL_SIZE;
                let cmax = cmin + Vec2::splat(CELL_SIZE);
                let (lo, hi) = (min.max(cmin), max.min(cmax));
                if (hi - lo).min_element() > 0.0 {
                    out.push(LodWater {
                        cell: (cx, cy),
                        min: lo,
                        max: hi,
                        height: z,
                    });
                }
            }
        }
    }
    out
}

/// Merges water rectangles of equal height into fewer, larger ones: whole
/// cells first joined along rows, then rows of equal span stacked. Used
/// for blocks that are never under loaded cells.
pub fn merge_water(pieces: &[LodWater]) -> Vec<(Vec2, Vec2, f32)> {
    use std::collections::BTreeMap;
    let full = |w: &LodWater| (w.max - w.min - Vec2::splat(CELL_SIZE)).abs().max_element() < 0.5;
    let mut out: Vec<(Vec2, Vec2, f32)> = Vec::new();
    // Rows of full cells: (height bits, y) → sorted x.
    let mut rows: BTreeMap<(u32, i32), Vec<i32>> = BTreeMap::new();
    for w in pieces {
        if full(w) {
            rows.entry((w.height.to_bits(), w.cell.1))
                .or_default()
                .push(w.cell.0);
        } else {
            out.push((w.min, w.max, w.height));
        }
    }
    // Runs (height, x0, x1) per y.
    let mut runs: BTreeMap<(u32, i32, i32), Vec<i32>> = BTreeMap::new();
    for ((h, y), mut xs) in rows {
        xs.sort_unstable();
        xs.dedup();
        let mut start = xs[0];
        let mut prev = xs[0];
        for &x in xs.iter().skip(1).chain(std::iter::once(&i32::MAX)) {
            if x != prev + 1 {
                runs.entry((h, start, prev)).or_default().push(y);
                start = x;
            }
            prev = x;
        }
    }
    for ((h, x0, x1), mut ys) in runs {
        ys.sort_unstable();
        let mut start = ys[0];
        let mut prev = ys[0];
        for &y in ys.iter().skip(1).chain(std::iter::once(&i32::MAX)) {
            if y != prev + 1 {
                out.push((
                    Vec2::new(x0 as f32, start as f32) * CELL_SIZE,
                    Vec2::new((x1 + 1) as f32, (prev + 1) as f32) * CELL_SIZE,
                    f32::from_bits(h),
                ));
                start = y;
            }
            prev = y;
        }
    }
    out
}

/// Frames a LOD block takes to fade in or out (half a second at 60 fps).
pub const LOD_FADE_FRAMES: u64 = 30;

/// How much of a fading block draws: a screen-door dither keeps
/// `amount` of its pixels. A block fading out uses the inverted pattern,
/// so blocks fading in and out together never draw the same pixel and
/// never both leave one empty.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fade {
    pub amount: f32,
    pub invert: bool,
}

impl Fade {
    /// Fully drawn.
    pub const OPAQUE: Fade = Fade {
        amount: 1.0,
        invert: false,
    };
}

/// How far (0 to 1) a fade begun at `start` with `done` already done is
/// at `frame`.
fn progress(start: u64, done: f32, frame: u64) -> f32 {
    (done + frame.saturating_sub(start) as f32 / LOD_FADE_FRAMES as f32).min(1.0)
}

/// The blocks fading in or out, by scene key.
#[derive(Debug, Clone, Default)]
pub struct LodFades {
    /// Key to (first frame, progress then, fading in).
    active: std::collections::HashMap<u64, (u64, f32, bool)>,
}

impl LodFades {
    fn start(&mut self, key: u64, frame: u64, fade_in: bool) {
        // Carry on from how much draws now, so a reversal does not jump.
        let drawn = self.get(key, frame).map(|f| f.amount);
        let done = match (drawn, fade_in) {
            (Some(a), true) => a,
            (Some(a), false) => 1.0 - a,
            (None, _) => 0.0,
        };
        self.active.insert(key, (frame, done, fade_in));
    }

    /// Starts fading `key` in at `frame` (from where it is, if fading out).
    pub fn fade_in(&mut self, key: u64, frame: u64) {
        self.start(key, frame, true);
    }

    /// Starts fading `key` out at `frame` (from where it is, if fading in).
    pub fn fade_out(&mut self, key: u64, frame: u64) {
        self.start(key, frame, false);
    }

    /// Ends every fade: the next [`finish`](Self::finish) reports each.
    pub fn end_all(&mut self) {
        for (_, so_far, _) in self.active.values_mut() {
            *so_far = 1.0;
        }
    }

    pub fn remove(&mut self, key: u64) {
        self.active.remove(&key);
    }

    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }

    /// Whether `key` is fading out (still drawn while hidden).
    pub fn fading_out(&self, key: u64) -> bool {
        self.active.get(&key).is_some_and(|(_, _, i)| !*i)
    }

    /// The fade of `key` at `frame`; `None` when it is not fading.
    pub fn get(&self, key: u64, frame: u64) -> Option<Fade> {
        let &(start, done, fade_in) = self.active.get(&key)?;
        let t = progress(start, done, frame);
        Some(if fade_in {
            Fade {
                amount: t,
                invert: false,
            }
        } else {
            Fade {
                amount: 1.0 - t,
                invert: true,
            }
        })
    }

    /// Every fade at `frame`, by key.
    pub fn iter(&self, frame: u64) -> impl Iterator<Item = (u64, Fade)> + '_ {
        self.active
            .keys()
            .filter_map(move |&k| Some((k, self.get(k, frame)?)))
    }

    /// Ends the fades complete at `frame`, appending `(key, faded in)`.
    pub fn finish(&mut self, frame: u64, done: &mut Vec<(u64, bool)>) {
        self.active.retain(|&k, &mut (start, so_far, fade_in)| {
            let over = progress(start, so_far, frame) >= 1.0;
            if over {
                done.push((k, fade_in));
            }
            !over
        });
    }
}

#[cfg(test)]
#[path = "lod_tests.rs"]
mod tests;
