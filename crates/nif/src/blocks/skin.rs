//! Skinning blocks: `NiSkinInstance`, `BSDismemberSkinInstance`,
//! `NiSkinData`, `NiSkinPartition` (SSE variant with a global vertex buffer).

use super::Ctx;
use super::shape::read_triangles;
use super::vertex::{self, VertexBuffer, VertexDesc};
use crate::error::{NifError, Result};
use crate::math::{Transform, Vec3};
use crate::reader::{Reader, Ref};

/// One dismemberment partition (`BodyPartList`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BodyPartInfo {
    pub part_flag: u16,
    pub body_part: u16,
}

/// Binds a shape to a skeleton.
#[derive(Debug, Clone, PartialEq)]
pub struct NiSkinInstance {
    pub data: Ref,
    pub skin_partition: Ref,
    pub skeleton_root: Ref,
    pub bones: Vec<Ref>,
    /// `Some` for `BSDismemberSkinInstance`.
    pub dismember_partitions: Option<Vec<BodyPartInfo>>,
}

/// Per-bone bind data.
#[derive(Debug, Clone, PartialEq)]
pub struct BoneData {
    pub skin_transform: Transform,
    pub bounding_sphere_offset: Vec3,
    pub bounding_sphere_radius: f32,
    /// `(vertex index, weight)` pairs, empty when the file omits them.
    pub vertex_weights: Vec<(u16, f32)>,
}

/// Bind pose: skin transform and per-bone data.
#[derive(Debug, Clone, PartialEq)]
pub struct NiSkinData {
    pub skin_transform: Transform,
    pub has_vertex_weights: bool,
    pub bones: Vec<BoneData>,
}

/// One partition of a skinned mesh.
#[derive(Debug, Clone, PartialEq)]
pub struct SkinPartition {
    pub num_vertices: u16,
    pub num_triangles: u16,
    pub bones: Vec<u16>,
    pub num_weights_per_vertex: u16,
    /// Partition vertex → global vertex index.
    pub vertex_map: Vec<u16>,
    pub vertex_weights: Vec<f32>,
    pub strips: Vec<Vec<u16>>,
    /// Triangles. In SSE files these already index the shared vertex
    /// buffer; in older streams they index the partition's vertex map.
    pub triangles: Vec<[u16; 3]>,
    pub bone_indices: Vec<u8>,
    pub lod_level: u8,
    pub global_vb: bool,
    /// SSE only: vertex descriptor of the partition.
    pub vertex_desc: VertexDesc,
    /// SSE only: a second copy of the triangles (global vertex indices).
    pub triangles_copy: Vec<[u16; 3]>,
}

impl SkinPartition {
    /// Triangles in global vertex indices: the SSE copy if present,
    /// otherwise (pre-SSE streams) local triangles or strips mapped
    /// through the vertex map.
    pub fn global_triangles(&self) -> Vec<[u16; 3]> {
        if !self.triangles_copy.is_empty() {
            return self.triangles_copy.clone();
        }
        let map = |i: u16| -> u16 {
            if self.vertex_map.is_empty() {
                i
            } else {
                self.vertex_map.get(usize::from(i)).copied().unwrap_or(i)
            }
        };
        let local: Vec<[u16; 3]> = if self.strips.is_empty() {
            self.triangles.clone()
        } else {
            self.strips
                .iter()
                .flat_map(|s| strip_to_triangles(s))
                .collect()
        };
        local
            .into_iter()
            .map(|[a, b, c]| [map(a), map(b), map(c)])
            .collect()
    }
}

/// Converts a triangle strip to a list, dropping degenerate triangles.
pub(crate) fn strip_to_triangles(s: &[u16]) -> Vec<[u16; 3]> {
    s.windows(3)
        .enumerate()
        .filter_map(|(i, w)| {
            let (a, b, c) = (w[0], w[1], w[2]);
            if a == b || b == c || a == c {
                None
            } else if i % 2 == 0 {
                Some([a, b, c])
            } else {
                Some([a, c, b])
            }
        })
        .collect()
}

/// Skin partitions plus (SSE) the shared vertex buffer.
#[derive(Debug, Clone, PartialEq)]
pub struct NiSkinPartition {
    pub vertex_desc: VertexDesc,
    pub vertex_size: u32,
    pub vertices: VertexBuffer,
    pub partitions: Vec<SkinPartition>,
}

pub(crate) fn parse_instance(t: &str, r: &mut Reader) -> Result<NiSkinInstance> {
    let data = r.block_ref("skin data")?;
    let skin_partition = r.block_ref("skin partition")?;
    let skeleton_root = r.block_ref("skeleton root")?;
    let bones = r.ref_list("bones")?;
    let dismember_partitions = if t == "BSDismemberSkinInstance" {
        let n = r.u32("num partitions")?;
        let n = r.count(n, 4, "partitions")?;
        Some(
            (0..n)
                .map(|_| {
                    Ok(BodyPartInfo {
                        part_flag: r.u16("part flag")?,
                        body_part: r.u16("body part")?,
                    })
                })
                .collect::<Result<_>>()?,
        )
    } else {
        None
    };
    Ok(NiSkinInstance {
        data,
        skin_partition,
        skeleton_root,
        bones,
        dismember_partitions,
    })
}

pub(crate) fn parse_data(r: &mut Reader) -> Result<NiSkinData> {
    let skin_transform = r.transform_rts("skin transform")?;
    let num_bones = r.u32("num bones")?;
    let has_vertex_weights = r.bool("has vertex weights")?;
    let num_bones = r.count(num_bones, 70, "bone data")?;
    let bones = (0..num_bones)
        .map(|_| {
            let skin_transform = r.transform_rts("bone transform")?;
            let bounding_sphere_offset = r.vec3("bounding sphere offset")?;
            let bounding_sphere_radius = r.f32("bounding sphere radius")?;
            let n = r.u16("num vertices")?;
            let vertex_weights = if has_vertex_weights {
                let n = r.count(u32::from(n), 6, "vertex weights")?;
                (0..n)
                    .map(|_| Ok((r.u16("vertex index")?, r.f32("weight")?)))
                    .collect::<Result<_>>()?
            } else {
                Vec::new()
            };
            Ok(BoneData {
                skin_transform,
                bounding_sphere_offset,
                bounding_sphere_radius,
                vertex_weights,
            })
        })
        .collect::<Result<_>>()?;
    Ok(NiSkinData {
        skin_transform,
        has_vertex_weights,
        bones,
    })
}

fn u16s(r: &mut Reader, n: usize, what: &'static str) -> Result<Vec<u16>> {
    let n = r.count(n as u32, 2, what)?;
    (0..n).map(|_| r.u16(what)).collect()
}

fn parse_one_partition(r: &mut Reader, ctx: &Ctx) -> Result<SkinPartition> {
    let num_vertices = r.u16("num vertices")?;
    let num_triangles = r.u16("num triangles")?;
    let num_bones = r.u16("num bones")?;
    let num_strips = r.u16("num strips")?;
    let num_weights_per_vertex = r.u16("num weights per vertex")?;
    let bones = u16s(r, usize::from(num_bones), "bones")?;
    let nv = usize::from(num_vertices);
    let nw = nv * usize::from(num_weights_per_vertex);

    let vertex_map = if r.bool("has vertex map")? {
        u16s(r, nv, "vertex map")?
    } else {
        Vec::new()
    };
    let vertex_weights = if r.bool("has vertex weights")? {
        let n = r.count(nw as u32, 4, "vertex weights")?;
        (0..n)
            .map(|_| r.f32("vertex weight"))
            .collect::<Result<_>>()?
    } else {
        Vec::new()
    };
    let strip_lengths = u16s(r, usize::from(num_strips), "strip lengths")?;
    let has_faces = r.bool("has faces")?;
    let mut strips = Vec::new();
    let mut triangles = Vec::new();
    if has_faces {
        if num_strips != 0 {
            for &len in &strip_lengths {
                strips.push(u16s(r, usize::from(len), "strip")?);
            }
        } else {
            triangles = read_triangles(r, usize::from(num_triangles))?;
        }
    }
    let bone_indices = if r.bool("has bone indices")? {
        r.bytes(nw, "bone indices")?.to_vec()
    } else {
        Vec::new()
    };
    let (lod_level, global_vb) = if ctx.bs_version > 34 {
        (r.u8("lod level")?, r.bool("global vb")?)
    } else {
        (0, false)
    };
    let (vertex_desc, triangles_copy) = if ctx.bs_version == 100 {
        let d = VertexDesc(r.u64("vertex desc")?);
        (d, read_triangles(r, usize::from(num_triangles))?)
    } else {
        (VertexDesc::default(), Vec::new())
    };
    Ok(SkinPartition {
        num_vertices,
        num_triangles,
        bones,
        num_weights_per_vertex,
        vertex_map,
        vertex_weights,
        strips,
        triangles,
        bone_indices,
        lod_level,
        global_vb,
        vertex_desc,
        triangles_copy,
    })
}

pub(crate) fn parse_partition(r: &mut Reader, ctx: &Ctx) -> Result<NiSkinPartition> {
    let num_partitions = r.u32("num partitions")?;
    let (vertex_desc, vertex_size, vertices) = if ctx.bs_version == 100 {
        let data_size = r.u32("data size")?;
        let vertex_size = r.u32("vertex size")?;
        let desc = VertexDesc(r.u64("vertex desc")?);
        let raw = r.bytes(data_size as usize, "partition vertex data")?;
        let count = if data_size == 0 {
            0
        } else if vertex_size == 0 || data_size % vertex_size != 0 {
            return Err(NifError::Invalid {
                what: "skin partition vertex size",
                value: u64::from(vertex_size),
            });
        } else {
            (data_size / vertex_size) as usize
        };
        if count > 0 && desc.vertex_size() != vertex_size as usize {
            return Err(NifError::Invalid {
                what: "skin partition vertex desc",
                value: desc.0,
            });
        }
        (desc, vertex_size, vertex::decode(desc, raw, count, true)?)
    } else {
        (VertexDesc::default(), 0, VertexBuffer::default())
    };
    let n = r.count(num_partitions, 10, "partitions")?;
    let partitions = (0..n)
        .map(|_| parse_one_partition(r, ctx))
        .collect::<Result<_>>()?;
    Ok(NiSkinPartition {
        vertex_desc,
        vertex_size,
        vertices,
        partitions,
    })
}
