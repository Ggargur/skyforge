//! NIF geometry → interleaved GPU vertex and index buffers.
//!
//! Tangent space: the vectors Bethesda stores as "tangent" and "bitangent"
//! are swapped relative to the usual convention. Measured over vanilla
//! meshes, the stored *bitangent* follows `dP/du` and the stored *tangent*
//! follows `dP/dv` (see `tests/it/real_data.rs`). The packed [`Vertex::tangent`]
//! is always `dP/du` with `w = ±1` such that `cross(N, T) * w` points along
//! `dP/dv`, so the shader rebuilds the frame from three values.

use bytemuck::{Pod, Zeroable};
use glam::{Mat3, Mat4, Vec3};
use sky_nif::{Mesh, Transform};

use crate::error::{RenderError, Result};

/// One interleaved vertex as uploaded to the GPU (52 bytes).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// `xyz`: unit `dP/du`; `w`: bitangent sign (±1).
    pub tangent: [f32; 4],
    pub uv: [f32; 2],
    /// RGBA, white when the mesh has no vertex colours.
    pub color: [u8; 4],
}

impl Vertex {
    /// Vertex attributes in shader location order 0..=4.
    pub const ATTRIBUTES: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
        0 => Float32x3,
        1 => Float32x3,
        2 => Float32x4,
        3 => Float32x2,
        4 => Unorm8x4,
    ];

    /// Vertex buffer layout (per-vertex step).
    pub fn layout() -> wgpu::VertexBufferLayout<'static> {
        wgpu::VertexBufferLayout {
            array_stride: size_of::<Vertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &Self::ATTRIBUTES,
        }
    }
}

/// Index data in the narrowest format that can address every vertex.
#[derive(Debug, Clone, PartialEq)]
pub enum Indices {
    U16(Vec<u16>),
    U32(Vec<u32>),
}

impl Indices {
    /// Picks `u16` when every vertex fits in 16 bits, `u32` otherwise.
    pub fn new(indices: impl IntoIterator<Item = u32>, vertex_count: usize) -> Indices {
        if vertex_count <= usize::from(u16::MAX) + 1 {
            Indices::U16(
                indices
                    .into_iter()
                    .map(|i| u16::try_from(i).unwrap_or(u16::MAX))
                    .collect(),
            )
        } else {
            Indices::U32(indices.into_iter().collect())
        }
    }

    pub fn format(&self) -> wgpu::IndexFormat {
        match self {
            Indices::U16(_) => wgpu::IndexFormat::Uint16,
            Indices::U32(_) => wgpu::IndexFormat::Uint32,
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Indices::U16(v) => v.len(),
            Indices::U32(v) => v.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Raw bytes, zero-padded to a multiple of 4 (`COPY_BUFFER_ALIGNMENT`).
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out: Vec<u8> = match self {
            Indices::U16(v) => bytemuck::cast_slice(v).to_vec(),
            Indices::U32(v) => bytemuck::cast_slice(v).to_vec(),
        };
        out.resize(out.len().next_multiple_of(4), 0);
        out
    }
}

/// Axis-aligned bounding box.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb {
    /// Box around `points`; `None` when empty.
    pub fn from_points(points: impl IntoIterator<Item = Vec3>) -> Option<Aabb> {
        let mut it = points.into_iter();
        let first = it.next()?;
        Some(it.fold(
            Aabb {
                min: first,
                max: first,
            },
            |b, p| Aabb {
                min: b.min.min(p),
                max: b.max.max(p),
            },
        ))
    }

    pub fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }

    pub fn radius(&self) -> f32 {
        (self.max - self.min).length() * 0.5
    }

    /// Smallest box containing this box after `m` (all eight corners).
    pub fn transformed(&self, m: &Mat4) -> Aabb {
        let corners = (0..8).map(|i| {
            let c = Vec3::new(
                if i & 1 == 0 { self.min.x } else { self.max.x },
                if i & 2 == 0 { self.min.y } else { self.max.y },
                if i & 4 == 0 { self.min.z } else { self.max.z },
            );
            m.transform_point3(c)
        });
        Aabb::from_points(corners).unwrap_or(*self)
    }

    pub fn union(&self, o: &Aabb) -> Aabb {
        Aabb {
            min: self.min.min(o.min),
            max: self.max.max(o.max),
        }
    }
}

/// The parameter range `(near, far)` (in units of `dir`'s length, `near`
/// clamped to 0) over which the ray `origin + t * dir` is inside `b`;
/// `None` when it misses the box or the box is behind the origin. A ray
/// starting inside the box gives `near = 0`.
pub fn ray_box(origin: Vec3, dir: Vec3, b: &Aabb) -> Option<(f32, f32)> {
    let mut near = 0.0f32;
    let mut far = f32::INFINITY;
    for axis in 0..3 {
        let (o, d) = (origin[axis], dir[axis]);
        let (lo, hi) = (b.min[axis], b.max[axis]);
        if d.abs() < 1e-12 {
            if o < lo || o > hi {
                return None;
            }
            continue;
        }
        let (t0, t1) = ((lo - o) / d, (hi - o) / d);
        near = near.max(t0.min(t1));
        far = far.min(t0.max(t1));
    }
    (near <= far).then_some((near, far))
}

/// GPU-ready geometry of one shape.
#[derive(Debug, Clone, PartialEq)]
pub struct PackedMesh {
    pub vertices: Vec<Vertex>,
    pub indices: Indices,
    /// Bounds in shape-local space.
    pub bounds: Option<Aabb>,
    /// Shape-local → model-root transform.
    pub transform: Mat4,
}

impl PackedMesh {
    /// Bytes the vertex and index buffers take on the GPU.
    pub fn gpu_bytes(&self) -> u64 {
        (self.vertices.len() * size_of::<Vertex>()) as u64 + self.indices.to_bytes().len() as u64
    }
}

/// Converts a NIF transform (`R * (s * p) + t`, row-major `R`) to a matrix.
pub fn transform_to_mat4(t: &Transform) -> Mat4 {
    let rot = Mat3::from_cols_array_2d(&t.rotation).transpose();
    Mat4::from_translation(Vec3::from(t.translation))
        * Mat4::from_mat3(rot)
        * Mat4::from_scale(Vec3::splat(t.scale))
}

fn check_len(attr: &'static str, len: usize, expected: usize) -> Result<()> {
    if len == 0 || len == expected {
        Ok(())
    } else {
        Err(RenderError::AttributeLength {
            attr,
            len,
            expected,
        })
    }
}

/// Packs a decoded NIF shape into interleaved vertices plus indices.
///
/// Missing normals are rebuilt from the triangles; missing tangents from
/// the UVs; missing UVs become zero and missing colours white. Vertices
/// with non-finite positions (present in a few vanilla effect meshes) are
/// zeroed and every triangle using them is dropped.
pub fn pack_mesh(mesh: &Mesh) -> Result<PackedMesh> {
    let n = mesh.positions.len();
    check_len("normals", mesh.normals.len(), n)?;
    check_len("tangents", mesh.tangents.len(), n)?;
    check_len("bitangents", mesh.bitangents.len(), n)?;
    check_len("uvs", mesh.uvs.len(), n)?;
    check_len("colors", mesh.colors.len(), n)?;
    if !mesh.indices.len().is_multiple_of(3) {
        return Err(RenderError::IndexCount(mesh.indices.len()));
    }
    if let Some(&bad) = mesh.indices.iter().find(|&&i| usize::from(i) >= n) {
        return Err(RenderError::IndexOutOfRange {
            index: u32::from(bad),
            vertices: n,
        });
    }

    let finite: Vec<bool> = mesh
        .positions
        .iter()
        .map(|p| p.iter().all(|x| x.is_finite()))
        .collect();
    let positions: Vec<Vec3> = mesh
        .positions
        .iter()
        .zip(&finite)
        .map(|(&p, &ok)| if ok { Vec3::from(p) } else { Vec3::ZERO })
        .collect();
    let tris: Vec<[usize; 3]> = mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| [usize::from(t[0]), usize::from(t[1]), usize::from(t[2])])
        .filter(|t| t.iter().all(|&i| finite[i]))
        .collect();

    let normals: Vec<Vec3> = if mesh.normals.is_empty() {
        smooth_normals(&positions, &tris)
    } else {
        mesh.normals
            .iter()
            .map(|&v| Vec3::from(v).try_normalize().unwrap_or(Vec3::Z))
            .collect()
    };

    let uvs: Vec<[f32; 2]> = if mesh.uvs.is_empty() {
        vec![[0.0, 0.0]; n]
    } else {
        mesh.uvs
            .iter()
            .map(|&uv| {
                if uv.iter().all(|x| x.is_finite()) {
                    uv
                } else {
                    [0.0; 2]
                }
            })
            .collect()
    };

    // (dP/du, dP/dv) per vertex.
    let frames: Vec<(Vec3, Vec3)> = if !mesh.tangents.is_empty() && !mesh.bitangents.is_empty() {
        mesh.bitangents
            .iter()
            .zip(&mesh.tangents)
            .map(|(&b, &t)| (Vec3::from(b), Vec3::from(t)))
            .collect()
    } else {
        uv_frames(&positions, &uvs, &tris)
    };

    let vertices = (0..n)
        .map(|i| {
            let nrm = normals[i];
            let (du, dv) = frames[i];
            Vertex {
                position: positions[i].to_array(),
                normal: nrm.to_array(),
                tangent: tangent_with_sign(nrm, du, dv),
                uv: uvs[i],
                color: mesh.colors.get(i).copied().unwrap_or([255; 4]),
            }
        })
        .collect();

    Ok(PackedMesh {
        vertices,
        indices: Indices::new(tris.iter().flatten().map(|&i| i as u32), n),
        bounds: Aabb::from_points(
            positions
                .iter()
                .zip(&finite)
                .filter(|&(_, &ok)| ok)
                .map(|(&p, _)| p),
        ),
        transform: transform_to_mat4(&mesh.transform),
    })
}

/// Gram-Schmidt `du` against `n`, with the sign of the frame's handedness.
pub fn tangent_with_sign(n: Vec3, du: Vec3, dv: Vec3) -> [f32; 4] {
    let t = (du - n * n.dot(du))
        .try_normalize()
        .unwrap_or_else(|| n.any_orthonormal_vector());
    let w = if n.cross(t).dot(dv) < 0.0 { -1.0 } else { 1.0 };
    [t.x, t.y, t.z, w]
}

/// Area-weighted vertex normals.
fn smooth_normals(p: &[Vec3], tris: &[[usize; 3]]) -> Vec<Vec3> {
    let mut acc = vec![Vec3::ZERO; p.len()];
    for &[a, b, c] in tris {
        let f = (p[b] - p[a]).cross(p[c] - p[a]);
        for i in [a, b, c] {
            acc[i] += f;
        }
    }
    acc.into_iter()
        .map(|v| v.try_normalize().unwrap_or(Vec3::Z))
        .collect()
}

/// Per-vertex `(dP/du, dP/dv)` accumulated from the triangles.
fn uv_frames(p: &[Vec3], uv: &[[f32; 2]], tris: &[[usize; 3]]) -> Vec<(Vec3, Vec3)> {
    let mut acc = vec![(Vec3::ZERO, Vec3::ZERO); p.len()];
    for &[a, b, c] in tris {
        let e1 = p[b] - p[a];
        let e2 = p[c] - p[a];
        let (du1, dv1) = (uv[b][0] - uv[a][0], uv[b][1] - uv[a][1]);
        let (du2, dv2) = (uv[c][0] - uv[a][0], uv[c][1] - uv[a][1]);
        let det = du1 * dv2 - du2 * dv1;
        if det.abs() < 1e-12 {
            continue;
        }
        let r = 1.0 / det;
        let dpdu = (e1 * dv2 - e2 * dv1) * r;
        let dpdv = (e2 * du1 - e1 * du2) * r;
        for i in [a, b, c] {
            acc[i].0 += dpdu;
            acc[i].1 += dpdv;
        }
    }
    acc
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Right triangle in the XY plane, u along +X, v along +Y.
    fn tri() -> Mesh {
        Mesh {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            indices: vec![0, 1, 2],
            ..Mesh::default()
        }
    }

    fn close(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(&b).all(|(x, y)| (x - y).abs() < 1e-5)
    }

    #[test]
    fn vertex_is_52_bytes() {
        assert_eq!(size_of::<Vertex>(), 52);
        assert_eq!(Vertex::layout().array_stride, 52);
    }

    #[test]
    fn packs_positions_uvs_and_default_colour() {
        let p = pack_mesh(&tri()).unwrap();
        assert_eq!(p.vertices.len(), 3);
        assert_eq!(p.vertices[1].position, [1.0, 0.0, 0.0]);
        assert_eq!(p.vertices[2].uv, [0.0, 1.0]);
        assert_eq!(p.vertices[0].color, [255; 4]);
        assert_eq!(p.indices, Indices::U16(vec![0, 1, 2]));
    }

    #[test]
    fn rebuilds_missing_normals_from_winding() {
        let p = pack_mesh(&tri()).unwrap();
        assert_eq!(p.vertices[0].normal, [0.0, 0.0, 1.0]);
    }

    #[test]
    fn derives_tangents_from_uvs_when_absent() {
        let p = pack_mesh(&tri()).unwrap();
        assert!(close(p.vertices[0].tangent, [1.0, 0.0, 0.0, 1.0]));
    }

    #[test]
    fn mirrored_uvs_flip_handedness() {
        let mut m = tri();
        m.uvs = vec![[0.0, 0.0], [1.0, 0.0], [0.0, -1.0]];
        let p = pack_mesh(&m).unwrap();
        assert!(close(p.vertices[0].tangent, [1.0, 0.0, 0.0, -1.0]));
    }

    #[test]
    fn uses_stored_frame_with_bethesda_naming() {
        // NIF "bitangent" is dP/du, NIF "tangent" is dP/dv.
        let mut m = tri();
        m.normals = vec![[0.0, 0.0, 1.0]; 3];
        m.bitangents = vec![[0.0, 1.0, 0.0]; 3];
        m.tangents = vec![[1.0, 0.0, 0.0]; 3];
        let p = pack_mesh(&m).unwrap();
        // T = +Y, cross(Z, Y) = -X, stored dP/dv = +X -> w = -1
        assert!(close(p.vertices[0].tangent, [0.0, 1.0, 0.0, -1.0]));
    }

    #[test]
    fn tangent_is_orthogonalised_against_normal() {
        let t = tangent_with_sign(Vec3::Z, Vec3::new(1.0, 0.0, 1.0), Vec3::Y);
        assert!(close(t, [1.0, 0.0, 0.0, 1.0]));
    }

    #[test]
    fn keeps_vertex_colours() {
        let mut m = tri();
        m.colors = vec![[1, 2, 3, 4]; 3];
        assert_eq!(pack_mesh(&m).unwrap().vertices[2].color, [1, 2, 3, 4]);
    }

    #[test]
    fn rejects_mismatched_attribute_length() {
        let mut m = tri();
        m.normals = vec![[0.0, 0.0, 1.0]];
        assert!(matches!(
            pack_mesh(&m),
            Err(RenderError::AttributeLength {
                attr: "normals",
                ..
            })
        ));
    }

    #[test]
    fn rejects_out_of_range_index() {
        let mut m = tri();
        m.indices = vec![0, 1, 3];
        assert!(matches!(
            pack_mesh(&m),
            Err(RenderError::IndexOutOfRange { index: 3, .. })
        ));
    }

    #[test]
    fn non_finite_vertices_are_zeroed_and_their_triangles_dropped() {
        // Some vanilla effect meshes contain NaN positions.
        let mut m = tri();
        m.positions.push([f32::NAN, 0.0, 0.0]);
        m.uvs.push([f32::INFINITY, 0.0]);
        m.indices.extend_from_slice(&[0, 1, 3]);
        let p = pack_mesh(&m).unwrap();
        assert_eq!(p.indices, Indices::U16(vec![0, 1, 2]));
        assert_eq!(p.vertices[3].position, [0.0; 3]);
        assert_eq!(p.vertices[3].uv, [0.0; 2]);
        assert_eq!(p.bounds.unwrap().max, Vec3::new(1.0, 1.0, 0.0));
    }

    #[test]
    fn empty_mesh_packs_to_nothing() {
        let p = pack_mesh(&Mesh::default()).unwrap();
        assert!(p.vertices.is_empty() && p.indices.is_empty());
        assert_eq!(p.bounds, None);
    }

    #[test]
    fn index_width_follows_vertex_count() {
        assert_eq!(
            Indices::new([0, 1, 2], 65536).format(),
            wgpu::IndexFormat::Uint16
        );
        let wide = Indices::new([0, 70000, 2], 70001);
        assert_eq!(wide, Indices::U32(vec![0, 70000, 2]));
    }

    #[test]
    fn index_bytes_are_padded_to_four() {
        assert_eq!(
            Indices::U16(vec![1, 2, 3]).to_bytes(),
            [1, 0, 2, 0, 3, 0, 0, 0]
        );
    }

    #[test]
    fn transform_matches_nif_apply() {
        let t = Transform {
            translation: [10.0, 0.0, 5.0],
            rotation: [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            scale: 2.0,
        };
        let p = [1.0, 2.0, 3.0];
        let want = Vec3::from(t.apply(p));
        let got = transform_to_mat4(&t).transform_point3(Vec3::from(p));
        assert!((want - got).length() < 1e-5, "{want} vs {got}");
    }

    #[test]
    fn gpu_bytes_count_vertices_and_padded_indices() {
        // 3 vertices * 52 + 3 u16 indices padded to 8.
        assert_eq!(pack_mesh(&tri()).unwrap().gpu_bytes(), 156 + 8);
    }

    #[test]
    fn bounds_cover_positions() {
        let b = pack_mesh(&tri()).unwrap().bounds.unwrap();
        assert_eq!(b.min, Vec3::ZERO);
        assert_eq!(b.max, Vec3::new(1.0, 1.0, 0.0));
        let moved = b.transformed(&Mat4::from_translation(Vec3::X));
        assert_eq!(moved.min, Vec3::X);
    }
}
