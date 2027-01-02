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
    /// Second UV set; empty when absent.
    pub uvs2: Vec<[f32; 2]>,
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

/// The particle system types, which derive from `NiGeometry`.
fn is_particle_system_type(type_name: &str) -> bool {
    matches!(
        type_name,
        "NiParticleSystem" | "BSStripParticleSystem" | "NiMeshParticleSystem"
    )
}

impl Nif {
    /// The geometry blocks of the file, each once: in the order the
    /// traversal first reaches them, then the unreachable ones in block
    /// order. Geometry is what derives from `NiGeometry` in the
    /// Gamebryo hierarchy: the shapes of [`Nif::meshes`] and the particle
    /// systems (`NiParticleSystem`, `BSStripParticleSystem`,
    /// `NiMeshParticleSystem`), which [`Nif::meshes`] does not draw.
    ///
    /// A block's place in this list is its "3D index", by which alternate
    /// textures (`MODS`) name a shape next to its name. Particle systems
    /// count: `campfire01landburning.nif` has three before its
    /// `L1_RocksBottomLogsLand:5`, the 8th geometry and 5th shape, and the
    /// campfires' `MODS` give that shape 3D index 7.
    pub fn shape_blocks(&self) -> Vec<u32> {
        let is_geometry = |i: u32, b: &Block| {
            matches!(b, Block::TriShape(_) | Block::Geometry(_))
                || self.type_name(i).is_some_and(is_particle_system_type)
        };
        let mut seen = vec![false; self.blocks().len()];
        let mut out = Vec::new();
        for v in self.walk() {
            if is_geometry(v.index, v.block)
                && seen
                    .get_mut(v.index as usize)
                    .is_some_and(|s| !std::mem::replace(s, true))
            {
                out.push(v.index);
            }
        }
        for (i, b) in (0u32..).zip(self.blocks()) {
            if is_geometry(i, b) && !seen[i as usize] {
                out.push(i);
            }
        }
        out
    }

    /// Geometry of every shape (`BSTriShape` family and legacy
    /// `NiTriShape`/`NiTriStrips`/`BSLODTriShape`): one item per path from
    /// a root (in traversal order), then one per unreachable shape.
    ///
    /// Each shape decodes independently, so one bad shape yields an `Err`
    /// (with its block index) without losing the others.
    pub fn meshes(&self) -> impl Iterator<Item = Result<Mesh>> + '_ {
        let is_shape = |b: &Block| matches!(b, Block::TriShape(_) | Block::Geometry(_));
        let mut reached = vec![false; self.blocks().len()];
        let mut instances: Vec<(u32, Transform)> = Vec::new();
        for v in self.walk() {
            if is_shape(v.block) {
                instances.push((v.index, v.transform));
                if let Some(r) = reached.get_mut(v.index as usize) {
                    *r = true;
                }
            }
        }
        for (i, b) in self.blocks().iter().enumerate() {
            if is_shape(b) && reached.get(i) == Some(&false) {
                instances.push((i as u32, Transform::IDENTITY));
            }
        }
        instances
            .into_iter()
            .filter_map(|(i, tf)| self.mesh_at(i, tf).transpose())
    }

    /// Geometry of the shape at block `i`; `Ok(None)` if it is not a shape.
    /// The transform is the one along the first path reaching the shape.
    pub fn mesh(&self, i: u32) -> Result<Option<Mesh>> {
        self.mesh_at(i, self.transform_of(i).unwrap_or(Transform::IDENTITY))
    }

    /// Builds the mesh of block `i`, adding block context to errors.
    fn mesh_at(&self, i: u32, transform: Transform) -> Result<Option<Mesh>> {
        let Some(b) = self.block(i) else {
            return Ok(None);
        };
        self.build_mesh(i, b, transform)
            .map_err(|e| NifError::InBlock {
                block: i as usize,
                type_name: self.type_name(i).unwrap_or_default().to_owned(),
                source: Box::new(e),
            })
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
            uvs2: vb.uvs2.clone(),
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
        uvs2: d.uv_sets.get(1).cloned().unwrap_or_default(),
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
