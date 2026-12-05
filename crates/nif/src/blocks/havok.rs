//! Havok collision blocks (`bhk*`) of SSE files (Bethesda stream 100).
//!
//! Layouts follow niftools `nif.xml`; every field position was checked
//! against the declared block sizes of the vanilla meshes (see the
//! real-data test). Geometry stays in Havok units (metres); converting to
//! game units is the caller's job (`sky-physics` documents the scale).
//!
//! Older streams (Oblivion, Fallout 3, Skyrim LE) lay several of these
//! blocks out differently and keep the raw bytes ([`Block::Havok`]).
//!
//! [`Block::Havok`]: super::Block::Havok

use crate::error::Result;
use crate::math::Vec3;
use crate::reader::{Reader, Ref};

/// `HavokFilter`: collision layer, flags and group of a body or sub-shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HavokFilter {
    /// `SkyrimLayer` (static, anim static, clutter, trigger, ...).
    pub layer: u8,
    /// nif.xml's `CollisionFilterFlags`: bits 0-4 biped part, bit 5 (0x20)
    /// MOPP scaled, bit 6 (0x40) no collision, bit 7 (0x80) linked group.
    pub flags: u8,
    pub group: u16,
}

impl HavokFilter {
    fn parse(r: &mut Reader) -> Result<HavokFilter> {
        Ok(HavokFilter {
            layer: r.u8("havok layer")?,
            flags: r.u8("havok flags")?,
            group: r.u16("havok group")?,
        })
    }

    /// The "no collision" flag (bit 6, `0x40`). Bit 7 is a linked group
    /// (vanilla buckets, food and doors carry it and collide).
    pub fn no_collision(&self) -> bool {
        self.flags & 0x40 != 0
    }
}

/// `bhkCollisionObject` and its subclasses (`bhkPCollisionObject`,
/// `bhkSPCollisionObject`, `bhkBlendCollisionObject`): attaches a body or
/// phantom to the node that references it.
#[derive(Debug, Clone, PartialEq)]
pub struct CollisionObject {
    pub type_name: String,
    /// The owning node.
    pub target: Ref,
    pub flags: u16,
    /// `bhkRigidBody`, `bhkRigidBodyT` or a phantom.
    pub body: Ref,
}

/// `hkMotionType` of a rigid body.
pub mod motion {
    pub const DYNAMIC: u8 = 1;
    pub const SPHERE_INERTIA: u8 = 2;
    pub const SPHERE_STABILIZED: u8 = 3;
    pub const BOX_INERTIA: u8 = 4;
    pub const BOX_STABILIZED: u8 = 5;
    pub const KEYFRAMED: u8 = 6;
    pub const FIXED: u8 = 7;
    pub const THIN_BOX: u8 = 8;
    pub const CHARACTER: u8 = 9;
}

/// `bhkRigidBody` / `bhkRigidBodyT` (with `bhkRigidBodyCInfo2010`).
#[derive(Debug, Clone, PartialEq)]
pub struct RigidBody {
    /// `bhkRigidBodyT`: [`RigidBody::translation`] and
    /// [`RigidBody::rotation`] place the shape in the node. Plain
    /// `bhkRigidBody` ignores them (they are left over from export).
    pub transformed: bool,
    pub shape: Ref,
    pub filter: HavokFilter,
    /// The filter copy inside the construction info.
    pub cinfo_filter: HavokFilter,
    pub collision_response: u8,
    /// Havok units; `w` unused.
    pub translation: [f32; 4],
    /// Quaternion `x, y, z, w`.
    pub rotation: [f32; 4],
    pub linear_velocity: [f32; 4],
    pub angular_velocity: [f32; 4],
    /// Three rows of four floats.
    pub inertia: [f32; 12],
    pub center: [f32; 4],
    /// Kilograms; 0 for static bodies.
    pub mass: f32,
    pub linear_damping: f32,
    pub angular_damping: f32,
    pub time_factor: f32,
    pub gravity_factor: f32,
    pub friction: f32,
    pub rolling_friction_multiplier: f32,
    pub restitution: f32,
    pub max_linear_velocity: f32,
    pub max_angular_velocity: f32,
    pub penetration_depth: f32,
    /// See [`motion`].
    pub motion_system: u8,
    pub deactivator_type: u8,
    pub solver_deactivation: u8,
    pub quality_type: u8,
    pub auto_remove_level: u8,
    pub response_modifier_flags: u8,
    pub num_shape_keys_in_contact_point: u8,
    pub force_collided_onto_ppu: bool,
    pub constraints: Vec<Ref>,
    pub body_flags: u16,
}

/// `bhkSimpleShapePhantom`: a shape that reports overlaps but never
/// collides.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapePhantom {
    pub shape: Ref,
    pub filter: HavokFilter,
    /// Column-major 4x4, Havok units.
    pub transform: [f32; 16],
}

/// A Havok shape. Lengths in Havok units.
#[derive(Debug, Clone, PartialEq)]
pub enum HavokShape {
    /// `bhkSphereShape`.
    Sphere { material: u32, radius: f32 },
    /// `bhkBoxShape`: half extents; `radius` is the convex skin.
    Box {
        material: u32,
        radius: f32,
        half_extents: Vec3,
    },
    /// `bhkCapsuleShape`: segment `a`–`b` swept by `radius`.
    Capsule {
        material: u32,
        radius: f32,
        a: Vec3,
        b: Vec3,
    },
    /// `bhkCylinderShape`: axis `a`–`b`, `cylinder_radius` around it.
    Cylinder {
        material: u32,
        radius: f32,
        a: [f32; 4],
        b: [f32; 4],
        cylinder_radius: f32,
    },
    /// `bhkConvexVerticesShape`: hull points (`w` unused) and face planes
    /// (`xyz` normal, `w` distance).
    ConvexVertices {
        material: u32,
        radius: f32,
        vertices: Vec<[f32; 4]>,
        normals: Vec<[f32; 4]>,
    },
    /// `bhkConvexTransformShape` / `bhkTransformShape`: `shape` placed by
    /// a column-major 4x4 transform (translation in elements 12..15).
    Transform {
        convex: bool,
        shape: Ref,
        material: u32,
        radius: f32,
        transform: [f32; 16],
    },
    /// `bhkListShape`: a compound of `shapes`.
    List {
        shapes: Vec<Ref>,
        material: u32,
        filters: Vec<HavokFilter>,
    },
    /// `bhkMoppBvTreeShape`: a MOPP accelerator over `shape`. The MOPP
    /// code itself is not kept.
    MoppBvTree { shape: Ref, scale: f32 },
    /// `bhkCompressedMeshShape`: geometry in `data`
    /// ([`CompressedMeshData`]).
    CompressedMesh {
        target: Ref,
        user_data: u32,
        radius: f32,
        scale: [f32; 4],
        data: Ref,
    },
    /// `bhkNiTriStripsShape`: legacy `NiTriStripsData` geometry.
    NiTriStrips {
        material: u32,
        radius: f32,
        scale: [f32; 4],
        strips: Vec<Ref>,
        filters: Vec<HavokFilter>,
    },
}

/// `bhkCMSDChunk`: a block of quantized triangles.
#[derive(Debug, Clone, PartialEq)]
pub struct CmsChunk {
    /// Added to every dequantized vertex.
    pub translation: [f32; 4],
    pub material_index: u32,
    pub reference: u16,
    /// Index into [`CompressedMeshData::transforms`].
    pub transform_index: u16,
    /// Quantized `x, y, z` triples.
    pub vertices: Vec<u16>,
    /// Strip indices first (lengths in `strips`), then a triangle list.
    pub indices: Vec<u16>,
    pub strips: Vec<u16>,
    pub welding: Vec<u16>,
}

/// `bhkCMSDBigTris`: a triangle over [`CompressedMeshData::big_verts`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CmsBigTri {
    pub indices: [u16; 3],
    pub material: u32,
    pub welding: u16,
}

/// `bhkCMSDTransform`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CmsTransform {
    pub translation: [f32; 4],
    /// Quaternion `x, y, z, w`.
    pub rotation: [f32; 4],
}

/// `bhkCMSDMaterial`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CmsMaterial {
    pub material: u32,
    pub filter: HavokFilter,
}

/// `bhkCompressedMeshShapeData`.
#[derive(Debug, Clone, PartialEq)]
pub struct CompressedMeshData {
    pub bits_per_index: u32,
    pub bits_per_w_index: u32,
    pub mask_w_index: u32,
    pub mask_index: u32,
    /// Quantization step of chunk vertices (0.001 in vanilla).
    pub error: f32,
    pub aabb_min: [f32; 4],
    pub aabb_max: [f32; 4],
    pub welding_type: u8,
    pub material_type: u8,
    pub materials32: Vec<u32>,
    pub materials16: Vec<u32>,
    pub materials8: Vec<u32>,
    pub chunk_materials: Vec<CmsMaterial>,
    pub transforms: Vec<CmsTransform>,
    pub big_verts: Vec<[f32; 4]>,
    pub big_tris: Vec<CmsBigTri>,
    pub chunks: Vec<CmsChunk>,
}

fn rotate(q: [f32; 4], v: Vec3) -> Vec3 {
    // v' = v + 2w(q×v) + 2 q×(q×v)
    let [x, y, z, w] = q;
    let t = [
        2.0 * (y * v[2] - z * v[1]),
        2.0 * (z * v[0] - x * v[2]),
        2.0 * (x * v[1] - y * v[0]),
    ];
    [
        v[0] + w * t[0] + (y * t[2] - z * t[1]),
        v[1] + w * t[1] + (z * t[0] - x * t[2]),
        v[2] + w * t[2] + (x * t[1] - y * t[0]),
    ]
}

/// The triangles of one material of a [`CompressedMeshData`].
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialMesh {
    /// Index into [`CompressedMeshData::chunk_materials`]; `None` for an
    /// index past the table.
    pub material: Option<usize>,
    pub vertices: Vec<Vec3>,
    pub triangles: Vec<[u32; 3]>,
}

/// Appends a triangle `t` over `n` vertices starting at `base`, unless it
/// is degenerate or out of range.
fn push_tri(base: usize, n: usize, t: [u16; 3], tris: &mut Vec<[u32; 3]>) {
    let [a, b, c] = t.map(usize::from);
    if a == b || b == c || a == c || a >= n || b >= n || c >= n {
        return;
    }
    tris.push([(base + a) as u32, (base + b) as u32, (base + c) as u32]);
}

impl CompressedMeshData {
    /// Appends the geometry of one chunk: vertices `chunk.translation +
    /// q * error`, placed by the chunk's transform, and its strips and
    /// listed triangles.
    fn append_chunk(&self, chunk: &CmsChunk, verts: &mut Vec<Vec3>, tris: &mut Vec<[u32; 3]>) {
        let base = verts.len();
        let xf = self.transforms.get(usize::from(chunk.transform_index));
        for q in chunk.vertices.as_chunks::<3>().0 {
            let local = [
                chunk.translation[0] + f32::from(q[0]) * self.error,
                chunk.translation[1] + f32::from(q[1]) * self.error,
                chunk.translation[2] + f32::from(q[2]) * self.error,
            ];
            let p = match xf {
                Some(t) => {
                    let r = rotate(t.rotation, local);
                    [
                        r[0] + t.translation[0],
                        r[1] + t.translation[1],
                        r[2] + t.translation[2],
                    ]
                }
                None => local,
            };
            verts.push(p);
        }
        let n = verts.len() - base;
        let mut at = 0usize;
        for &len in &chunk.strips {
            let len = usize::from(len);
            let Some(strip) = chunk.indices.get(at..at + len) else {
                break;
            };
            for k in 2..strip.len() {
                let t = if k % 2 == 0 {
                    [strip[k - 2], strip[k - 1], strip[k]]
                } else {
                    [strip[k - 1], strip[k - 2], strip[k]]
                };
                push_tri(base, n, t, tris);
            }
            at += len;
        }
        if let Some(rest) = chunk.indices.get(at..) {
            for t in rest.as_chunks::<3>().0 {
                push_tri(base, n, [t[0], t[1], t[2]], tris);
            }
        }
    }

    /// Every triangle as positions (Havok units) and indices into them:
    /// chunk vertices are `chunk.translation + q * error`, then placed by
    /// the chunk's transform (rotation, then translation); big triangles
    /// use [`CompressedMeshData::big_verts`] as they are. Strips alternate
    /// winding; degenerate and out-of-range triangles are dropped.
    pub fn triangles(&self) -> (Vec<Vec3>, Vec<[u32; 3]>) {
        let mut verts: Vec<Vec3> = Vec::new();
        let mut tris: Vec<[u32; 3]> = Vec::new();
        for chunk in &self.chunks {
            self.append_chunk(chunk, &mut verts, &mut tris);
        }
        let base = verts.len();
        verts.extend(self.big_verts.iter().map(|v| [v[0], v[1], v[2]]));
        let n = verts.len() - base;
        for t in &self.big_tris {
            push_tri(base, n, t.indices, &mut tris);
        }
        (verts, tris)
    }

    /// The same triangles grouped by material (the chunk's
    /// `material_index`, a big triangle's `material`), in the order each
    /// material first appears. Each group has its own vertex list; the
    /// material's filter is [`CompressedMeshData::chunk_materials`]
    /// at `material`.
    pub fn triangles_by_material(&self) -> Vec<MaterialMesh> {
        let slot = |m: u32| {
            let m = usize::try_from(m).unwrap_or(usize::MAX);
            (m < self.chunk_materials.len()).then_some(m)
        };
        let mut groups: Vec<MaterialMesh> = Vec::new();
        fn group(groups: &mut Vec<MaterialMesh>, m: Option<usize>) -> usize {
            if let Some(i) = groups.iter().position(|g| g.material == m) {
                return i;
            }
            groups.push(MaterialMesh {
                material: m,
                vertices: Vec::new(),
                triangles: Vec::new(),
            });
            groups.len() - 1
        }
        for chunk in &self.chunks {
            let i = group(&mut groups, slot(chunk.material_index));
            let g = &mut groups[i];
            self.append_chunk(chunk, &mut g.vertices, &mut g.triangles);
        }
        let n = self.big_verts.len();
        for t in &self.big_tris {
            let [a, b, c] = t.indices.map(usize::from);
            if a == b || b == c || a == c || a >= n || b >= n || c >= n {
                continue;
            }
            let i = group(&mut groups, slot(t.material));
            let g = &mut groups[i];
            let base = g.vertices.len() as u32;
            for k in [a, b, c] {
                let v = self.big_verts[k];
                g.vertices.push([v[0], v[1], v[2]]);
            }
            g.triangles.push([base, base + 1, base + 2]);
        }
        groups.retain(|g| !g.triangles.is_empty());
        groups
    }
}

/// Whether `t` is a collision object this module decodes.
pub(crate) fn is_collision_object(t: &str) -> bool {
    matches!(
        t,
        "bhkCollisionObject"
            | "bhkPCollisionObject"
            | "bhkSPCollisionObject"
            | "bhkBlendCollisionObject"
    )
}

/// Whether `t` is a shape this module decodes.
pub(crate) fn is_shape(t: &str) -> bool {
    matches!(
        t,
        "bhkSphereShape"
            | "bhkBoxShape"
            | "bhkCapsuleShape"
            | "bhkCylinderShape"
            | "bhkConvexVerticesShape"
            | "bhkConvexTransformShape"
            | "bhkTransformShape"
            | "bhkListShape"
            | "bhkMoppBvTreeShape"
            | "bhkCompressedMeshShape"
            | "bhkNiTriStripsShape"
    )
}

pub(crate) fn parse_collision_object(t: &str, r: &mut Reader) -> Result<CollisionObject> {
    let target = r.block_ref("collision target")?;
    let flags = r.u16("collision flags")?;
    let body = r.block_ref("collision body")?;
    if t == "bhkBlendCollisionObject" {
        r.f32("heir gain")?;
        r.f32("vel gain")?;
    }
    Ok(CollisionObject {
        type_name: t.to_owned(),
        target,
        flags,
        body,
    })
}

/// `bhkWorldObject`: shape, filter and the (unused) world object info.
fn world_object(r: &mut Reader) -> Result<(Ref, HavokFilter)> {
    let shape = r.block_ref("shape")?;
    let filter = HavokFilter::parse(r)?;
    // bhkWorldObjectCInfo: 4 unused, broad phase type, 3 unused, and a
    // 12-byte property (data, size, capacity and flags).
    r.bytes(20, "world object cinfo")?;
    Ok((shape, filter))
}

fn floats<const N: usize>(r: &mut Reader, what: &'static str) -> Result<[f32; N]> {
    let mut out = [0.0; N];
    for v in &mut out {
        *v = r.f32(what)?;
    }
    Ok(out)
}

pub(crate) fn parse_rigid_body(t: &str, r: &mut Reader) -> Result<RigidBody> {
    let (shape, filter) = world_object(r)?;
    // bhkEntityCInfo: response, unused byte, contact callback delay.
    r.bytes(4, "entity cinfo")?;
    // bhkRigidBodyCInfo2010.
    r.bytes(4, "unused")?;
    let cinfo_filter = HavokFilter::parse(r)?;
    r.bytes(8, "unused")?;
    let collision_response = r.u8("collision response")?;
    r.u8("unused")?;
    r.u16("contact callback delay")?;
    let translation = r.vec4("translation")?;
    let rotation = r.vec4("rotation")?;
    let linear_velocity = r.vec4("linear velocity")?;
    let angular_velocity = r.vec4("angular velocity")?;
    let inertia = floats::<12>(r, "inertia")?;
    let center = r.vec4("center")?;
    let [
        mass,
        linear_damping,
        angular_damping,
        time_factor,
        gravity_factor,
        friction,
        rolling_friction_multiplier,
        restitution,
        max_linear_velocity,
        max_angular_velocity,
        penetration_depth,
    ] = floats::<11>(r, "rigid body scalars")?;
    let motion_system = r.u8("motion system")?;
    let deactivator_type = r.u8("deactivator type")?;
    let solver_deactivation = r.u8("solver deactivation")?;
    let quality_type = r.u8("quality type")?;
    let auto_remove_level = r.u8("auto remove level")?;
    let response_modifier_flags = r.u8("response modifier flags")?;
    let num_shape_keys_in_contact_point = r.u8("shape keys in contact point")?;
    let force_collided_onto_ppu = r.bool("force collided onto ppu")?;
    r.bytes(12, "unused")?;
    let constraints = r.ref_list("constraints")?;
    let body_flags = r.u16("body flags")?;
    Ok(RigidBody {
        transformed: t == "bhkRigidBodyT",
        shape,
        filter,
        cinfo_filter,
        collision_response,
        translation,
        rotation,
        linear_velocity,
        angular_velocity,
        inertia,
        center,
        mass,
        linear_damping,
        angular_damping,
        time_factor,
        gravity_factor,
        friction,
        rolling_friction_multiplier,
        restitution,
        max_linear_velocity,
        max_angular_velocity,
        penetration_depth,
        motion_system,
        deactivator_type,
        solver_deactivation,
        quality_type,
        auto_remove_level,
        response_modifier_flags,
        num_shape_keys_in_contact_point,
        force_collided_onto_ppu,
        constraints,
        body_flags,
    })
}

pub(crate) fn parse_phantom(r: &mut Reader) -> Result<ShapePhantom> {
    let (shape, filter) = world_object(r)?;
    r.bytes(8, "unused")?;
    let transform = floats::<16>(r, "phantom transform")?;
    Ok(ShapePhantom {
        shape,
        filter,
        transform,
    })
}

fn filters(r: &mut Reader) -> Result<Vec<HavokFilter>> {
    let n = r.u32("filter count")?;
    let n = r.count(n, 4, "filters")?;
    (0..n).map(|_| HavokFilter::parse(r)).collect()
}

fn u16s(r: &mut Reader, what: &'static str) -> Result<Vec<u16>> {
    let n = r.u32(what)?;
    let n = r.count(n, 2, what)?;
    (0..n).map(|_| r.u16(what)).collect()
}

fn vec4s(r: &mut Reader, what: &'static str) -> Result<Vec<[f32; 4]>> {
    let n = r.u32(what)?;
    let n = r.count(n, 16, what)?;
    (0..n).map(|_| r.vec4(what)).collect()
}

fn u32s(r: &mut Reader, what: &'static str) -> Result<Vec<u32>> {
    let n = r.u32(what)?;
    let n = r.count(n, 4, what)?;
    (0..n).map(|_| r.u32(what)).collect()
}

pub(crate) fn parse_shape(t: &str, r: &mut Reader) -> Result<HavokShape> {
    Ok(match t {
        "bhkSphereShape" => HavokShape::Sphere {
            material: r.u32("material")?,
            radius: r.f32("radius")?,
        },
        "bhkBoxShape" => {
            let material = r.u32("material")?;
            let radius = r.f32("radius")?;
            r.bytes(8, "unused")?;
            let half_extents = r.vec3("dimensions")?;
            r.f32("unused")?;
            HavokShape::Box {
                material,
                radius,
                half_extents,
            }
        }
        "bhkCapsuleShape" => {
            let material = r.u32("material")?;
            let radius = r.f32("radius")?;
            r.bytes(8, "unused")?;
            let a = r.vec3("first point")?;
            r.f32("radius 1")?;
            let b = r.vec3("second point")?;
            r.f32("radius 2")?;
            HavokShape::Capsule {
                material,
                radius,
                a,
                b,
            }
        }
        "bhkCylinderShape" => {
            let material = r.u32("material")?;
            let radius = r.f32("radius")?;
            r.bytes(8, "unused")?;
            let a = r.vec4("vertex a")?;
            let b = r.vec4("vertex b")?;
            let cylinder_radius = r.f32("cylinder radius")?;
            r.bytes(12, "unused")?;
            HavokShape::Cylinder {
                material,
                radius,
                a,
                b,
                cylinder_radius,
            }
        }
        "bhkConvexVerticesShape" => {
            let material = r.u32("material")?;
            let radius = r.f32("radius")?;
            r.bytes(24, "vertex and normal properties")?;
            let vertices = vec4s(r, "vertices")?;
            let normals = vec4s(r, "normals")?;
            HavokShape::ConvexVertices {
                material,
                radius,
                vertices,
                normals,
            }
        }
        "bhkConvexTransformShape" | "bhkTransformShape" => {
            let shape = r.block_ref("shape")?;
            let material = r.u32("material")?;
            let radius = r.f32("radius")?;
            r.bytes(8, "unused")?;
            let transform = floats::<16>(r, "transform")?;
            HavokShape::Transform {
                convex: t == "bhkConvexTransformShape",
                shape,
                material,
                radius,
                transform,
            }
        }
        "bhkListShape" => {
            let shapes = r.ref_list("sub shapes")?;
            let material = r.u32("material")?;
            r.bytes(24, "child shape and filter properties")?;
            let filters = filters(r)?;
            HavokShape::List {
                shapes,
                material,
                filters,
            }
        }
        "bhkMoppBvTreeShape" => {
            let shape = r.block_ref("shape")?;
            r.bytes(12, "unused")?;
            let scale = r.f32("shape scale")?;
            let size = r.u32("mopp data size")? as usize;
            r.vec3("mopp origin")?;
            r.f32("mopp scale")?;
            r.u8("mopp build type")?;
            r.bytes(size, "mopp data")?;
            HavokShape::MoppBvTree { shape, scale }
        }
        "bhkCompressedMeshShape" => {
            let target = r.block_ref("target")?;
            let user_data = r.u32("user data")?;
            let radius = r.f32("radius")?;
            r.f32("unknown float")?;
            let scale = r.vec4("scale")?;
            r.f32("radius copy")?;
            r.vec4("scale copy")?;
            let data = r.block_ref("data")?;
            HavokShape::CompressedMesh {
                target,
                user_data,
                radius,
                scale,
                data,
            }
        }
        _ => {
            // bhkNiTriStripsShape
            let material = r.u32("material")?;
            let radius = r.f32("radius")?;
            r.bytes(20, "unused")?;
            r.u32("grow by")?;
            let scale = r.vec4("scale")?;
            let strips = r.ref_list("strips data")?;
            let filters = filters(r)?;
            HavokShape::NiTriStrips {
                material,
                radius,
                scale,
                strips,
                filters,
            }
        }
    })
}

pub(crate) fn parse_compressed_mesh_data(r: &mut Reader) -> Result<CompressedMeshData> {
    let bits_per_index = r.u32("bits per index")?;
    let bits_per_w_index = r.u32("bits per w index")?;
    let mask_w_index = r.u32("mask w index")?;
    let mask_index = r.u32("mask index")?;
    let error = r.f32("error")?;
    let aabb_min = r.vec4("aabb min")?;
    let aabb_max = r.vec4("aabb max")?;
    let welding_type = r.u8("welding type")?;
    let material_type = r.u8("material type")?;
    let materials32 = u32s(r, "materials 32")?;
    let materials16 = u32s(r, "materials 16")?;
    let materials8 = u32s(r, "materials 8")?;
    let n = r.u32("chunk materials")?;
    let n = r.count(n, 8, "chunk materials")?;
    let chunk_materials = (0..n)
        .map(|_| {
            Ok(CmsMaterial {
                material: r.u32("chunk material")?,
                filter: HavokFilter::parse(r)?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    r.u32("named materials")?;
    let n = r.u32("transforms")?;
    let n = r.count(n, 32, "transforms")?;
    let transforms = (0..n)
        .map(|_| {
            Ok(CmsTransform {
                translation: r.vec4("chunk translation")?,
                rotation: r.vec4("chunk rotation")?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let big_verts = vec4s(r, "big verts")?;
    let n = r.u32("big tris")?;
    let n = r.count(n, 12, "big tris")?;
    let big_tris = (0..n)
        .map(|_| {
            Ok(CmsBigTri {
                indices: [r.u16("big tri")?, r.u16("big tri")?, r.u16("big tri")?],
                material: r.u32("big tri material")?,
                welding: r.u16("big tri welding")?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let n = r.u32("chunks")?;
    // A chunk is at least 40 bytes.
    let n = r.count(n, 40, "chunks")?;
    let chunks = (0..n)
        .map(|_| {
            Ok(CmsChunk {
                translation: r.vec4("chunk origin")?,
                material_index: r.u32("chunk material index")?,
                reference: r.u16("chunk reference")?,
                transform_index: r.u16("chunk transform index")?,
                vertices: u16s(r, "chunk vertices")?,
                indices: u16s(r, "chunk indices")?,
                strips: u16s(r, "chunk strips")?,
                welding: u16s(r, "chunk welding")?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    r.u32("convex pieces")?;
    Ok(CompressedMeshData {
        bits_per_index,
        bits_per_w_index,
        mask_w_index,
        mask_index,
        error,
        aabb_min,
        aabb_max,
        welding_type,
        material_type,
        materials32,
        materials16,
        materials8,
        chunk_materials,
        transforms,
        big_verts,
        big_tris,
        chunks,
    })
}
