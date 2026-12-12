//! Particle systems: `NiParticleSystem`, particle data, modifiers,
//! emitters and colliders.

use super::Ctx;
use super::node::NiNode;
use super::object::AvObject;
use crate::error::Result;
use crate::math::Vec3;
use crate::reader::{Reader, Ref};

/// `NiParticleSystem` and subclasses (`BSStripParticleSystem`, `NiMeshParticleSystem`).
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleSystem {
    /// The block type name as stored in the file.
    pub type_name: String,
    pub av: AvObject,
    pub bound_center: Vec3,
    pub bound_radius: f32,
    pub skin: Ref,
    pub shader_property: Ref,
    pub alpha_property: Ref,
    pub vertex_desc: u64,
    pub far_begin: u16,
    pub far_end: u16,
    pub near_begin: u16,
    pub near_end: u16,
    /// `NiPSysData` (or subclass).
    pub data: Ref,
    pub world_space: bool,
    /// The modifier chain, in update order.
    pub modifiers: Vec<Ref>,
}

/// `NiPSysData` and subclasses. In SSE streams the per-particle arrays are
/// not stored (the simulation owns them); only the settings are.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleData {
    pub type_name: String,
    pub group_id: i32,
    /// Capacity of the particle pool.
    pub max_particles: u16,
    pub keep_flags: u8,
    pub compress_flags: u8,
    pub data_flags: u16,
    pub material_crc: u32,
    pub center: Vec3,
    pub radius: f32,
    pub consistency_flags: u16,
    pub additional_data: Ref,
    pub num_active: u16,
    /// The `has_*` flags as stored. SSE does not store the arrays they
    /// announce (the simulation owns them), but renderers may want the hints.
    pub has_radii: bool,
    pub has_sizes: bool,
    pub has_rotations: bool,
    pub has_rotation_angles: bool,
    pub has_rotation_axes: bool,
    pub has_texture_indices: bool,
    /// Sub-texture atlas cells in UV space, as stored. The vanilla
    /// atlases read as left, width, top, height (a 2x2 atlas is
    /// `[0, .5, 0, .5]`, `[.5, .5, 0, .5]`, `[0, .5, .5, .5]`, ...).
    pub subtexture_offsets: Vec<[f32; 4]>,
    pub aspect_ratio: f32,
    pub aspect_flags: u16,
    pub speed_to_aspect_aspect2: f32,
    pub speed_to_aspect_speed1: f32,
    pub speed_to_aspect_speed2: f32,
    pub has_rotation_speeds: bool,
    pub extra: ParticleDataExtra,
}

/// Subclass fields of [`ParticleData`].
#[derive(Debug, Clone, PartialEq)]
pub enum ParticleDataExtra {
    None,
    /// `BSStripPSysData`.
    Strip {
        max_point_count: u16,
        start_cap_width: f32,
        end_cap_width: f32,
        do_z_prepass: bool,
    },
    /// `NiMeshPSysData`.
    Mesh {
        default_pool_size: u32,
        fill_pools_on_load: bool,
        generation_pool_sizes: Vec<u32>,
        particle_meshes: Ref,
    },
}

/// The shared `NiPSysEmitter` fields.
#[derive(Debug, Clone, PartialEq)]
pub struct Emitter {
    pub speed: f32,
    pub speed_variation: f32,
    pub declination: f32,
    pub declination_variation: f32,
    pub planar_angle: f32,
    pub planar_angle_variation: f32,
    pub initial_color: [f32; 4],
    pub initial_radius: f32,
    pub radius_variation: f32,
    pub life_span: f32,
    pub life_span_variation: f32,
}

/// Emitter volume of a volume emitter.
#[derive(Debug, Clone, PartialEq)]
pub enum EmitterShape {
    Box {
        width: f32,
        height: f32,
        depth: f32,
    },
    Cylinder {
        radius: f32,
        height: f32,
    },
    Sphere {
        radius: f32,
    },
    Mesh {
        meshes: Vec<Ref>,
        initial_velocity_type: u32,
        emission_type: u32,
        emission_axis: Vec3,
    },
}

/// Subclass-specific modifier data.
#[derive(Debug, Clone, PartialEq)]
pub enum PSysKind {
    AgeDeath {
        spawn_on_death: bool,
        spawn_modifier: Ref,
    },
    Spawn {
        num_generations: u16,
        percentage_spawned: f32,
        min_to_spawn: u16,
        max_to_spawn: u16,
        speed_chaos: f32,
        direction_chaos: f32,
        life_span: f32,
        life_span_variation: f32,
    },
    Position,
    BoundUpdate {
        update_skip: u16,
    },
    LodModifier {
        begin_distance: f32,
        end_distance: f32,
        end_empty_distance: f32,
        end_fade_distance: f32,
    },
    Drag {
        parent: Ref,
        axis: Vec3,
        percentage: f32,
        range: f32,
        range_falloff: f32,
    },
    Gravity {
        gravity_object: Ref,
        axis: Vec3,
        decay: f32,
        strength: f32,
        force_type: u32,
        turbulence: f32,
        turbulence_scale: f32,
        world_aligned: bool,
    },
    Rotation {
        speed: f32,
        speed_variation: f32,
        angle: f32,
        angle_variation: f32,
        random_speed_sign: bool,
        random_axis: bool,
        axis: Vec3,
    },
    Bomb {
        bomb_object: Ref,
        axis: Vec3,
        decay: f32,
        delta_v: f32,
        decay_type: u32,
        symmetry_type: u32,
    },
    SimpleColor {
        fade_in: f32,
        fade_out: f32,
        color1_end: f32,
        color1_start: f32,
        color2_end: f32,
        color2_start: f32,
        colors: [[f32; 4]; 3],
    },
    Scale {
        scales: Vec<f32>,
    },
    SubTexture {
        start_frame: f32,
        start_frame_fudge: f32,
        end_frame: f32,
        loop_start_frame: f32,
        loop_start_frame_fudge: f32,
        frame_count: f32,
        frame_count_fudge: f32,
    },
    InheritVelocity {
        inherit_object: Ref,
        inherit_chance: f32,
        velocity_mult: f32,
        velocity_variation: f32,
    },
    StripUpdate {
        update_delta_time: f32,
    },
    RecycleBound {
        bound_offset: Vec3,
        bound_extent: Vec3,
        bound_object: Ref,
    },
    Wind {
        strength: f32,
    },
    HavokUpdate {
        nodes: Vec<Ref>,
        modifier: Ref,
    },
    ColliderManager {
        collider: Ref,
    },
    /// `NiPSysBoxEmitter`, `NiPSysCylinderEmitter`, `NiPSysSphereEmitter`
    /// and `NiPSysMeshEmitter`.
    Emitter {
        emitter: Box<Emitter>,
        /// The scene object defining the emission volume (volume emitters).
        emitter_object: Ref,
        shape: EmitterShape,
    },
}

/// An `NiPSysModifier` subclass.
#[derive(Debug, Clone, PartialEq)]
pub struct PSysModifier {
    pub type_name: String,
    pub name: Option<String>,
    pub order: u32,
    pub target: Ref,
    pub active: bool,
    pub kind: PSysKind,
}

/// `NiPSysPlanarCollider` / `NiPSysSphericalCollider`.
#[derive(Debug, Clone, PartialEq)]
pub struct PSysCollider {
    pub type_name: String,
    pub bounce: f32,
    pub spawn_on_collide: bool,
    pub die_on_collide: bool,
    pub spawn_modifier: Ref,
    pub parent: Ref,
    pub next_collider: Ref,
    pub collider_object: Ref,
    pub shape: ColliderShape,
}

/// Collider geometry.
#[derive(Debug, Clone, PartialEq)]
pub enum ColliderShape {
    Planar {
        width: f32,
        height: f32,
        x_axis: Vec3,
        y_axis: Vec3,
    },
    Spherical {
        radius: f32,
    },
}

/// `BSMasterParticleSystem`: a node owning several particle systems.
#[derive(Debug, Clone, PartialEq)]
pub struct MasterParticleSystem {
    pub node: NiNode,
    pub max_emitter_objects: u16,
    pub particle_systems: Vec<Ref>,
}

pub(crate) fn is_particle_system(t: &str) -> bool {
    matches!(
        t,
        "NiParticleSystem" | "BSStripParticleSystem" | "NiMeshParticleSystem"
    )
}

pub(crate) fn is_particle_data(t: &str) -> bool {
    matches!(t, "NiPSysData" | "BSStripPSysData" | "NiMeshPSysData")
}

pub(crate) fn is_modifier(t: &str) -> bool {
    matches!(
        t,
        "NiPSysAgeDeathModifier"
            | "NiPSysSpawnModifier"
            | "NiPSysPositionModifier"
            | "NiPSysBoundUpdateModifier"
            | "BSPSysLODModifier"
            | "NiPSysDragModifier"
            | "NiPSysGravityModifier"
            | "NiPSysRotationModifier"
            | "NiPSysBombModifier"
            | "BSPSysSimpleColorModifier"
            | "BSPSysScaleModifier"
            | "BSPSysSubTexModifier"
            | "BSPSysInheritVelocityModifier"
            | "BSPSysStripUpdateModifier"
            | "BSPSysRecycleBoundModifier"
            | "BSWindModifier"
            | "BSPSysHavokUpdateModifier"
            | "NiPSysColliderManager"
            | "NiPSysBoxEmitter"
            | "NiPSysCylinderEmitter"
            | "NiPSysSphereEmitter"
            | "NiPSysMeshEmitter"
    )
}

pub(crate) fn is_collider(t: &str) -> bool {
    matches!(t, "NiPSysPlanarCollider" | "NiPSysSphericalCollider")
}

pub(crate) fn parse_system(t: &str, r: &mut Reader, ctx: &Ctx) -> Result<ParticleSystem> {
    let av = AvObject::parse(r, ctx)?;
    let bound_center = r.vec3("bound center")?;
    let bound_radius = r.f32("bound radius")?;
    let skin = r.block_ref("skin instance")?;
    let shader_property = r.block_ref("shader property")?;
    let alpha_property = r.block_ref("alpha property")?;
    let vertex_desc = r.u64("vertex desc")?;
    let far_begin = r.u16("far begin")?;
    let far_end = r.u16("far end")?;
    let near_begin = r.u16("near begin")?;
    let near_end = r.u16("near end")?;
    let data = r.block_ref("particle data")?;
    let world_space = r.bool("world space")?;
    let modifiers = r.ref_list("modifiers")?;
    Ok(ParticleSystem {
        type_name: t.to_owned(),
        av,
        bound_center,
        bound_radius,
        skin,
        shader_property,
        alpha_property,
        vertex_desc,
        far_begin,
        far_end,
        near_begin,
        near_end,
        data,
        world_space,
        modifiers,
    })
}

pub(crate) fn parse_data(t: &str, r: &mut Reader) -> Result<ParticleData> {
    let group_id = r.i32("group id")?;
    let max_particles = r.u16("max particles")?;
    let keep_flags = r.u8("keep flags")?;
    let compress_flags = r.u8("compress flags")?;
    r.u8("has vertices")?;
    let data_flags = r.u16("data flags")?;
    let material_crc = r.u32("material crc")?;
    r.u8("has normals")?;
    let center = r.vec3("center")?;
    let radius = r.f32("radius")?;
    r.u8("has vertex colors")?;
    let consistency_flags = r.u16("consistency flags")?;
    let additional_data = r.block_ref("additional data")?;
    // The arrays these flags announce are not stored in SSE streams.
    let has_radii = r.bool("has radii")?;
    let num_active = r.u16("num active")?;
    let has_sizes = r.bool("has sizes")?;
    let has_rotations = r.bool("has rotations")?;
    let has_rotation_angles = r.bool("has rotation angles")?;
    let has_rotation_axes = r.bool("has rotation axes")?;
    let has_texture_indices = r.bool("has texture indices")?;
    let n = r.u32("num subtexture offsets")?;
    let n = r.count(n, 16, "subtexture offsets")?;
    let subtexture_offsets = (0..n)
        .map(|_| r.vec4("subtexture offset"))
        .collect::<Result<_>>()?;
    let aspect_ratio = r.f32("aspect ratio")?;
    let aspect_flags = r.u16("aspect flags")?;
    let speed_to_aspect_aspect2 = r.f32("speed to aspect aspect 2")?;
    let speed_to_aspect_speed1 = r.f32("speed to aspect speed 1")?;
    let speed_to_aspect_speed2 = r.f32("speed to aspect speed 2")?;
    let has_rotation_speeds = r.bool("has rotation speeds")?;
    let extra = match t {
        "BSStripPSysData" => ParticleDataExtra::Strip {
            max_point_count: r.u16("max point count")?,
            start_cap_width: r.f32("start cap width")?,
            end_cap_width: r.f32("end cap width")?,
            do_z_prepass: r.bool("do z prepass")?,
        },
        "NiMeshPSysData" => {
            let default_pool_size = r.u32("default pool size")?;
            let fill_pools_on_load = r.bool("fill pools on load")?;
            let n = r.u32("num generations")?;
            let n = r.count(n, 4, "generation pool sizes")?;
            let generation_pool_sizes = (0..n)
                .map(|_| r.u32("generation pool size"))
                .collect::<Result<_>>()?;
            ParticleDataExtra::Mesh {
                default_pool_size,
                fill_pools_on_load,
                generation_pool_sizes,
                particle_meshes: r.block_ref("particle meshes")?,
            }
        }
        _ => ParticleDataExtra::None,
    };
    Ok(ParticleData {
        type_name: t.to_owned(),
        group_id,
        max_particles,
        keep_flags,
        compress_flags,
        data_flags,
        material_crc,
        center,
        radius,
        consistency_flags,
        additional_data,
        num_active,
        has_radii,
        has_sizes,
        has_rotations,
        has_rotation_angles,
        has_rotation_axes,
        has_texture_indices,
        subtexture_offsets,
        aspect_ratio,
        aspect_flags,
        speed_to_aspect_aspect2,
        speed_to_aspect_speed1,
        speed_to_aspect_speed2,
        has_rotation_speeds,
        extra,
    })
}

fn parse_emitter(r: &mut Reader) -> Result<Emitter> {
    Ok(Emitter {
        speed: r.f32("speed")?,
        speed_variation: r.f32("speed variation")?,
        declination: r.f32("declination")?,
        declination_variation: r.f32("declination variation")?,
        planar_angle: r.f32("planar angle")?,
        planar_angle_variation: r.f32("planar angle variation")?,
        initial_color: r.vec4("initial color")?,
        initial_radius: r.f32("initial radius")?,
        radius_variation: r.f32("radius variation")?,
        life_span: r.f32("life span")?,
        life_span_variation: r.f32("life span variation")?,
    })
}

pub(crate) fn parse_modifier(t: &str, r: &mut Reader, ctx: &Ctx) -> Result<PSysModifier> {
    let name = ctx.string(r, "modifier name")?;
    let order = r.u32("order")?;
    let target = r.block_ref("target")?;
    let active = r.bool("active")?;
    let kind = match t {
        "NiPSysAgeDeathModifier" => PSysKind::AgeDeath {
            spawn_on_death: r.bool("spawn on death")?,
            spawn_modifier: r.block_ref("spawn modifier")?,
        },
        "NiPSysSpawnModifier" => PSysKind::Spawn {
            num_generations: r.u16("num spawn generations")?,
            percentage_spawned: r.f32("percentage spawned")?,
            min_to_spawn: r.u16("min num to spawn")?,
            max_to_spawn: r.u16("max num to spawn")?,
            speed_chaos: r.f32("spawn speed chaos")?,
            direction_chaos: r.f32("spawn direction chaos")?,
            life_span: r.f32("life span")?,
            life_span_variation: r.f32("life span variation")?,
        },
        "NiPSysPositionModifier" => PSysKind::Position,
        "NiPSysBoundUpdateModifier" => PSysKind::BoundUpdate {
            update_skip: r.u16("update skip")?,
        },
        "BSPSysLODModifier" => PSysKind::LodModifier {
            begin_distance: r.f32("lod begin distance")?,
            end_distance: r.f32("lod end distance")?,
            end_empty_distance: r.f32("lod end empty distance")?,
            end_fade_distance: r.f32("lod end fade distance")?,
        },
        "NiPSysDragModifier" => PSysKind::Drag {
            parent: r.block_ref("parent")?,
            axis: r.vec3("drag axis")?,
            percentage: r.f32("percentage")?,
            range: r.f32("range")?,
            range_falloff: r.f32("range falloff")?,
        },
        "NiPSysGravityModifier" => PSysKind::Gravity {
            gravity_object: r.block_ref("gravity object")?,
            axis: r.vec3("gravity axis")?,
            decay: r.f32("decay")?,
            strength: r.f32("strength")?,
            force_type: r.u32("force type")?,
            turbulence: r.f32("turbulence")?,
            turbulence_scale: r.f32("turbulence scale")?,
            world_aligned: r.bool("world aligned")?,
        },
        "NiPSysRotationModifier" => PSysKind::Rotation {
            speed: r.f32("rotation speed")?,
            speed_variation: r.f32("rotation speed variation")?,
            angle: r.f32("rotation angle")?,
            angle_variation: r.f32("rotation angle variation")?,
            random_speed_sign: r.bool("random rot speed sign")?,
            random_axis: r.bool("random axis")?,
            axis: r.vec3("axis")?,
        },
        "NiPSysBombModifier" => PSysKind::Bomb {
            bomb_object: r.block_ref("bomb object")?,
            axis: r.vec3("bomb axis")?,
            decay: r.f32("decay")?,
            delta_v: r.f32("delta v")?,
            decay_type: r.u32("decay type")?,
            symmetry_type: r.u32("symmetry type")?,
        },
        "BSPSysSimpleColorModifier" => PSysKind::SimpleColor {
            fade_in: r.f32("fade in percent")?,
            fade_out: r.f32("fade out percent")?,
            color1_end: r.f32("color 1 end percent")?,
            color1_start: r.f32("color 1 start percent")?,
            color2_end: r.f32("color 2 end percent")?,
            color2_start: r.f32("color 2 start percent")?,
            colors: [r.vec4("color 1")?, r.vec4("color 2")?, r.vec4("color 3")?],
        },
        "BSPSysScaleModifier" => {
            let n = r.u32("num scales")?;
            let n = r.count(n, 4, "scales")?;
            PSysKind::Scale {
                scales: (0..n).map(|_| r.f32("scale")).collect::<Result<_>>()?,
            }
        }
        "BSPSysSubTexModifier" => PSysKind::SubTexture {
            start_frame: r.f32("start frame")?,
            start_frame_fudge: r.f32("start frame fudge")?,
            end_frame: r.f32("end frame")?,
            loop_start_frame: r.f32("loop start frame")?,
            loop_start_frame_fudge: r.f32("loop start frame fudge")?,
            frame_count: r.f32("frame count")?,
            frame_count_fudge: r.f32("frame count fudge")?,
        },
        "BSPSysInheritVelocityModifier" => PSysKind::InheritVelocity {
            inherit_object: r.block_ref("inherit object")?,
            inherit_chance: r.f32("inherit chance")?,
            velocity_mult: r.f32("velocity mult")?,
            velocity_variation: r.f32("velocity variation")?,
        },
        "BSPSysStripUpdateModifier" => PSysKind::StripUpdate {
            update_delta_time: r.f32("update delta time")?,
        },
        "BSPSysRecycleBoundModifier" => PSysKind::RecycleBound {
            bound_offset: r.vec3("bound offset")?,
            bound_extent: r.vec3("bound extent")?,
            bound_object: r.block_ref("bound object")?,
        },
        "BSWindModifier" => PSysKind::Wind {
            strength: r.f32("strength")?,
        },
        "BSPSysHavokUpdateModifier" => PSysKind::HavokUpdate {
            nodes: r.ref_list("nodes")?,
            modifier: r.block_ref("modifier")?,
        },
        "NiPSysColliderManager" => PSysKind::ColliderManager {
            collider: r.block_ref("collider")?,
        },
        _ => {
            let emitter = Box::new(parse_emitter(r)?);
            let (emitter_object, shape) = match t {
                "NiPSysBoxEmitter" => (
                    r.block_ref("emitter object")?,
                    EmitterShape::Box {
                        width: r.f32("width")?,
                        height: r.f32("height")?,
                        depth: r.f32("depth")?,
                    },
                ),
                "NiPSysCylinderEmitter" => (
                    r.block_ref("emitter object")?,
                    EmitterShape::Cylinder {
                        radius: r.f32("radius")?,
                        height: r.f32("height")?,
                    },
                ),
                "NiPSysSphereEmitter" => (
                    r.block_ref("emitter object")?,
                    EmitterShape::Sphere {
                        radius: r.f32("radius")?,
                    },
                ),
                _ => {
                    let n = r.u32("num meshes")?;
                    let n = r.count(n, 4, "emitter meshes")?;
                    let meshes = (0..n)
                        .map(|_| r.block_ref("emitter mesh"))
                        .collect::<Result<_>>()?;
                    (
                        None,
                        EmitterShape::Mesh {
                            meshes,
                            initial_velocity_type: r.u32("initial velocity type")?,
                            emission_type: r.u32("emission type")?,
                            emission_axis: r.vec3("emission axis")?,
                        },
                    )
                }
            };
            PSysKind::Emitter {
                emitter,
                emitter_object,
                shape,
            }
        }
    };
    Ok(PSysModifier {
        type_name: t.to_owned(),
        name,
        order,
        target,
        active,
        kind,
    })
}

pub(crate) fn parse_collider(t: &str, r: &mut Reader) -> Result<PSysCollider> {
    let bounce = r.f32("bounce")?;
    let spawn_on_collide = r.bool("spawn on collide")?;
    let die_on_collide = r.bool("die on collide")?;
    let spawn_modifier = r.block_ref("spawn modifier")?;
    let parent = r.block_ref("parent")?;
    let next_collider = r.block_ref("next collider")?;
    let collider_object = r.block_ref("collider object")?;
    let shape = if t == "NiPSysPlanarCollider" {
        ColliderShape::Planar {
            width: r.f32("width")?,
            height: r.f32("height")?,
            x_axis: r.vec3("x axis")?,
            y_axis: r.vec3("y axis")?,
        }
    } else {
        ColliderShape::Spherical {
            radius: r.f32("radius")?,
        }
    };
    Ok(PSysCollider {
        type_name: t.to_owned(),
        bounce,
        spawn_on_collide,
        die_on_collide,
        spawn_modifier,
        parent,
        next_collider,
        collider_object,
        shape,
    })
}

pub(crate) fn parse_master(r: &mut Reader, ctx: &Ctx) -> Result<MasterParticleSystem> {
    let node = super::node::parse("NiNode", r, ctx)?;
    let max_emitter_objects = r.u16("max emitter objects")?;
    let particle_systems = r.ref_list("particle systems")?;
    Ok(MasterParticleSystem {
        node,
        max_emitter_objects,
        particle_systems,
    })
}
