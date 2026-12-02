//! Renderer-friendly geometry extracted from shape blocks.

use crate::blocks::{
    BSTriShape, NiGeometry, NiSkinInstance, NiSkinPartition, NiTriGeometryData, TriShapeKind,
    VertexBuffer,
};
use crate::error::{NifError, Result};
use crate::math::{Transform, Vec3};
use crate::{Block, Nif, Ref};

/// Decoded geometry of one shape, in the shape's own local space.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Mesh {
    /// Index of the source shape block.
    pub block: u32,
    pub name: Option<String>,
    /// Shape-local → root-space transform (identity for shapes not
    /// reachable from a root). Positions are *not* pre-transformed.
    pub transform: Transform,
    pub positions: Vec<Vec3>,
    /// Empty when the vertex format has no normals.
    pub normals: Vec<Vec3>,
    pub tangents: Vec<Vec3>,
    pub bitangents: Vec<Vec3>,
    /// First UV set; empty when absent.
    pub uvs: Vec<[f32; 2]>,
    /// RGBA vertex colours; empty when absent.
    pub colors: Vec<[u8; 4]>,
    /// Triangle list, three indices per triangle.
    pub indices: Vec<u16>,
    /// Skinning weights / bone indices as stored in the packed vertex
    /// format (bone indices refer to the partition bone palette); empty for
    /// static meshes and legacy geometry.
    pub bone_weights: Vec<[f32; 4]>,
    pub bone_indices: Vec<[u8; 4]>,
    pub skin: Ref,
    pub shader_property: Ref,
    pub alpha_property: Ref,
}

impl Nif {
    /// Geometry of every shape (`BSTriShape` family and legacy
    /// `NiTriShape`/`NiTriStrips`/`BSLODTriShape`) reachable from the roots,
    /// in traversal order, followed by any unreachable shapes.
    pub fn meshes(&self) -> Result<Vec<Mesh>> {
        let mut out = Vec::new();
        let mut done = vec![false; self.blocks().len()];
        for v in self.walk() {
            if let Some(m) = self.build_mesh(v.index, v.block, v.transform)? {
                out.push(m);
                if let Some(d) = done.get_mut(v.index as usize) {
                    *d = true;
                }
            }
        }
        for (i, b) in self.blocks().iter().enumerate() {
            if done.get(i) == Some(&false)
                && let Some(m) = self.build_mesh(i as u32, b, Transform::IDENTITY)?
            {
                out.push(m);
            }
        }
        Ok(out)
    }

    /// Geometry of the shape at block `i`; `Ok(None)` if it is not a shape.
    /// The transform is the one along the first path reaching the shape.
    pub fn mesh(&self, i: u32) -> Result<Option<Mesh>> {
        let Some(b) = self.block(i) else {
            return Ok(None);
        };
        let tf = self.transform_of(i).unwrap_or(Transform::IDENTITY);
        self.build_mesh(i, b, tf)
    }

    fn build_mesh(&self, i: u32, b: &Block, transform: Transform) -> Result<Option<Mesh>> {
        let mut m = match b {
            Block::TriShape(s) => self.tri_shape_mesh(s),
            Block::Geometry(g) => match self.get_ref::<NiTriGeometryData>(g.data) {
                Some(d) => legacy_mesh(g, d),
                None => return Ok(None),
            },
            _ => return Ok(None),
        };
        m.block = i;
        m.transform = transform;
        let nv = m.positions.len();
        if let Some(&bad) = m.indices.iter().find(|&&i| usize::from(i) >= nv) {
            return Err(NifError::Invalid {
                what: "triangle index",
                value: u64::from(bad),
            });
        }
        Ok(Some(m))
    }

    fn tri_shape_mesh(&self, s: &BSTriShape) -> Mesh {
        let (vb, triangles): (&VertexBuffer, Vec<[u16; 3]>) =
            if s.data_size == 0 && s.skin.is_some() {
                // SSE skinned shape: geometry lives in the skin partition.
                let part = self
                    .get_ref::<NiSkinInstance>(s.skin)
                    .and_then(|inst| self.get_ref::<NiSkinPartition>(inst.skin_partition));
                match part {
                    Some(p) => (
                        &p.vertices,
                        p.partitions
                            .iter()
                            .flat_map(|p| p.global_triangles())
                            .collect(),
                    ),
                    None => (&s.vertices, Vec::new()),
                }
            } else {
                (&s.vertices, s.triangles.clone())
            };

        // Dynamic shapes (facegen) keep positions outside the packed format.
        let positions = match &s.kind {
            TriShapeKind::BSDynamicTriShape { vertices } if !vertices.is_empty() => {
                vertices.iter().map(|v| [v[0], v[1], v[2]]).collect()
            }
            _ => vb.positions.clone(),
        };

        Mesh {
            name: s.av.net.name.clone(),
            positions,
            normals: vb.normals.clone(),
            tangents: vb.tangents.clone(),
            bitangents: vb.bitangents.clone(),
            uvs: vb.uvs.clone(),
            colors: vb.colors.clone(),
            indices: triangles.iter().flatten().copied().collect(),
            bone_weights: vb.bone_weights.clone(),
            bone_indices: vb.bone_indices.clone(),
            skin: s.skin,
            shader_property: s.shader_property,
            alpha_property: s.alpha_property,
            ..Mesh::default()
        }
    }
}

fn legacy_mesh(g: &NiGeometry, d: &NiTriGeometryData) -> Mesh {
    let to_u8 = |c: f32| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
    Mesh {
        name: g.av.net.name.clone(),
        positions: d.vertices.clone(),
        normals: d.normals.clone(),
        tangents: d.tangents.clone(),
        bitangents: d.bitangents.clone(),
        uvs: d.uv_sets.first().cloned().unwrap_or_default(),
        colors: d
            .vertex_colors
            .iter()
            .map(|c| [to_u8(c[0]), to_u8(c[1]), to_u8(c[2]), to_u8(c[3])])
            .collect(),
        indices: d.triangles.iter().flatten().copied().collect(),
        skin: g.skin,
        shader_property: g.shader_property,
        alpha_property: g.alpha_property,
        ..Mesh::default()
    }
}
