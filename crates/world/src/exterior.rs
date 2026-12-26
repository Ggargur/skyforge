//! Exterior cell assembly: worldspace grid lookup, references (including
//! persistent ones from the worldspace's persistent cell) and landscape.

use std::collections::{HashMap, HashSet};

use sky_esp::Signature;
use sky_loadorder::GlobalFormId;
use sky_records::land::{LAND_POINTS, QUAD_GRID};
use sky_records::world::map_marker;
use sky_records::{Cell, Land, LandLayer, Ltex, RecordBody, RecordView, Txst, Wrld};

use crate::error::{Error, Result};
use crate::index::{ChildKind, PersistentBuilt, World};
use crate::scene::{CellLighting, CellScene};

/// Game units per exterior cell side.
pub const CELL_SIZE: f32 = 4096.0;

/// Diffuse map the engine uses where a quadrant has no base texture
/// (UESP: a null `BTXT` falls back to `dirt02.dds`).
pub const DEFAULT_LAND_DIFFUSE: &str = "textures/landscape/dirt02.dds";
/// Normal map paired with [`DEFAULT_LAND_DIFFUSE`].
pub const DEFAULT_LAND_NORMAL: &str = "textures/landscape/dirt02_n.dds";

/// Grid cell containing world position `(x, y)`.
pub fn grid_of(x: f32, y: f32) -> (i32, i32) {
    (
        (x / CELL_SIZE).floor() as i32,
        (y / CELL_SIZE).floor() as i32,
    )
}

/// Normalises a `TXST` texture path: lowercase, `/` separators, `textures/`
/// prefix.
pub fn normalize_texture_path(raw: &str) -> String {
    let mut p: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c == '\\' {
                '/'
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect();
    while p.starts_with('/') {
        p.remove(0);
    }
    if !p.starts_with("textures/") {
        p.insert_str(0, "textures/");
    }
    p
}

/// `WRLD` `PNAM` bits, named as xEdit names them (`Use Land Data`, `Use
/// LOD Data`, `Use Map Data`, `Use Water Data`, `Use Climate Data`, `Use
/// Image Space Data`, `Use Sky Cell`).
///
/// Honoured: land (the cells' `LAND` and the default land height; see
/// [`World::exterior`]), water (the default water height, see
/// [`World::worldspace`]), climate (the weather lookup, see the `weather`
/// module) and LOD (whose files are drawn, see [`World::lod_worldspace`]).
/// Parsed but not honoured yet: map, image space and sky cell. A child's
/// own data wins over the parent's: a cell that has a `LAND` of its own
/// keeps it, the parent's fills only the cells with none.
pub const PARENT_USE_LAND: u16 = 0x01;
/// See [`PARENT_USE_LAND`].
pub const PARENT_USE_LOD: u16 = 0x02;
/// See [`PARENT_USE_LAND`]: the parent's map markers too
/// ([`World::map_markers`]).
pub const PARENT_USE_MAP: u16 = 0x04;
/// See [`PARENT_USE_LAND`].
pub const PARENT_USE_WATER: u16 = 0x08;
/// See [`PARENT_USE_LAND`].
pub const PARENT_USE_CLIMATE: u16 = 0x10;
/// See [`PARENT_USE_LAND`]. Not honoured.
pub const PARENT_USE_IMAGE_SPACE: u16 = 0x20;
/// See [`PARENT_USE_LAND`]. Not honoured.
pub const PARENT_USE_SKY_CELL: u16 = 0x40;

/// Parents followed when a worldspace inherits from a worldspace that
/// inherits in turn.
const MAX_PARENTS: usize = 8;

/// Worldspace facts from the winning `WRLD`.
#[derive(Debug, Clone, PartialEq)]
pub struct Worldspace {
    pub id: GlobalFormId,
    pub edid: String,
    pub parent: Option<GlobalFormId>,
    /// `PNAM`: which parts are inherited from `parent` (the `PARENT_USE_*`
    /// bits).
    pub parent_flags: u16,
    /// `ONAM`: scale and x, y, z offsets of the world map.
    pub map_offset: Option<[f32; 4]>,
    /// `MNAM`: the world map's cells and camera.
    pub map_data: Option<sky_records::land::WorldMapData>,
    pub flags: u8,
    /// `NAM0`/`NAM9` object bounds (x, y) in game units.
    pub bounds: Option<([f32; 2], [f32; 2])>,
    /// `DNAM`: default land height and default water height; the
    /// parent's (and its parent's, ...) when `parent_flags` has
    /// [`PARENT_USE_LAND`] / [`PARENT_USE_WATER`].
    pub default_land_height: Option<f32>,
    pub default_water_height: Option<f32>,
    /// `NAM3`: the water type of the LOD water.
    pub lod_water: Option<GlobalFormId>,
}

/// A landscape texture resolved through `LTEX` → `TXST`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LandTexture {
    /// The `LTEX`; `None` for the engine default.
    pub ltex: Option<GlobalFormId>,
    /// Normalised `textures/...` paths.
    pub diffuse: String,
    pub normal: Option<String>,
}

impl LandTexture {
    /// The engine's default land texture.
    pub fn default_texture() -> LandTexture {
        LandTexture {
            ltex: None,
            diffuse: DEFAULT_LAND_DIFFUSE.to_owned(),
            normal: Some(DEFAULT_LAND_NORMAL.to_owned()),
        }
    }
}

/// An alpha layer of one quadrant.
#[derive(Debug, Clone, PartialEq)]
pub struct TextureLayer {
    pub texture: LandTexture,
    /// `ATXT` layer number; layers are kept sorted by it.
    pub layer: u16,
    /// Opacity per point of the quadrant's 17×17 grid (`row * 17 + col`).
    pub opacity: Vec<f32>,
}

/// Textures of one quadrant (0 south-west, 1 south-east, 2 north-west,
/// 3 north-east).
#[derive(Debug, Clone, PartialEq)]
pub struct Quadrant {
    pub base: LandTexture,
    pub layers: Vec<TextureLayer>,
    /// The cell hides this quadrant (`XCLC` land flags, see
    /// [`CellGrid::hidden_quadrants`](sky_records::world::CellGrid::hidden_quadrants)):
    /// it is neither drawn nor solid, and grows no grass. Walled cities
    /// hide the land their ground meshes replace.
    pub hidden: bool,
}

/// A cell's landscape, owned and resolved.
#[derive(Debug, Clone, PartialEq)]
pub struct Landscape {
    pub id: GlobalFormId,
    /// Absolute heights in game units, `row * 33 + col` from the south-west
    /// corner; `None` when the LAND has no `VHGT`.
    pub heights: Option<Vec<f32>>,
    /// `VNML` per vertex (unnormalised signed bytes).
    pub normals: Option<Vec<[i8; 3]>>,
    /// `VCLR` per vertex.
    pub colors: Option<Vec<[u8; 3]>>,
    pub quadrants: [Quadrant; 4],
}

impl Landscape {
    /// Marks the quadrants `hidden` says the cell hides.
    pub fn hide(&mut self, hidden: [bool; 4]) {
        for (q, h) in self.quadrants.iter_mut().zip(hidden) {
            q.hidden = h;
        }
    }
}

/// An assembled exterior cell.
#[derive(Debug, Clone, PartialEq)]
pub struct ExteriorCell {
    pub world: GlobalFormId,
    pub grid: (i32, i32),
    /// References and lights (persistent references whose position falls
    /// in this cell included).
    pub scene: CellScene,
    pub land: Option<Landscape>,
}

impl World<'_> {
    /// Decodes the winning `WRLD` record of `id`.
    pub fn worldspace(&self, id: GlobalFormId) -> Result<Worldspace> {
        let mut ws = self.worldspace_own(id)?;
        // Inherited defaults: the parent's data replaces the child's when
        // the flag says so (it is the parent's when the child has none).
        let mut up = ws.clone();
        for _ in 0..MAX_PARENTS {
            let Some(parent) = up.parent else { break };
            let Ok(p) = self.worldspace_own(parent) else {
                break;
            };
            if up.parent_flags & PARENT_USE_LAND != 0 && p.default_land_height.is_some() {
                ws.default_land_height = p.default_land_height;
            }
            if up.parent_flags & PARENT_USE_WATER != 0 && p.default_water_height.is_some() {
                ws.default_water_height = p.default_water_height;
            }
            up = p;
        }
        Ok(ws)
    }

    /// [`World::worldspace`] without inherited data.
    fn worldspace_own(&self, id: GlobalFormId) -> Result<Worldspace> {
        let not_found = || Error::WorldspaceNotFound(format!("{id:?}"));
        let loc = *self.records.get(&id).ok_or_else(not_found)?;
        let rec = self.record_at(loc)?;
        if rec.signature() != Signature(*b"WRLD") {
            return Err(not_found());
        }
        let body = RecordBody::new(&rec)?;
        let w = Wrld::decode(&body, false)?;
        let plugin = loc.plugin as usize;
        Ok(Worldspace {
            id,
            edid: w.edid.to_string(),
            parent: w
                .parent
                .and_then(|p| self.order.resolve(plugin, p.raw()).ok()),
            parent_flags: w.parent_flags.unwrap_or(0),
            map_offset: w.map_offset,
            map_data: w.map_data,
            flags: w.flags.unwrap_or(0),
            bounds: w.bounds_min.zip(w.bounds_max),
            default_land_height: w.land_data.map(|d| d[0]),
            default_water_height: w.land_data.map(|d| d[1]),
            lod_water: w
                .lod_water
                .and_then(|f| self.order.resolve(plugin, f.raw()).ok())
                .filter(|g| *g != GlobalFormId::NULL),
        })
    }

    /// The worldspace whose distant LOD `id` draws: `id` itself, or the
    /// parent (and so on up) while `PNAM` has [`PARENT_USE_LOD`]. A
    /// missing parent or a loop ends the walk at the last worldspace read.
    pub fn lod_worldspace(&self, id: GlobalFormId) -> Result<Worldspace> {
        let mut ws = self.worldspace_own(id)?;
        let mut seen = vec![id];
        for _ in 0..MAX_PARENTS {
            let Some(parent) = ws.parent.filter(|_| ws.parent_flags & PARENT_USE_LOD != 0) else {
                break;
            };
            if seen.contains(&parent) {
                break;
            }
            let Ok(p) = self.worldspace_own(parent) else {
                break;
            };
            seen.push(parent);
            ws = p;
        }
        Ok(ws)
    }

    /// Persistent references of `world`, by the grid cell their (winning)
    /// position falls in, and the map markers among them. Built once per
    /// worldspace.
    pub(crate) fn persistent_built(&self, world: GlobalFormId) -> &PersistentBuilt {
        static EMPTY: std::sync::OnceLock<PersistentBuilt> = std::sync::OnceLock::new();
        let Some(p) = self.persistent.get(&world) else {
            return EMPTY.get_or_init(PersistentBuilt::default);
        };
        p.built.get_or_init(|| {
            let mut out = PersistentBuilt::default();
            // A reference a later plugin moved into a cell of its own stands
            // there, not here: only those whose winner is in a persistent
            // group are listed, so no cell lists one twice.
            let Ok(mut spans) = self.persistent_spans(world) else {
                return out;
            };
            spans.sort_unstable();
            for &cell in &p.cells {
                let Ok((refs, _)) = self.gather_refs(self.cell_children(cell)) else {
                    continue;
                };
                for id in refs {
                    if !self
                        .records
                        .get(&id)
                        .is_some_and(|&l| crate::scene::in_spans(&spans, l))
                    {
                        continue;
                    }
                    let Some(Ok(rec)) = self.record(id) else {
                        continue;
                    };
                    // A plugin's deletion keeps the data.
                    if rec.flags() & crate::scene::FLAG_DELETED != 0 {
                        continue;
                    }
                    let Ok(body) = RecordBody::new(&rec) else {
                        continue;
                    };
                    let Ok(placed) = crate::scene::decode_placed(&body) else {
                        continue;
                    };
                    let Some(pos) = placed.placement else {
                        continue;
                    };
                    if let Some(m) = map_marker(&placed.subrecords) {
                        out.markers.push(crate::MapMarker::new(id, m, pos.position));
                    }
                    out.by_grid
                        .entry(grid_of(pos.position[0], pos.position[1]))
                        .or_default()
                        .push(id);
                }
            }
            out
        })
    }

    /// Byte ranges of the persistent cells' child groups of `world`.
    fn persistent_spans(&self, world: GlobalFormId) -> Result<Vec<(u32, u32, u32)>> {
        let mut spans = Vec::new();
        for &cell in self
            .persistent
            .get(&world)
            .map(|p| p.cells.as_slice())
            .unwrap_or(&[])
        {
            spans.extend(self.gather_refs_spans(cell)?);
        }
        Ok(spans)
    }

    fn gather_refs_spans(&self, cell: GlobalFormId) -> Result<Vec<(u32, u32, u32)>> {
        let mut spans = Vec::new();
        for g in self.cell_children(cell) {
            let group = self.group_at(g.loc)?;
            spans.push((
                g.loc.plugin,
                g.loc.offset,
                g.loc.offset + group.header.group_size,
            ));
        }
        Ok(spans)
    }

    /// Assembles the exterior cell at grid `(x, y)` of `world`: its own
    /// references, the persistent references positioned inside it, and its
    /// landscape. `Ok(None)` when no plugin defines that cell.
    ///
    /// A child worldspace whose `PNAM` has [`PARENT_USE_LAND`] takes the
    /// `LAND` of the same grid cell from its `WNAM` parent (and so on up)
    /// for cells that have none of their own (some of Whiterun's city
    /// cells). A cell with a `LAND` of its own keeps it (a choice: the
    /// child's data wins, as the other `PARENT_USE_*` data does). A parent
    /// that is missing, or a parent chain that loops, ends the search with
    /// no land.
    ///
    /// The cell's `XCLC` land flags then hide quadrants of that land, its
    /// own or inherited ([`Quadrant::hidden`]): Whiterun hides the land
    /// its `wrterrain` ground meshes replace.
    ///
    /// TODO: LOD data (#25); cells the child does not define at all stay
    /// absent.
    pub fn exterior(&self, world: GlobalFormId, x: i32, y: i32) -> Result<Option<ExteriorCell>> {
        let Some(cell_id) = self.exterior_id(world, x, y) else {
            return Ok(None);
        };
        let Some(&cell_loc) = self.records.get(&cell_id) else {
            return Ok(None);
        };
        let rec = self.record_at(cell_loc)?;
        let body = RecordBody::new(&rec)?;
        // With the first cell of a space, on the loader's thread: the
        // compass and discovery only read them ([`World::map_markers_ready`]).
        self.map_markers(world);
        let localized = self
            .plugins
            .get(cell_loc.plugin as usize)
            .is_some_and(|p| p.header().is_localized());
        let cell = Cell::decode(&body, localized)?;
        let lighting = cell.lighting.map(|l| CellLighting {
            ambient: l.ambient,
            directional: l.directional,
            fog_near_color: l.fog_near_color,
            fog_near: l.fog_near,
            fog_far: l.fog_far,
            directional_rot_xy: l.directional_rot_xy,
            directional_rot_z: l.directional_rot_z,
            directional_fade: l.directional_fade,
            fog_clip_distance: l.fog_clip_distance,
            fog_power: l.fog_power,
            ambient_cube: l.ambient_cube,
            extra: l.extra,
            tail: l.tail.to_vec(),
        });
        let mut scene = CellScene {
            id: cell_id,
            edid: cell.edid.to_string(),
            lighting,
            // Outdoors the weather's holds.
            image_space: None,
            water: self.cell_water(
                &cell,
                cell_loc.plugin as usize,
                Some((
                    world,
                    self.worldspace(world)
                        .ok()
                        .and_then(|w| w.default_water_height),
                )),
            ),
            instances: Vec::new(),
            lights: Vec::new(),
            actors: Vec::new(),
            skipped: Vec::new(),
        };

        // Own references: any winner inside this cell's groups. Persistent
        // references: only those whose winning position lies in this cell.
        let groups = self.cell_children(cell_id);
        let (mut refs, mut own_spans) = self.gather_refs(groups)?;
        own_spans.sort_unstable();
        let mut persistent_spans = self.persistent_spans(world)?;
        persistent_spans.sort_unstable();
        let in_grid: HashSet<GlobalFormId> = self
            .persistent_built(world)
            .by_grid
            .get(&(x, y))
            .map(|v| v.iter().copied().collect())
            .unwrap_or_default();
        refs.retain(|id| {
            // Drop own refs whose winner moved into the persistent cell but
            // positioned elsewhere.
            let Some(&loc) = self.records.get(id) else {
                return false;
            };
            !crate::scene::in_spans(&persistent_spans, loc) || in_grid.contains(id)
        });
        let mut seen: HashSet<GlobalFormId> = refs.iter().copied().collect();
        for id in self
            .persistent_built(world)
            .by_grid
            .get(&(x, y))
            .into_iter()
            .flatten()
        {
            if seen.insert(*id) {
                refs.push(*id);
            }
        }
        let mut spans = own_spans;
        spans.extend(persistent_spans);
        spans.sort_unstable();
        self.place_refs(&mut scene, refs, &spans)?;

        let mut land = match self.landscape(cell_id)? {
            Some(l) => Some(l),
            None => self.inherited_landscape(world, x, y)?,
        };
        if let Some(l) = &mut land {
            l.hide(cell.grid.map_or([false; 4], |g| g.hidden_quadrants()));
        }
        Ok(Some(ExteriorCell {
            world,
            grid: (x, y),
            scene,
            land,
        }))
    }

    /// Only the landscape of grid cell `(x, y)`, as [`World::exterior`]
    /// assembles it (inherited from a parent worldspace when the cell has
    /// none, with the quadrants the cell hides flagged), without placing
    /// references.
    pub fn exterior_land(&self, world: GlobalFormId, x: i32, y: i32) -> Result<Option<Landscape>> {
        let Some(cell_id) = self.exterior_id(world, x, y) else {
            return Ok(None);
        };
        let mut land = match self.landscape(cell_id)? {
            Some(l) => Some(l),
            None => self.inherited_landscape(world, x, y)?,
        };
        if let Some(l) = &mut land {
            l.hide(self.hidden_quadrants(cell_id)?);
        }
        Ok(land)
    }

    /// The quadrants exterior cell `cell` hides (`XCLC` land flags).
    fn hidden_quadrants(&self, cell: GlobalFormId) -> Result<[bool; 4]> {
        let Some(&loc) = self.records.get(&cell) else {
            return Ok([false; 4]);
        };
        let rec = self.record_at(loc)?;
        let body = RecordBody::new(&rec)?;
        let localized = self
            .plugins
            .get(loc.plugin as usize)
            .is_some_and(|p| p.header().is_localized());
        let cell = Cell::decode(&body, localized)?;
        Ok(cell.grid.map_or([false; 4], |g| g.hidden_quadrants()))
    }

    /// The landscape of grid cell `(x, y)` from the nearest ancestor of
    /// `world` that has one, as long as every step up inherits land.
    fn inherited_landscape(
        &self,
        world: GlobalFormId,
        x: i32,
        y: i32,
    ) -> Result<Option<Landscape>> {
        let mut id = world;
        let mut seen = vec![world];
        for _ in 0..MAX_PARENTS {
            // A `WNAM` that points at nothing ends the walk.
            let Ok(ws) = self.worldspace_own(id) else {
                return Ok(None);
            };
            let Some(parent) = ws.parent.filter(|_| ws.parent_flags & PARENT_USE_LAND != 0) else {
                return Ok(None);
            };
            if seen.contains(&parent) {
                return Ok(None);
            }
            seen.push(parent);
            if let Some(cell) = self.exterior_id(parent, x, y)
                && let Some(land) = self.landscape(cell)?
            {
                return Ok(Some(land));
            }
            id = parent;
        }
        Ok(None)
    }

    /// The terrain's height under (`x`, `y`) of `world`, at the nearest
    /// `LAND` vertex: for a place whose cell is not loaded. It reads the
    /// record.
    pub fn land_height(&self, world: GlobalFormId, x: f32, y: f32) -> Option<f32> {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        let (gx, gy) = crate::grid_of(x, y);
        let cell = self.exterior_id(world, gx, gy)?;
        let heights = self.landscape(cell).ok()??.heights?;
        let vertex = |at: f32, g: i32| {
            let off = f64::from(at) - f64::from(g) * 4096.0;
            (off / 128.0).round().clamp(0.0, 32.0) as usize
        };
        heights.get(vertex(y, gy) * 33 + vertex(x, gx)).copied()
    }

    /// The winning `LAND` among the temporary children of `cell`.
    fn landscape(&self, cell: GlobalFormId) -> Result<Option<Landscape>> {
        let mut land_id = None;
        for g in self.cell_children(cell) {
            if g.kind != ChildKind::Temporary {
                continue;
            }
            for r in self.group_at(g.loc)?.records() {
                let r = r?;
                if r.signature() == Signature(*b"LAND") {
                    land_id = Some(self.order.resolve(g.loc.plugin as usize, r.form_id())?);
                }
            }
        }
        let Some(id) = land_id else { return Ok(None) };
        let Some(&loc) = self.records.get(&id) else {
            return Ok(None);
        };
        let rec = self.record_at(loc)?;
        if rec.signature() != Signature(*b"LAND") || rec.flags() & 0x20 != 0 {
            return Ok(None);
        }
        let body = RecordBody::new(&rec)?;
        let land = Land::decode(&body, false)?;
        let plugin = loc.plugin as usize;

        let heights = land.heights.map(|h| h.heights().to_vec());
        let normals = land
            .normals
            .map(|_| (0..LAND_POINTS).filter_map(|i| land.normal(i)).collect());
        let colors = land
            .colors
            .map(|_| (0..LAND_POINTS).filter_map(|i| land.color(i)).collect());

        let mut textures: HashMap<GlobalFormId, LandTexture> = HashMap::new();
        let mut resolve = |raw: sky_records::FormRef| -> LandTexture {
            if raw.is_null() {
                return LandTexture::default_texture();
            }
            let Ok(id) = self.order.resolve(plugin, raw.raw()) else {
                return LandTexture::default_texture();
            };
            textures
                .entry(id)
                .or_insert_with(|| self.land_texture(id))
                .clone()
        };
        let mut quadrants: [Quadrant; 4] = std::array::from_fn(|_| Quadrant {
            base: LandTexture::default_texture(),
            layers: Vec::new(),
            hidden: false,
        });
        for l in &land.layers {
            match l {
                LandLayer::Base {
                    texture, quadrant, ..
                } => {
                    if let Some(q) = quadrants.get_mut(usize::from(*quadrant)) {
                        q.base = resolve(*texture);
                    }
                }
                LandLayer::Alpha {
                    texture,
                    quadrant,
                    layer,
                    points,
                    ..
                } => {
                    let Some(q) = quadrants.get_mut(usize::from(*quadrant)) else {
                        continue;
                    };
                    let mut opacity = vec![0.0f32; QUAD_GRID * QUAD_GRID];
                    for p in points {
                        if let Some(o) = opacity.get_mut(usize::from(p.position)) {
                            *o = p.opacity.clamp(0.0, 1.0);
                        }
                    }
                    q.layers.push(TextureLayer {
                        texture: resolve(*texture),
                        layer: *layer,
                        opacity,
                    });
                }
            }
        }
        for q in &mut quadrants {
            q.layers.sort_by_key(|l| l.layer);
        }
        Ok(Some(Landscape {
            id,
            heights,
            normals,
            colors,
            quadrants,
        }))
    }

    /// Resolves an `LTEX` to its `TXST` diffuse and normal maps; the
    /// default texture when anything is missing.
    fn land_texture(&self, ltex: GlobalFormId) -> LandTexture {
        let resolve = || -> Option<LandTexture> {
            let loc = *self.records.get(&ltex)?;
            let rec = self.record_at(loc).ok()?;
            let body = RecordBody::new(&rec).ok()?;
            let lt = Ltex::decode(&body, false).ok()?;
            let txst_id = self
                .order
                .resolve(loc.plugin as usize, lt.texture_set?.raw())
                .ok()?;
            let rec = self.record(txst_id)?.ok()?;
            let body = RecordBody::new(&rec).ok()?;
            let t = Txst::decode(&body, false).ok()?;
            let path = |i: usize| {
                t.textures[i]
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .map(normalize_texture_path)
            };
            Some(LandTexture {
                ltex: Some(ltex),
                diffuse: path(0)?,
                normal: path(1),
            })
        };
        resolve().unwrap_or_else(LandTexture::default_texture)
    }
}
