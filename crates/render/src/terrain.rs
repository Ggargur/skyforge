//! Landscape (`LAND`) geometry: one 33×33 vertex grid per exterior cell,
//! split into four 17×17 quadrants that each carry their own textures.
//!
//! # Layout
//!
//! A cell is 4096 units square, vertices sit every 128 units, row 0 is the
//! south edge and column 0 the west edge. Quadrant 0 is south-west, 1
//! south-east, 2 north-west, 3 north-east; neighbouring quadrants (and
//! cells) share their edge vertices, so heights match across seams.
//!
//! # Texture blending
//!
//! Each quadrant has a base texture plus alpha layers in layer order, each
//! with an opacity per vertex. Layers are composited like paint: every
//! layer covers what lies below it by its opacity. The result is turned
//! into one weight per texture and vertex (they sum to 1), interpolated
//! across triangles and used as a weighted sum of the texture samples. At
//! most [`MAX_TEXTURES`] textures (the base and seven layers, the `ATXT`
//! layer range 0..=7) are kept; higher layers are dropped.
//!
//! # Tiling
//!
//! Textures repeat 24 times per cell side (12 per quadrant), the default
//! of the original (`fLandTextureTilingMult` 3 × 8 repeats per cell, as
//! documented by the xLODGen author). `u` grows east and `v` grows south,
//! so a texture's top edge faces north.
//!
//! TODO(unverified): that orientation is a guess; no public source settles
//! it (the repeat count and the SW/SE/NW/NE quadrant order are sourced).
//! Terrain LOD (#25) must use the same convention.
//!
//! # Hidden quadrants
//!
//! A cell can hide quadrants of its land (`XCLC` land flags): walled
//! cities hide the land their ground meshes replace. A hidden quadrant is
//! still built (the collision reads the whole height grid back) but is
//! flagged [`TerrainQuad::hidden`]: it is not drawn and binds no texture.

use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3};

use crate::mesh::Aabb;

/// Game units per cell side.
pub const CELL_SIZE: f32 = 4096.0;
/// Vertices per cell side.
pub const CELL_GRID: usize = 33;
/// Vertices per quadrant side.
pub const QUAD_GRID: usize = 17;
/// Units between neighbouring vertices.
pub const VERTEX_SPACING: f32 = CELL_SIZE / 32.0;
/// Texture repeats per cell side.
pub const TILES_PER_CELL: f32 = 24.0;
/// Textures blended per quadrant (base + seven layers).
pub const MAX_TEXTURES: usize = 8;

/// A landscape texture: diffuse plus optional normal map (VFS paths).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TerrainTexture {
    pub diffuse: String,
    pub normal: Option<String>,
}

/// An alpha layer: a texture and its opacity at the quadrant's 17×17
/// points (`row * 17 + col`).
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainLayer {
    pub texture: TerrainTexture,
    pub opacity: Vec<f32>,
}

/// Textures of one quadrant; `layers` in draw order (lowest first).
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainQuadInput {
    pub base: TerrainTexture,
    pub layers: Vec<TerrainLayer>,
    /// The cell hides this quadrant: not drawn, not solid.
    pub hidden: bool,
}

/// Everything needed to build one cell's landscape.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainInput {
    /// World position of the cell's south-west corner (grid × 4096).
    pub origin: Vec2,
    /// Absolute heights, `row * 33 + col`.
    pub heights: Vec<f32>,
    /// `VNML` normals per vertex; computed from the heights when absent.
    pub normals: Option<Vec<[i8; 3]>>,
    /// `VCLR` colours per vertex; white when absent.
    pub colors: Option<Vec<[u8; 3]>>,
    pub quadrants: [TerrainQuadInput; 4],
}

/// One landscape vertex as uploaded to the GPU (80 bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct TerrainVertex {
    /// World space.
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    /// Vertex colour (gamma-encoded) in `rgb`, `a` = 1.
    pub color: [f32; 4],
    /// Blend weights of textures 0..4 and 4..8.
    pub weights: [[f32; 4]; 2],
}

impl TerrainVertex {
    pub const ATTRIBUTES: [wgpu::VertexAttribute; 6] = wgpu::vertex_attr_array![
        0 => Float32x3,
        1 => Float32x3,
        2 => Float32x2,
        3 => Float32x4,
        4 => Float32x4,
        5 => Float32x4,
    ];

    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: size_of::<TerrainVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

/// One quadrant ready for upload: 17×17 vertices (row-major from the
/// south-west) indexed by [`quad_indices`], and up to [`MAX_TEXTURES`]
/// textures matching the weight slots.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainQuad {
    pub vertices: Vec<TerrainVertex>,
    pub textures: Vec<TerrainTexture>,
    pub bounds: Aabb,
    /// The cell hides this quadrant: it is not drawn (nor solid).
    pub hidden: bool,
}

/// A cell's four quadrants.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TerrainMesh {
    pub quads: Vec<TerrainQuad>,
}

impl TerrainMesh {
    /// Every texture path the drawn quadrants bind (deduplicated).
    pub fn texture_paths(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .quads
            .iter()
            .filter(|q| !q.hidden)
            .flat_map(|q| q.textures.iter())
            .flat_map(|t| std::iter::once(t.diffuse.clone()).chain(t.normal.clone()))
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

/// Triangle list for a 17×17 quadrant grid: two counter-clockwise (seen
/// from above) triangles per square, split along the south-west to
/// north-east diagonal.
pub fn quad_indices() -> Vec<u16> {
    let n = QUAD_GRID as u16;
    let mut out = Vec::with_capacity(16 * 16 * 6);
    for r in 0..n - 1 {
        for c in 0..n - 1 {
            let sw = r * n + c;
            let se = sw + 1;
            let nw = sw + n;
            let ne = nw + 1;
            out.extend([sw, se, ne, sw, ne, nw]);
        }
    }
    out
}

/// Per-texture weights from layer opacities composited bottom to top:
/// each layer covers everything below it by its opacity. Weights sum to 1.
pub fn layer_weights(opacities: &[f32]) -> [f32; MAX_TEXTURES] {
    let mut w = [0.0f32; MAX_TEXTURES];
    w[0] = 1.0;
    for (i, &a) in opacities.iter().take(MAX_TEXTURES - 1).enumerate() {
        let a = a.clamp(0.0, 1.0);
        for x in &mut w[..=i] {
            *x *= 1.0 - a;
        }
        w[i + 1] = a;
    }
    w
}

/// First cell-grid row and column of quadrant `q`.
pub fn quadrant_origin(q: usize) -> (usize, usize) {
    ((q / 2) * 16, (q % 2) * 16)
}

fn height_normal(h: &[f32], r: usize, c: usize) -> Vec3 {
    let at = |r: usize, c: usize| h.get(r * CELL_GRID + c).copied().unwrap_or(0.0);
    let (r0, r1) = (r.saturating_sub(1), (r + 1).min(CELL_GRID - 1));
    let (c0, c1) = (c.saturating_sub(1), (c + 1).min(CELL_GRID - 1));
    let dx = (at(r, c1) - at(r, c0)) / ((c1 - c0) as f32 * VERTEX_SPACING);
    let dy = (at(r1, c) - at(r0, c)) / ((r1 - r0) as f32 * VERTEX_SPACING);
    Vec3::new(-dx, -dy, 1.0).normalize()
}

/// Builds the four quadrants of a cell.
pub fn build_terrain(input: &TerrainInput) -> TerrainMesh {
    let step = TILES_PER_CELL / 32.0;
    let quads = (0..4)
        .map(|q| {
            let (r0, c0) = quadrant_origin(q);
            let quad = &input.quadrants[q];
            let layers: Vec<&TerrainLayer> = quad.layers.iter().take(MAX_TEXTURES - 1).collect();
            let mut vertices = Vec::with_capacity(QUAD_GRID * QUAD_GRID);
            for qr in 0..QUAD_GRID {
                for qc in 0..QUAD_GRID {
                    let (r, c) = (r0 + qr, c0 + qc);
                    let i = r * CELL_GRID + c;
                    let z = input.heights.get(i).copied().unwrap_or(0.0);
                    let position = [
                        input.origin.x + c as f32 * VERTEX_SPACING,
                        input.origin.y + r as f32 * VERTEX_SPACING,
                        z,
                    ];
                    let normal = input
                        .normals
                        .as_ref()
                        .and_then(|n| n.get(i))
                        .map(|n| Vec3::new(f32::from(n[0]), f32::from(n[1]), f32::from(n[2])))
                        .and_then(|n| n.try_normalize())
                        .unwrap_or_else(|| height_normal(&input.heights, r, c));
                    let color =
                        input
                            .colors
                            .as_ref()
                            .and_then(|cs| cs.get(i))
                            .map_or([1.0; 4], |c| {
                                [
                                    f32::from(c[0]) / 255.0,
                                    f32::from(c[1]) / 255.0,
                                    f32::from(c[2]) / 255.0,
                                    1.0,
                                ]
                            });
                    let qi = qr * QUAD_GRID + qc;
                    let opacities: Vec<f32> = layers
                        .iter()
                        .map(|l| l.opacity.get(qi).copied().unwrap_or(0.0))
                        .collect();
                    let w = layer_weights(&opacities);
                    vertices.push(TerrainVertex {
                        position,
                        normal: normal.to_array(),
                        uv: [c as f32 * step, (32 - r) as f32 * step],
                        color,
                        weights: [[w[0], w[1], w[2], w[3]], [w[4], w[5], w[6], w[7]]],
                    });
                }
            }
            let bounds = Aabb::from_points(vertices.iter().map(|v| Vec3::from(v.position)))
                .unwrap_or(Aabb {
                    min: Vec3::ZERO,
                    max: Vec3::ZERO,
                });
            let mut textures = vec![quad.base.clone()];
            textures.extend(layers.iter().map(|l| l.texture.clone()));
            TerrainQuad {
                vertices,
                textures,
                bounds,
                hidden: quad.hidden,
            }
        })
        .collect();
    TerrainMesh { quads }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tex(name: &str) -> TerrainTexture {
        TerrainTexture {
            diffuse: format!("textures/landscape/{name}.dds"),
            normal: Some(format!("textures/landscape/{name}_n.dds")),
        }
    }

    fn flat_input(z: f32) -> TerrainInput {
        TerrainInput {
            origin: Vec2::new(4096.0, -8192.0),
            heights: vec![z; CELL_GRID * CELL_GRID],
            normals: None,
            colors: None,
            quadrants: std::array::from_fn(|_| TerrainQuadInput {
                base: tex("dirt02"),
                layers: Vec::new(),
                hidden: false,
            }),
        }
    }

    /// A hidden quadrant keeps its vertices (the collision reads the
    /// heights back) but is flagged, and binds no texture.
    #[test]
    fn hidden_quadrants_are_flagged_and_bind_no_texture() {
        let mut input = flat_input(7.0);
        input.quadrants[0].base = tex("snow01");
        input.quadrants[0].hidden = true;
        input.quadrants[3].hidden = true;
        let m = build_terrain(&input);
        assert_eq!(m.quads.len(), 4);
        let hidden: Vec<bool> = m.quads.iter().map(|q| q.hidden).collect();
        assert_eq!(hidden, [true, false, false, true]);
        assert_eq!(m.quads[0].vertices.len(), QUAD_GRID * QUAD_GRID);
        assert_eq!(m.quads[0].vertices[0].position[2], 7.0);
        assert_eq!(
            m.texture_paths(),
            [
                "textures/landscape/dirt02.dds",
                "textures/landscape/dirt02_n.dds"
            ]
        );
    }

    #[test]
    fn vertex_layout_matches_its_size() {
        assert_eq!(size_of::<TerrainVertex>(), 80);
        let last = TerrainVertex::ATTRIBUTES[5];
        assert_eq!(last.offset + 16, 80);
    }

    #[test]
    fn indices_cover_the_quadrant_counter_clockwise_from_above() {
        let idx = quad_indices();
        assert_eq!(idx.len(), 16 * 16 * 6);
        assert!(idx.iter().all(|&i| usize::from(i) < QUAD_GRID * QUAD_GRID));
        let m = build_terrain(&flat_input(0.0));
        let v = &m.quads[0].vertices;
        for t in idx.chunks(3) {
            let p = |i: u16| Vec3::from(v[usize::from(i)].position);
            let n = (p(t[1]) - p(t[0])).cross(p(t[2]) - p(t[0]));
            assert!(n.z > 0.0, "triangle {t:?} faces down");
        }
    }

    #[test]
    fn quadrants_share_edges_and_place_vertices_in_world_space() {
        let mut input = flat_input(0.0);
        for (i, h) in input.heights.iter_mut().enumerate() {
            *h = i as f32;
        }
        let m = build_terrain(&input);
        assert_eq!(m.quads.len(), 4);
        let v = |q: usize, r: usize, c: usize| m.quads[q].vertices[r * QUAD_GRID + c];
        // South-west corner of the cell.
        assert_eq!(v(0, 0, 0).position, [4096.0, -8192.0, 0.0]);
        // North-east corner: row 32, col 32.
        assert_eq!(
            v(3, 16, 16).position,
            [4096.0 + 4096.0, -8192.0 + 4096.0, 1088.0]
        );
        // Quadrant 0's east edge is quadrant 1's west edge.
        for r in 0..QUAD_GRID {
            assert_eq!(v(0, r, 16).position, v(1, r, 0).position);
            assert_eq!(v(0, 16, r).position, v(2, 0, r).position);
        }
        // SE quadrant starts at column 16 of the cell.
        assert_eq!(v(1, 0, 0).position[2], 16.0);
        // NW quadrant starts at row 16.
        assert_eq!(v(2, 0, 0).position[2], (16 * 33) as f32);
    }

    #[test]
    fn uvs_tile_24_times_per_cell_and_match_across_quadrants() {
        let m = build_terrain(&flat_input(0.0));
        let v = |q: usize, r: usize, c: usize| m.quads[q].vertices[r * QUAD_GRID + c].uv;
        assert_eq!(v(0, 0, 0), [0.0, 24.0]);
        assert_eq!(v(0, 0, 16), [12.0, 24.0]);
        assert_eq!(v(3, 16, 16), [24.0, 0.0]);
        assert_eq!(v(0, 0, 16), v(1, 0, 0));
        // Whole repeats per cell: edges line up with the neighbour cells.
        assert_eq!(TILES_PER_CELL.fract(), 0.0);
    }

    #[test]
    fn layers_composite_bottom_to_top() {
        assert_eq!(layer_weights(&[]), [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
        let w = layer_weights(&[0.5, 0.5]);
        assert_eq!(&w[..3], &[0.25, 0.25, 0.5]);
        // A fully opaque top layer hides everything below.
        let w = layer_weights(&[0.3, 1.0]);
        assert_eq!(&w[..3], &[0.0, 0.0, 1.0]);
        // Opacities are clamped; weights always sum to one.
        for ops in [[0.2, 0.7, 2.0], [-1.0, 0.4, 0.9]] {
            let s: f32 = layer_weights(&ops).iter().sum();
            assert!((s - 1.0).abs() < 1e-6);
        }
        // Layers beyond the eighth texture are dropped.
        let w = layer_weights(&[1.0; 10]);
        assert_eq!(w[7], 1.0);
    }

    #[test]
    fn quadrant_textures_and_weights_follow_its_layers() {
        let mut input = flat_input(0.0);
        let mut opacity = vec![0.0; QUAD_GRID * QUAD_GRID];
        opacity[QUAD_GRID + 2] = 0.75;
        input.quadrants[3].layers.push(TerrainLayer {
            texture: tex("snow01"),
            opacity,
        });
        let m = build_terrain(&input);
        assert_eq!(m.quads[0].textures, [tex("dirt02")]);
        assert_eq!(m.quads[3].textures, [tex("dirt02"), tex("snow01")]);
        let w = m.quads[3].vertices[QUAD_GRID + 2].weights;
        assert_eq!(w[0][..2], [0.25, 0.75]);
        assert_eq!(m.quads[3].vertices[0].weights[0][..2], [1.0, 0.0]);
        assert_eq!(
            m.texture_paths(),
            [
                "textures/landscape/dirt02.dds",
                "textures/landscape/dirt02_n.dds",
                "textures/landscape/snow01.dds",
                "textures/landscape/snow01_n.dds"
            ]
        );
    }

    #[test]
    fn normals_come_from_vnml_or_the_height_slope() {
        let mut input = flat_input(0.0);
        // Heights rise 128 units per vertex eastwards: a 45° slope.
        for r in 0..CELL_GRID {
            for c in 0..CELL_GRID {
                input.heights[r * CELL_GRID + c] = c as f32 * VERTEX_SPACING;
            }
        }
        let m = build_terrain(&input);
        let n = Vec3::from(m.quads[0].vertices[5].normal);
        assert!((n - Vec3::new(-1.0, 0.0, 1.0).normalize()).length() < 1e-5);
        input.normals = Some(vec![[0, 0, 127]; CELL_GRID * CELL_GRID]);
        input.colors = Some(vec![[255, 0, 51]; CELL_GRID * CELL_GRID]);
        let m = build_terrain(&input);
        assert_eq!(m.quads[2].vertices[7].normal, [0.0, 0.0, 1.0]);
        assert_eq!(m.quads[2].vertices[7].color, [1.0, 0.0, 0.2, 1.0]);
    }
}
