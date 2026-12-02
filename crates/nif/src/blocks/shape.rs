//! `BSTriShape` and its subclasses (SSE layout).

use super::Ctx;
use super::object::AvObject;
use super::vertex::{self, VertexBuffer, VertexDesc};
use crate::error::{NifError, Result};
use crate::math::Vec3;
use crate::reader::{Reader, Ref};

/// Bounding sphere in the shape's local space.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BoundingSphere {
    pub center: Vec3,
    pub radius: f32,
}

/// One `BSGeometrySegmentData` entry of a `BSSubIndexTriShape` (SSE).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SegmentData {
    pub flags: u8,
    pub index: u32,
    pub num_triangles: u32,
}

/// Which `BSTriShape` subclass a shape is, with its extra fields.
#[derive(Debug, Clone, PartialEq)]
pub enum TriShapeKind {
    BSTriShape,
    /// Facegen heads: positions are replaced by `vertices` at runtime.
    BSDynamicTriShape {
        vertices: Vec<[f32; 4]>,
    },
    BSMeshLODTriShape {
        lod_sizes: [u32; 3],
    },
    BSSubIndexTriShape {
        segments: Vec<SegmentData>,
    },
}

/// A triangle mesh with an inline packed vertex buffer.
#[derive(Debug, Clone, PartialEq)]
pub struct BSTriShape {
    pub kind: TriShapeKind,
    pub av: AvObject,
    pub bound: BoundingSphere,
    pub skin: Ref,
    pub shader_property: Ref,
    pub alpha_property: Ref,
    pub vertex_desc: VertexDesc,
    /// Triangle count as declared (also valid when the data lives in a skin partition).
    pub num_triangles: u32,
    /// Vertex count as declared.
    pub num_vertices: u16,
    /// Size of the inline vertex + triangle data; `0` for SSE skinned shapes,
    /// whose geometry lives in the `NiSkinPartition`.
    pub data_size: u32,
    pub vertices: VertexBuffer,
    pub triangles: Vec<[u16; 3]>,
    /// Raw particle data (SSE `Particle Data Size` > 0), rarely used.
    pub particle_data: Vec<u8>,
}

impl BSTriShape {
    /// The shape's name.
    pub fn name(&self) -> Option<&str> {
        self.av.name()
    }
}

pub(crate) fn kind_for(t: &str) -> Option<&'static str> {
    const NAMES: &[&str] = &[
        "BSTriShape",
        "BSDynamicTriShape",
        "BSMeshLODTriShape",
        "BSSubIndexTriShape",
    ];
    NAMES.iter().copied().find(|n| *n == t)
}

pub(crate) fn read_triangles(r: &mut Reader, n: usize) -> Result<Vec<[u16; 3]>> {
    let n = r.count(n as u32, 6, "triangles")?;
    (0..n)
        .map(|_| Ok([r.u16("triangle")?, r.u16("triangle")?, r.u16("triangle")?]))
        .collect()
}

pub(crate) fn parse(kind: &'static str, r: &mut Reader, ctx: &Ctx) -> Result<BSTriShape> {
    let av = AvObject::parse(r, ctx)?;
    let bound = BoundingSphere {
        center: r.vec3("bound center")?,
        radius: r.f32("bound radius")?,
    };
    let skin = r.block_ref("skin")?;
    let shader_property = r.block_ref("shader property")?;
    let alpha_property = r.block_ref("alpha property")?;
    let vertex_desc = VertexDesc(r.u64("vertex desc")?);
    let num_triangles = if ctx.bs_version >= 130 {
        r.u32("num triangles")?
    } else {
        u32::from(r.u16("num triangles")?)
    };
    let num_vertices = r.u16("num vertices")?;
    let data_size = r.u32("data size")?;

    let (vertices, triangles) = if data_size > 0 {
        let nv = usize::from(num_vertices);
        let nt = num_triangles as usize;
        let stride = vertex_desc.vertex_size();
        let expected = stride * nv + 6 * nt;
        if expected != data_size as usize {
            return Err(NifError::Invalid {
                what: "BSTriShape data size",
                value: u64::from(data_size),
            });
        }
        let raw = r.bytes(stride * nv, "vertex data")?;
        let vertices = vertex::decode(vertex_desc, raw, nv, ctx.bs_version < 130)?;
        (vertices, read_triangles(r, nt)?)
    } else {
        (VertexBuffer::default(), Vec::new())
    };

    let mut particle_data = Vec::new();
    if ctx.bs_version == 100 {
        let size = r.u32("particle data size")?;
        if size > 0 {
            // HalfVector3 vertices and normals, then triangles.
            let n = 12 * usize::from(num_vertices) + 6 * num_triangles as usize;
            particle_data = r.bytes(n, "particle data")?.to_vec();
        }
    }

    let kind = match kind {
        "BSDynamicTriShape" => {
            let size = r.u32("dynamic data size")?;
            let n = r.count(size / 16, 16, "dynamic vertices")?;
            TriShapeKind::BSDynamicTriShape {
                vertices: (0..n)
                    .map(|_| r.vec4("dynamic vertex"))
                    .collect::<Result<_>>()?,
            }
        }
        "BSMeshLODTriShape" => TriShapeKind::BSMeshLODTriShape {
            lod_sizes: [
                r.u32("lod0 size")?,
                r.u32("lod1 size")?,
                r.u32("lod2 size")?,
            ],
        },
        "BSSubIndexTriShape" => {
            let n = r.u32("num segments")?;
            let n = r.count(n, 9, "segments")?;
            let segments = (0..n)
                .map(|_| {
                    Ok(SegmentData {
                        flags: r.u8("segment flags")?,
                        index: r.u32("segment index")?,
                        num_triangles: r.u32("segment triangles")?,
                    })
                })
                .collect::<Result<_>>()?;
            TriShapeKind::BSSubIndexTriShape { segments }
        }
        _ => TriShapeKind::BSTriShape,
    };

    Ok(BSTriShape {
        kind,
        av,
        bound,
        skin,
        shader_property,
        alpha_property,
        vertex_desc,
        num_triangles,
        num_vertices,
        data_size,
        vertices,
        triangles,
        particle_data,
    })
}
