//! Block types and the per-type dispatcher.

mod anim;
mod constraint;
mod extra;
mod havok;
mod keys;
mod legacy;
mod misc;
mod node;
mod object;
mod particle;
mod property;
mod shape;
mod skin;
mod vertex;

pub use anim::{
    AnimData, BlendInterpolator, BlendValue, ControlledBlock, Controller, ControllerKind,
    ControllerSequence, Interpolator, LagBone, Lightning, LookAtInterpolator, ObjectPalette,
    PathInterpolator, TimeController,
};
pub use constraint::{Breakable, Constraint, ConstraintKind, HingeFrame, RagdollFrame};
pub use extra::{DecalVectorBlock, ExtraData, ExtraValue, FurniturePosition};
pub use havok::{
    CmsBigTri, CmsChunk, CmsMaterial, CmsTransform, CollisionObject, CompressedMeshData,
    HavokFilter, HavokShape, MaterialMesh, RigidBody, ShapePhantom, motion,
};
pub use keys::{
    Key, KeyGroup, KeyTangents, KeyType, KeyValue, Quat, RotationKeys, TransformData,
    TransformSample, quat_mul, slerp, squad,
};
pub use legacy::{GeometryKind, NiGeometry, NiTriGeometryData};
pub use misc::{MultiBound, MultiBoundData, NiCamera};
pub use node::{NiNode, NodeKind};
pub use object::{AvObject, ObjectNet};
pub use particle::{
    ColliderShape, Emitter, EmitterShape, MasterParticleSystem, PSysCollider, PSysKind,
    PSysModifier, ParticleData, ParticleDataExtra, ParticleSystem,
};
pub use property::{
    BSEffectShaderProperty, BSLightingShaderProperty, BSShaderTextureSet, BSSkyShaderProperty,
    BSWaterShaderProperty, NiAlphaProperty, ShaderTypeData,
};
pub use shape::{BSTriShape, BoundingSphere, SegmentData, TriShapeKind};
pub use skin::{
    BodyPartInfo, BoneData, NiSkinData, NiSkinInstance, NiSkinPartition, SkinPartition,
};
pub use vertex::{VertexAttributes, VertexBuffer, VertexDesc};

use crate::error::{NifError, Result};
use crate::reader::Reader;

/// Parsing context shared by all blocks of one file.
pub(crate) struct Ctx<'a> {
    pub(crate) strings: &'a [String],
    pub(crate) bs_version: u32,
}

impl Ctx<'_> {
    /// Reads a string-table index and resolves it (`0xFFFFFFFF` = none).
    pub(crate) fn string(&self, r: &mut Reader, what: &'static str) -> Result<Option<String>> {
        let i = r.u32(what)?;
        if i == u32::MAX {
            return Ok(None);
        }
        self.strings
            .get(i as usize)
            .cloned()
            .map(Some)
            .ok_or(NifError::BadStringIndex(i))
    }
}

/// One decoded block. Payloads are boxed to keep the enum small.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// `NiNode` and its scene-graph subclasses (`BSFadeNode`, ...).
    Node(Box<NiNode>),
    /// `BSTriShape` and its subclasses.
    TriShape(Box<BSTriShape>),
    /// Legacy `NiTriShape` / `NiTriStrips` / `BSLODTriShape`.
    Geometry(Box<NiGeometry>),
    /// `NiTriShapeData` / `NiTriStripsData`.
    GeometryData(Box<NiTriGeometryData>),
    /// The `NiExtraData` family.
    ExtraData(Box<ExtraData>),
    /// `NiSkinInstance` / `BSDismemberSkinInstance`.
    SkinInstance(Box<NiSkinInstance>),
    SkinData(Box<NiSkinData>),
    SkinPartition(Box<NiSkinPartition>),
    LightingShader(Box<BSLightingShaderProperty>),
    EffectShader(Box<BSEffectShaderProperty>),
    SkyShader(Box<BSSkyShaderProperty>),
    WaterShader(Box<BSWaterShaderProperty>),
    TextureSet(Box<BSShaderTextureSet>),
    /// Any `NiTimeController` subclass, including `NiControllerManager`.
    Controller(Box<Controller>),
    /// Any interpolator.
    Interpolator(Box<Interpolator>),
    /// `NiFloatData` / `NiBoolData` / `NiPosData` / `NiTransformData`.
    AnimData(Box<AnimData>),
    /// `NiControllerSequence`.
    Sequence(Box<ControllerSequence>),
    /// `NiDefaultAVObjectPalette`.
    ObjectPalette(Box<ObjectPalette>),
    ParticleSystem(Box<ParticleSystem>),
    ParticleData(Box<ParticleData>),
    /// `NiPSysModifier` subclasses, emitters included.
    PSysModifier(Box<PSysModifier>),
    PSysCollider(Box<PSysCollider>),
    /// `BSMasterParticleSystem`.
    MasterParticleSystem(Box<MasterParticleSystem>),
    MultiBound(Box<MultiBound>),
    MultiBoundData(Box<MultiBoundData>),
    Camera(Box<NiCamera>),
    Alpha(Box<NiAlphaProperty>),
    /// `bhkCollisionObject` and subclasses (SSE streams).
    CollisionObject(Box<CollisionObject>),
    /// `bhkRigidBody` / `bhkRigidBodyT` (SSE streams).
    RigidBody(Box<RigidBody>),
    /// `bhkSimpleShapePhantom` (SSE streams).
    Phantom(Box<ShapePhantom>),
    /// Havok shapes (SSE streams).
    HavokShape(Box<HavokShape>),
    /// `bhkCompressedMeshShapeData` (SSE streams).
    CompressedMeshData(Box<CompressedMeshData>),
    /// `bhk*Constraint` and `bhkBallSocketConstraintChain` (SSE streams).
    Constraint(Box<Constraint>),
    /// `NiCollisionObject`, and Havok collision objects of older streams,
    /// kept raw.
    Collision {
        type_name: String,
        bytes: Vec<u8>,
    },
    /// Other Havok (`bhk*`) blocks (everything of older streams), kept
    /// raw.
    Havok {
        type_name: String,
        bytes: Vec<u8>,
    },
    /// A type this crate does not decode; skipped using the header block size.
    Unknown {
        type_name: String,
        bytes: Vec<u8>,
    },
}

impl Block {
    /// The scene-graph node data, if this block is a node.
    pub fn as_node(&self) -> Option<&NiNode> {
        NiNode::from_block(self)
    }
    /// The shape data, if this block is a `BSTriShape` (or subclass).
    pub fn as_tri_shape(&self) -> Option<&BSTriShape> {
        BSTriShape::from_block(self)
    }
    /// The `NiAVObject` part of nodes and shapes.
    pub fn av_object(&self) -> Option<&AvObject> {
        match self {
            Block::Node(n) => Some(&n.av),
            Block::TriShape(s) => Some(&s.av),
            Block::Geometry(g) => Some(&g.av),
            Block::ParticleSystem(p) => Some(&p.av),
            Block::MasterParticleSystem(m) => Some(&m.node.av),
            Block::Camera(c) => Some(&c.av),
            _ => None,
        }
    }
    /// `true` for [`Block::Unknown`].
    pub fn is_unknown(&self) -> bool {
        matches!(self, Block::Unknown { .. })
    }
}

/// Implemented by each typed block struct to enable [`crate::Nif::get`].
pub trait BlockKind: Sized {
    fn from_block(b: &Block) -> Option<&Self>;
}

macro_rules! block_kind {
    ($($ty:ty => $variant:ident),* $(,)?) => {$(
        impl BlockKind for $ty {
            fn from_block(b: &Block) -> Option<&Self> {
                match b {
                    Block::$variant(x) => Some(&**x),
                    _ => None,
                }
            }
        }
    )*};
}

block_kind! {
    NiNode => Node,
    BSTriShape => TriShape,
    NiGeometry => Geometry,
    NiTriGeometryData => GeometryData,
    ExtraData => ExtraData,
    NiSkinInstance => SkinInstance,
    NiSkinData => SkinData,
    NiSkinPartition => SkinPartition,
    BSLightingShaderProperty => LightingShader,
    BSEffectShaderProperty => EffectShader,
    BSShaderTextureSet => TextureSet,
    NiAlphaProperty => Alpha,
    BSSkyShaderProperty => SkyShader,
    BSWaterShaderProperty => WaterShader,
    Controller => Controller,
    Interpolator => Interpolator,
    AnimData => AnimData,
    ControllerSequence => Sequence,
    ObjectPalette => ObjectPalette,
    ParticleSystem => ParticleSystem,
    ParticleData => ParticleData,
    PSysModifier => PSysModifier,
    PSysCollider => PSysCollider,
    MasterParticleSystem => MasterParticleSystem,
    MultiBound => MultiBound,
    MultiBoundData => MultiBoundData,
    NiCamera => Camera,
    CollisionObject => CollisionObject,
    RigidBody => RigidBody,
    ShapePhantom => Phantom,
    HavokShape => HavokShape,
    CompressedMeshData => CompressedMeshData,
    Constraint => Constraint,
}

/// Decodes one block from exactly its declared bytes.
pub(crate) fn parse_block(type_name: &str, data: &[u8], base: usize, ctx: &Ctx) -> Result<Block> {
    let mut r = Reader::new(data, base);
    let opaque = |data: &[u8]| (type_name.to_owned(), data.to_vec());
    let sse = ctx.bs_version == 100;
    let block = if let Some(kind) = node::kind_for(type_name) {
        Block::Node(Box::new(node::parse(kind, &mut r, ctx)?))
    } else if let Some(kind) = shape::kind_for(type_name) {
        Block::TriShape(Box::new(shape::parse(kind, &mut r, ctx)?))
    } else if let Some(kind) = legacy::geometry_kind(type_name) {
        Block::Geometry(Box::new(legacy::parse_geometry(kind, &mut r, ctx)?))
    } else if matches!(type_name, "NiTriShapeData" | "NiTriStripsData") {
        Block::GeometryData(Box::new(legacy::parse_data(type_name, &mut r)?))
    } else if extra::is_extra(type_name) {
        Block::ExtraData(Box::new(extra::parse(type_name, &mut r, ctx)?))
    } else if anim::is_controller(type_name) {
        Block::Controller(Box::new(anim::parse_controller(type_name, &mut r, ctx)?))
    } else if anim::is_interpolator(type_name) {
        Block::Interpolator(Box::new(anim::parse_interpolator(type_name, &mut r, ctx)?))
    } else if particle::is_particle_system(type_name) {
        Block::ParticleSystem(Box::new(particle::parse_system(type_name, &mut r, ctx)?))
    } else if particle::is_particle_data(type_name) {
        Block::ParticleData(Box::new(particle::parse_data(type_name, &mut r)?))
    } else if particle::is_modifier(type_name) {
        Block::PSysModifier(Box::new(particle::parse_modifier(type_name, &mut r, ctx)?))
    } else if particle::is_collider(type_name) {
        Block::PSysCollider(Box::new(particle::parse_collider(type_name, &mut r)?))
    } else if sse && havok::is_collision_object(type_name) {
        Block::CollisionObject(Box::new(havok::parse_collision_object(type_name, &mut r)?))
    } else if sse && havok::is_shape(type_name) {
        Block::HavokShape(Box::new(havok::parse_shape(type_name, &mut r)?))
    } else if sse && matches!(type_name, "bhkRigidBody" | "bhkRigidBodyT") {
        Block::RigidBody(Box::new(havok::parse_rigid_body(type_name, &mut r)?))
    } else if sse && type_name == "bhkSimpleShapePhantom" {
        Block::Phantom(Box::new(havok::parse_phantom(&mut r)?))
    } else if sse && type_name == "bhkCompressedMeshShapeData" {
        Block::CompressedMeshData(Box::new(havok::parse_compressed_mesh_data(&mut r)?))
    } else if sse && constraint::is_constraint(type_name) {
        Block::Constraint(Box::new(constraint::parse_constraint(type_name, &mut r)?))
    } else {
        match type_name {
            "NiFloatData" | "NiBoolData" | "NiPosData" | "NiTransformData" => {
                Block::AnimData(Box::new(anim::parse_anim_data(type_name, &mut r)?))
            }
            "NiControllerSequence" => Block::Sequence(Box::new(anim::parse_sequence(&mut r, ctx)?)),
            "NiDefaultAVObjectPalette" => {
                Block::ObjectPalette(Box::new(anim::parse_palette(&mut r)?))
            }
            "BSMasterParticleSystem" => {
                Block::MasterParticleSystem(Box::new(particle::parse_master(&mut r, ctx)?))
            }
            "BSMultiBound" => Block::MultiBound(Box::new(misc::parse_multi_bound(&mut r)?)),
            "BSMultiBoundAABB" | "BSMultiBoundOBB" => {
                Block::MultiBoundData(Box::new(misc::parse_multi_bound_data(type_name, &mut r)?))
            }
            "NiCamera" => Block::Camera(Box::new(misc::parse_camera(&mut r, ctx)?)),
            "BSSkyShaderProperty" => Block::SkyShader(Box::new(property::parse_sky(&mut r, ctx)?)),
            "BSWaterShaderProperty" => {
                Block::WaterShader(Box::new(property::parse_water(&mut r, ctx)?))
            }
            "NiSkinInstance" | "BSDismemberSkinInstance" => {
                Block::SkinInstance(Box::new(skin::parse_instance(type_name, &mut r)?))
            }
            "NiSkinData" => Block::SkinData(Box::new(skin::parse_data(&mut r)?)),
            "NiSkinPartition" => {
                Block::SkinPartition(Box::new(skin::parse_partition(&mut r, ctx)?))
            }
            "BSLightingShaderProperty" => {
                Block::LightingShader(Box::new(property::parse_lighting(&mut r, ctx)?))
            }
            "BSEffectShaderProperty" => {
                Block::EffectShader(Box::new(property::parse_effect(&mut r, ctx)?))
            }
            "BSShaderTextureSet" => {
                Block::TextureSet(Box::new(property::parse_texture_set(&mut r)?))
            }
            "NiAlphaProperty" => Block::Alpha(Box::new(property::parse_alpha(&mut r, ctx)?)),
            t if t.ends_with("CollisionObject") => {
                let (type_name, bytes) = opaque(data);
                return Ok(Block::Collision { type_name, bytes });
            }
            t if t.starts_with("bhk") => {
                let (type_name, bytes) = opaque(data);
                return Ok(Block::Havok { type_name, bytes });
            }
            _ => {
                let (type_name, bytes) = opaque(data);
                return Ok(Block::Unknown { type_name, bytes });
            }
        }
    };
    if r.remaining() != 0 {
        return Err(NifError::BlockSizeMismatch {
            block: 0,
            type_name: type_name.to_owned(),
            declared: data.len(),
            parsed: r.pos(),
        });
    }
    Ok(block)
}
