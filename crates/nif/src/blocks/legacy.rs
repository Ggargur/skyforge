//! Legacy (pre-SSE style) geometry still found in some SSE files:
//! `NiTriShape`, `NiTriStrips`, `BSLODTriShape` and their data blocks.

use super::Ctx;
use super::object::AvObject;
use super::shape::read_triangles;
use super::skin::strip_to_triangles;
use crate::error::Result;
use crate::math::Vec3;
use crate::reader::{Reader, Ref};

/// Which `NiTriBasedGeom` subclass a geometry block is.
#[derive(Debug, Clone, PartialEq)]
pub enum GeometryKind {
    NiTriShape,
    NiTriStrips,
    /// `BSLODTriShape`: an `NiTriShape` with three LOD triangle counts.
    BSLODTriShape {
        lod_sizes: [u32; 3],
    },
}

/// `NiGeometry`: an object whose vertices live in a separate data block.
#[derive(Debug, Clone, PartialEq)]
pub struct NiGeometry {
    pub kind: GeometryKind,
    pub av: AvObject,
    pub data: Ref,
    pub skin: Ref,
    pub material_names: Vec<Option<String>>,
    pub material_extra_data: Vec<i32>,
    pub active_material: i32,
    pub material_needs_update: bool,
    pub shader_property: Ref,
    pub alpha_property: Ref,
}

impl NiGeometry {
    /// The object's name.
    pub fn name(&self) -> Option<&str> {
        self.av.name()
    }
}

/// `NiTriShapeData` / `NiTriStripsData`.
#[derive(Debug, Clone, PartialEq)]
pub struct NiTriGeometryData {
    pub group_id: i32,
    pub keep_flags: u8,
    pub compress_flags: u8,
    pub vertices: Vec<Vec3>,
    pub vector_flags: u16,
    pub material_crc: u32,
    pub normals: Vec<Vec3>,
    pub tangents: Vec<Vec3>,
    pub bitangents: Vec<Vec3>,
    pub center: Vec3,
    pub radius: f32,
    pub vertex_colors: Vec<[f32; 4]>,
    pub uv_sets: Vec<Vec<[f32; 2]>>,
    pub consistency_flags: u16,
    pub additional_data: Ref,
    /// Triangles; for strips data, converted from the strips.
    pub triangles: Vec<[u16; 3]>,
    /// Raw strips (`NiTriStripsData` only).
    pub strips: Vec<Vec<u16>>,
}

pub(crate) fn geometry_kind(t: &str) -> Option<&'static str> {
    ["NiTriShape", "NiTriStrips", "BSLODTriShape"]
        .into_iter()
        .find(|n| *n == t)
}

pub(crate) fn parse_geometry(kind: &str, r: &mut Reader, ctx: &Ctx) -> Result<NiGeometry> {
    let av = AvObject::parse(r, ctx)?;
    let data = r.block_ref("geometry data")?;
    let skin = r.block_ref("skin instance")?;
    let n = r.u32("num materials")?;
    let n = r.count(n, 8, "materials")?;
    let material_names = (0..n)
        .map(|_| ctx.string(r, "material name"))
        .collect::<Result<_>>()?;
    let material_extra_data = (0..n)
        .map(|_| r.i32("material extra data"))
        .collect::<Result<_>>()?;
    let active_material = r.i32("active material")?;
    let material_needs_update = r.bool("material needs update")?;
    let (shader_property, alpha_property) = if ctx.bs_version > 34 {
        (
            r.block_ref("shader property")?,
            r.block_ref("alpha property")?,
        )
    } else {
        (None, None)
    };
    let kind = match kind {
        "BSLODTriShape" => GeometryKind::BSLODTriShape {
            lod_sizes: [
                r.u32("lod0 size")?,
                r.u32("lod1 size")?,
                r.u32("lod2 size")?,
            ],
        },
        "NiTriStrips" => GeometryKind::NiTriStrips,
        _ => GeometryKind::NiTriShape,
    };
    Ok(NiGeometry {
        kind,
        av,
        data,
        skin,
        material_names,
        material_extra_data,
        active_material,
        material_needs_update,
        shader_property,
        alpha_property,
    })
}

fn vec3s(r: &mut Reader, n: usize, what: &'static str) -> Result<Vec<Vec3>> {
    let n = r.count(n as u32, 12, what)?;
    (0..n).map(|_| r.vec3(what)).collect()
}

pub(crate) fn parse_data(t: &str, r: &mut Reader) -> Result<NiTriGeometryData> {
    let group_id = r.i32("group id")?;
    let nv = usize::from(r.u16("num vertices")?);
    let keep_flags = r.u8("keep flags")?;
    let compress_flags = r.u8("compress flags")?;
    let vertices = if r.bool("has vertices")? {
        vec3s(r, nv, "vertices")?
    } else {
        Vec::new()
    };
    let vector_flags = r.u16("vector flags")?;
    let material_crc = r.u32("material crc")?;
    let has_normals = r.bool("has normals")?;
    let normals = if has_normals {
        vec3s(r, nv, "normals")?
    } else {
        Vec::new()
    };
    let (tangents, bitangents) = if has_normals && vector_flags & 0x1000 != 0 {
        (vec3s(r, nv, "tangents")?, vec3s(r, nv, "bitangents")?)
    } else {
        (Vec::new(), Vec::new())
    };
    let center = r.vec3("center")?;
    let radius = r.f32("radius")?;
    let vertex_colors = if r.bool("has vertex colors")? {
        let n = r.count(nv as u32, 16, "vertex colors")?;
        (0..n)
            .map(|_| r.vec4("vertex color"))
            .collect::<Result<_>>()?
    } else {
        Vec::new()
    };
    // Bethesda streams store the UV set count in the low bit of the vector flags.
    let num_uv_sets = usize::from(vector_flags & 1);
    let uv_sets = (0..num_uv_sets)
        .map(|_| {
            let n = r.count(nv as u32, 8, "uv set")?;
            (0..n).map(|_| r.vec2("uv")).collect::<Result<Vec<_>>>()
        })
        .collect::<Result<_>>()?;
    let consistency_flags = r.u16("consistency flags")?;
    let additional_data = r.block_ref("additional data")?;
    let num_triangles = usize::from(r.u16("num triangles")?);

    let (triangles, strips) = if t == "NiTriStripsData" {
        let num_strips = r.u16("num strips")?;
        let n = r.count(u32::from(num_strips), 2, "strip lengths")?;
        let lengths = (0..n)
            .map(|_| r.u16("strip length"))
            .collect::<Result<Vec<_>>>()?;
        let strips: Vec<Vec<u16>> = if r.bool("has points")? {
            lengths
                .iter()
                .map(|&len| {
                    let n = r.count(u32::from(len), 2, "strip points")?;
                    (0..n).map(|_| r.u16("strip point")).collect()
                })
                .collect::<Result<_>>()?
        } else {
            Vec::new()
        };
        let triangles = strips.iter().flat_map(|s| strip_to_triangles(s)).collect();
        (triangles, strips)
    } else {
        r.u32("num triangle points")?;
        let triangles = if r.bool("has triangles")? {
            read_triangles(r, num_triangles)?
        } else {
            Vec::new()
        };
        let groups = r.u16("num match groups")?;
        for _ in 0..groups {
            let n = r.u16("match group size")?;
            r.bytes(2 * usize::from(n), "match group")?;
        }
        (triangles, Vec::new())
    };

    Ok(NiTriGeometryData {
        group_id,
        keep_flags,
        compress_flags,
        vertices,
        vector_flags,
        material_crc,
        normals,
        tangents,
        bitangents,
        center,
        radius,
        vertex_colors,
        uv_sets,
        consistency_flags,
        additional_data,
        triangles,
        strips,
    })
}
