//! Landscape grass: the `GRAS` records an `LTEX` lists in `GNAM`, and the
//! deterministic placement of their instances over a cell's landscape.
//!
//! What is documented (UESP `GRAS`/`LTEX`, xEdit): the `DATA` fields and
//! that a landscape texture scatters its grasses where it is painted. The
//! placement rule itself is not documented; this module's reconstruction,
//! with its unverified parts marked UNVERIFIED:
//!
//! * Candidates lie on a square grid of [`GrassSettings::spacing`] units
//!   (the original's `iMinGrassSize`, 20 by default), one candidate per
//!   point and grass type. UNVERIFIED (grid shape).
//! * A texture scatters only its first
//!   [`GrassSettings::max_types_per_texture`] grasses (the original's
//!   `iMaxGrassTypesPerTexure`, 2 by default). UNVERIFIED (which ones).
//! * A candidate is kept with probability `density / 100` times the weight
//!   of the grass's texture at the point (the composited layer opacities,
//!   as the landscape shader blends them). UNVERIFIED (the weight factor).
//! * It moves by up to `position range` units on X and Y, gets a random
//!   yaw, a scale of `1 ± height range` (all axes with "uniform scaling",
//!   else Z only) and a brightness of `1 - u * color range`. UNVERIFIED
//!   (distributions; the darkening-only colour variation).
//! * It is dropped where the ground's slope is outside `min..=max slope`
//!   degrees or the water rule (`units from water` and its type) fails.
//! * With "fit to slope" it leans to the ground normal.
//! * It is tinted by the landscape's vertex colour under it. UNVERIFIED.
//!
//! Every random draw hashes the cell, the grid point and the grass's form
//! id, so a cell always gets the same grass, whatever thread builds it.

use sky_loadorder::GlobalFormId;
use sky_records::grass::GrassData;
use sky_records::land::{WRLD_NO_GRASS, Wrld};
use sky_records::{Gras, Ltex, RecordView};

use crate::exterior::{CELL_SIZE, Landscape, TextureLayer};
use crate::index::World;
use crate::scene::normalize_model_path;

/// Vertices per landscape row (`VHGT` is 33×33).
const LAND_GRID: usize = 33;
/// Units between landscape vertices.
const VERTEX_SPACING: f32 = CELL_SIZE / 32.0;
/// Points per quadrant row of the alpha layers.
const QUAD_GRID: usize = 17;

/// The original's `iMinGrassSize` default (`Skyrim.ini` `[Grass]`).
pub const DEFAULT_MIN_GRASS_SIZE: f32 = 20.0;
/// `fGrassStartFadeDistance` (`SkyrimPrefs.ini`, high preset).
pub const DEFAULT_GRASS_START_FADE: f32 = 7000.0;
/// `fGrassFadeRange`. UNVERIFIED default.
pub const DEFAULT_GRASS_FADE_RANGE: f32 = 1000.0;

/// The original's `iMaxGrassTypesPerTexure` default (`Skyrim.ini`
/// `[Grass]`).
pub const DEFAULT_MAX_GRASS_TYPES: usize = 2;

/// Placement settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrassSettings {
    /// Grid spacing of the candidates (`iMinGrassSize`).
    pub spacing: f32,
    /// Grasses one texture scatters (`iMaxGrassTypesPerTexure`).
    pub max_types_per_texture: usize,
}

impl Default for GrassSettings {
    fn default() -> Self {
        GrassSettings {
            spacing: DEFAULT_MIN_GRASS_SIZE,
            max_types_per_texture: DEFAULT_MAX_GRASS_TYPES,
        }
    }
}

/// A resolved `GRAS`.
#[derive(Debug, Clone, PartialEq)]
pub struct GrassType {
    pub id: GlobalFormId,
    pub edid: String,
    /// Normalised `meshes/...nif`.
    pub model: String,
    pub data: GrassData,
}

/// One placed grass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GrassInstance {
    /// Index into [`GrassCell::types`].
    pub grass: u16,
    /// World position on the ground.
    pub position: [f32; 3],
    /// Rotation about the (leaned) up axis, radians.
    pub yaw: f32,
    /// The up axis: the ground normal with "fit to slope", else +Z.
    pub up: [f32; 3],
    /// Scale per model axis.
    pub scale: [f32; 3],
    /// Tint: the landscape vertex colour times the brightness variation.
    pub color: [f32; 3],
    /// Wave phase, radians.
    pub phase: f32,
}

/// The grass of one cell.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GrassCell {
    pub types: Vec<GrassType>,
    pub instances: Vec<GrassInstance>,
}

/// SplitMix64 finaliser: a well-mixed hash of `x`.
fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// Deterministic uniform draws for one candidate.
struct Draws(u64);

impl Draws {
    /// `texture` and `grass` are the stable keys of the landscape texture
    /// and the grass: two textures scattering one grass draw apart.
    fn new(grid: (i32, i32), point: (usize, usize), texture: u64, grass: u64) -> Draws {
        let mut h = mix(u64::from(grid.0 as u32) << 32 | u64::from(grid.1 as u32));
        h = mix(h ^ ((point.0 as u64) << 32 | point.1 as u64));
        h = mix(h ^ texture);
        h = mix(h ^ grass);
        Draws(h)
    }

    /// The next value in `[0, 1)`.
    fn unit(&mut self) -> f32 {
        self.0 = mix(self.0);
        (self.0 >> 40) as f32 / (1u64 << 24) as f32
    }

    /// The next value in `[-1, 1)`.
    fn signed(&mut self) -> f32 {
        self.unit() * 2.0 - 1.0
    }
}

/// Bilinear sample of an `n`×`n` grid, read through `at(row, col)`, at
/// fractional `(col, row)` (clamped to the grid).
fn bilinear_by(n: usize, col: f32, row: f32, at: impl Fn(usize, usize) -> f32) -> f32 {
    let max = (n - 1) as f32;
    let (c, r) = (col.clamp(0.0, max), row.clamp(0.0, max));
    let (c0, r0) = (
        (c.floor() as usize).min(n - 2),
        (r.floor() as usize).min(n - 2),
    );
    let (fc, fr) = (c - c0 as f32, r - r0 as f32);
    let bottom = at(r0, c0) * (1.0 - fc) + at(r0, c0 + 1) * fc;
    let top = at(r0 + 1, c0) * (1.0 - fc) + at(r0 + 1, c0 + 1) * fc;
    bottom * (1.0 - fr) + top * fr
}

/// [`bilinear_by`] over a slice (`row * n + col`; missing points are 0).
fn bilinear(grid: &[f32], n: usize, col: f32, row: f32) -> f32 {
    bilinear_by(n, col, row, |r, c| {
        grid.get(r * n + c).copied().unwrap_or(0.0)
    })
}

/// Height and unit normal of the landscape at cell-local `(x, y)`.
pub fn ground(heights: &[f32], x: f32, y: f32) -> (f32, [f32; 3]) {
    let max = (LAND_GRID - 1) as f32;
    let (col, row) = (
        (x / VERTEX_SPACING).clamp(0.0, max),
        (y / VERTEX_SPACING).clamp(0.0, max),
    );
    let z = bilinear(heights, LAND_GRID, col, row);
    // Central differences over one vertex spacing, one-sided at the cell's
    // edges.
    let (c0, c1) = ((col - 0.5).max(0.0), (col + 0.5).min(max));
    let (r0, r1) = ((row - 0.5).max(0.0), (row + 0.5).min(max));
    let dx = (bilinear(heights, LAND_GRID, c1, row) - bilinear(heights, LAND_GRID, c0, row))
        / ((c1 - c0) * VERTEX_SPACING);
    let dy = (bilinear(heights, LAND_GRID, col, r1) - bilinear(heights, LAND_GRID, col, r0))
        / ((r1 - r0) * VERTEX_SPACING);
    let len = (dx * dx + dy * dy + 1.0).sqrt();
    (z, [-dx / len, -dy / len, 1.0 / len])
}

/// Slope of a ground normal, degrees from flat.
pub fn slope_degrees(n: [f32; 3]) -> f32 {
    n[2].clamp(-1.0, 1.0).acos().to_degrees()
}

/// Whether ground at `z` satisfies a grass's water rule against the water
/// plane at `water` (xEdit's "Units From Water Type" 0..=7). Without
/// water, only the "above" and "either ... at least" rules hold.
pub fn water_ok(d: &GrassData, z: f32, water: Option<f32>) -> bool {
    let units = f32::from(d.units_from_water);
    let Some(w) = water else {
        return matches!(d.water_type, 0 | 4) || units == 0.0 && d.water_type != 2;
    };
    let above = z - w;
    match d.water_type {
        0 => above >= units,
        1 => above >= 0.0 && above <= units,
        2 => -above >= units,
        3 => above <= 0.0 && -above <= units,
        4 => above.abs() >= units,
        5 => above.abs() <= units,
        6 => above <= units,
        7 => -above <= units,
        _ => true,
    }
}

/// Weight of each texture of a quadrant at the alpha grid point
/// `(col, row)` (fractional): index 0 the base, then the layers in order;
/// later layers cover earlier ones by their opacity.
fn texture_weights(layers: &[TextureLayer], col: f32, row: f32, out: &mut Vec<f32>) {
    out.clear();
    out.push(1.0);
    for l in layers {
        let a = bilinear(&l.opacity, QUAD_GRID, col, row).clamp(0.0, 1.0);
        for w in out.iter_mut() {
            *w *= 1.0 - a;
        }
        out.push(a);
    }
}

/// Places the grass of the landscape `land` of grid cell `grid`.
/// `grasses` lists the grass of a landscape texture (`LTEX`); `water` is
/// the cell's water height, if any.
pub fn place_grass(
    land: &Landscape,
    grid: (i32, i32),
    water: Option<f32>,
    settings: &GrassSettings,
    mut grasses: impl FnMut(GlobalFormId) -> Vec<GrassType>,
    key: impl Fn(GlobalFormId) -> u64,
) -> GrassCell {
    let mut out = GrassCell::default();
    let Some(heights) = land.heights.as_deref() else {
        return out;
    };
    if heights.len() < LAND_GRID * LAND_GRID || settings.spacing <= 0.0 {
        return out;
    }
    // Per quadrant, per texture (base first): indices into `out.types`.
    let mut known: Vec<(GlobalFormId, Vec<u16>)> = Vec::new();
    let mut lookup = |ltex: Option<GlobalFormId>, types: &mut Vec<GrassType>| -> Vec<u16> {
        let Some(ltex) = ltex else {
            return Vec::new();
        };
        if let Some((_, v)) = known.iter().find(|(id, _)| *id == ltex) {
            return v.clone();
        }
        let mut idx = Vec::new();
        for g in grasses(ltex)
            .into_iter()
            .take(settings.max_types_per_texture)
        {
            let i = match types.iter().position(|t| t.id == g.id) {
                Some(i) => i,
                None => {
                    types.push(g);
                    types.len() - 1
                }
            };
            idx.push(i as u16);
        }
        known.push((ltex, idx.clone()));
        idx
    };
    let quads: Vec<Vec<(u64, Vec<u16>)>> = land
        .quadrants
        .iter()
        .map(|q| {
            std::iter::once(q.base.ltex)
                .chain(q.layers.iter().map(|l| l.texture.ltex))
                .map(|t| (t.map_or(0, &key), lookup(t, &mut out.types)))
                .collect()
        })
        .collect();
    if quads.iter().flatten().all(|(_, t)| t.is_empty()) {
        return out;
    }
    let keys: Vec<u64> = out.types.iter().map(|t| key(t.id)).collect();
    // Vertex colours, when the landscape has the whole grid of them.
    let colors = land
        .colors
        .as_deref()
        .filter(|c| c.len() >= LAND_GRID * LAND_GRID);
    let origin = [grid.0 as f32 * CELL_SIZE, grid.1 as f32 * CELL_SIZE];
    let n = (CELL_SIZE / settings.spacing).floor().max(1.0) as usize;
    let step = CELL_SIZE / n as f32;
    let mut weights = Vec::new();
    let half = CELL_SIZE / 2.0;
    for row in 0..n {
        for col in 0..n {
            let (x, y) = ((col as f32 + 0.5) * step, (row as f32 + 0.5) * step);
            let q = usize::from(y >= half) * 2 + usize::from(x >= half);
            let quad = &land.quadrants[q];
            if quad.hidden {
                continue;
            }
            let (qx, qy) = (
                (x - if x >= half { half } else { 0.0 }) / VERTEX_SPACING,
                (y - if y >= half { half } else { 0.0 }) / VERTEX_SPACING,
            );
            texture_weights(&quad.layers, qx, qy, &mut weights);
            for (tex, (texture, types)) in quads[q].iter().enumerate() {
                let weight = weights[tex];
                if weight <= 0.0 {
                    continue;
                }
                for &t in types {
                    let g = &out.types[usize::from(t)];
                    let d = g.data;
                    let mut r = Draws::new(grid, (col, row), *texture, keys[usize::from(t)]);
                    if r.unit() >= f32::from(d.density) / 100.0 * weight {
                        continue;
                    }
                    let px = x + r.signed() * d.position_range;
                    let py = y + r.signed() * d.position_range;
                    // Jitter past the cell is dropped: clamping would pile
                    // grass up on the border.
                    if !(0.0..=CELL_SIZE).contains(&px) || !(0.0..=CELL_SIZE).contains(&py) {
                        continue;
                    }
                    let (z, normal) = ground(heights, px, py);
                    let slope = slope_degrees(normal);
                    if slope < f32::from(d.min_slope) || slope > f32::from(d.max_slope) {
                        continue;
                    }
                    if !water_ok(&d, z, water) {
                        continue;
                    }
                    let s = (1.0 + r.signed() * d.height_range).max(0.05);
                    let scale = if d.uniform_scaling() {
                        [s; 3]
                    } else {
                        [1.0, 1.0, s]
                    };
                    let yaw = r.unit() * std::f32::consts::TAU;
                    let bright = 1.0 - r.unit() * d.color_range.clamp(0.0, 1.0);
                    let tint = colors.map_or([1.0; 3], |c| {
                        let (col, row) = (px / VERTEX_SPACING, py / VERTEX_SPACING);
                        [0, 1, 2].map(|i| {
                            bilinear_by(LAND_GRID, col, row, |r, k| {
                                f32::from(c[r * LAND_GRID + k][i]) / 255.0
                            })
                        })
                    });
                    out.instances.push(GrassInstance {
                        grass: t,
                        position: [origin[0] + px, origin[1] + py, z],
                        yaw,
                        up: if d.fit_to_slope() {
                            normal
                        } else {
                            [0.0, 0.0, 1.0]
                        },
                        scale,
                        color: tint.map(|c| c * bright),
                        phase: r.unit() * std::f32::consts::TAU,
                    });
                }
            }
        }
    }
    out
}

impl World<'_> {
    /// The grass an `LTEX` scatters (`GNAM`), resolved, in order; empty
    /// when it has none or a record is missing.
    pub fn land_grasses(&self, ltex: GlobalFormId) -> Vec<GrassType> {
        let ids = self.with_record(ltex, |info, body| {
            if info.signature.0 != *b"LTEX" {
                return Vec::new();
            }
            let Ok(l) = Ltex::decode(body, false) else {
                return Vec::new();
            };
            l.grasses
                .iter()
                .filter(|r| !r.is_null())
                .filter_map(|r| self.order.resolve(info.plugin, r.raw()).ok())
                .collect()
        });
        let Some(Ok(ids)) = ids else {
            return Vec::new();
        };
        ids.into_iter()
            .filter_map(|id| self.grass_type(id))
            .collect()
    }

    /// A resolved `GRAS`; `None` without a model or `DATA`.
    pub fn grass_type(&self, id: GlobalFormId) -> Option<GrassType> {
        let (edid, model, data) = self
            .with_record(id, |info, body| {
                if info.signature.0 != *b"GRAS" {
                    return None;
                }
                let g = Gras::decode(body, false).ok()?;
                Some((
                    g.edid.to_string(),
                    g.model.as_deref().map(normalize_model_path),
                    g.data,
                ))
            })?
            .ok()??;
        Some(GrassType {
            id,
            edid,
            model: model.filter(|m| m != "meshes/")?,
            data: data?,
        })
    }

    /// Places the grass of an exterior cell's landscape (see
    /// [`place_grass`]). Runs on any thread.
    pub fn cell_grass(
        &self,
        land: &Landscape,
        grid: (i32, i32),
        water: Option<f32>,
        settings: &GrassSettings,
    ) -> GrassCell {
        place_grass(
            land,
            grid,
            water,
            settings,
            |ltex| self.land_grasses(ltex),
            |id| self.stable_key(id),
        )
    }

    /// A key for form `id` that does not change when its plugin moves in
    /// the load order: a hash of the plugin's name and the local id.
    pub fn stable_key(&self, id: GlobalFormId) -> u64 {
        let name = self
            .order
            .get(id.plugin_index() as usize)
            .map_or("", |p| p.name.as_str());
        // FNV-1a over the lowercase name, then the local id mixed in.
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in name.bytes() {
            h = (h ^ u64::from(b.to_ascii_lowercase())).wrapping_mul(0x0100_0000_01b3);
        }
        mix(h ^ u64::from(id.local_id()))
    }

    /// Whether worldspace `world` has the "No Grass" flag (`WRLD` `DATA`).
    pub fn worldspace_no_grass(&self, world: GlobalFormId) -> bool {
        self.with_record(world, |info, body| {
            info.signature.0 == *b"WRLD"
                && Wrld::decode(body, false)
                    .is_ok_and(|w| w.flags.unwrap_or(0) & WRLD_NO_GRASS != 0)
        })
        .and_then(|r| r.ok())
        .unwrap_or(false)
    }
}

#[cfg(test)]
#[path = "grass_tests.rs"]
mod tests;
