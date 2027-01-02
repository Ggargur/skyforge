//! Controllers, interpolators, key data blocks, controller sequences and
//! the controller manager.

use super::Ctx;
use super::keys::{
    KeyGroup, Quat, TransformData, TransformSample, parse_transform_data, read_group,
};
use crate::error::{NifError, Result};
use crate::math::Vec3;
use crate::reader::{Reader, Ref};

/// The `NiTimeController` fields shared by every controller.
#[derive(Debug, Clone, PartialEq)]
pub struct TimeController {
    pub next: Ref,
    pub flags: u16,
    pub frequency: f32,
    pub phase: f32,
    pub start_time: f32,
    pub stop_time: f32,
    /// The controlled object.
    pub target: Ref,
}

impl TimeController {
    fn parse(r: &mut Reader) -> Result<TimeController> {
        Ok(TimeController {
            next: r.block_ref("next controller")?,
            flags: r.u16("controller flags")?,
            frequency: r.f32("frequency")?,
            phase: r.f32("phase")?,
            start_time: r.f32("start time")?,
            stop_time: r.f32("stop time")?,
            target: r.block_ref("controller target")?,
        })
    }
}

/// A `bsLagBone` controller's parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct LagBone {
    pub linear_velocity: f32,
    pub linear_rotation: f32,
    pub maximum_distance: f32,
}

/// `BSProceduralLightningController` parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct Lightning {
    /// Generation, mutation, subdivision, branch count, branch variation,
    /// length, length variation, width, arc offset.
    pub interpolators: [Ref; 9],
    pub subdivisions: u16,
    pub num_branches: u16,
    pub num_branches_variation: u16,
    pub length: f32,
    pub length_variation: f32,
    pub width: f32,
    pub child_width_mult: f32,
    pub arc_offset: f32,
    pub fade_main_bolt: bool,
    pub fade_child_bolts: bool,
    pub animate_arc_offset: bool,
    pub shader_property: Ref,
}

/// Subclass-specific controller data.
#[derive(Debug, Clone, PartialEq)]
pub enum ControllerKind {
    /// `NiTransformController`.
    Transform,
    /// `NiVisController`.
    Visibility,
    /// `NiAlphaController`.
    Alpha,
    /// `BSNiAlphaPropertyTestRefController`.
    AlphaTestRef,
    /// `BSEffectShaderPropertyFloatController` and
    /// `BSLightingShaderPropertyFloatController`; `variable` is the
    /// controlled-variable enum value.
    ShaderFloat { variable: u32 },
    /// `BSEffectShaderPropertyColorController` and
    /// `BSLightingShaderPropertyColorController`; `color` is the
    /// controlled-colour enum value.
    ShaderColor { color: u32 },
    /// `NiFloatExtraDataController`.
    FloatExtraData { extra_data_name: Option<String> },
    /// The `NiPSysModifierCtlr` family (`NiPSysModifierActiveCtlr`,
    /// `NiPSysEmitterSpeedCtlr`, `NiPSysGravityStrengthCtlr`, ...).
    PSysModifier { modifier_name: Option<String> },
    /// `NiPSysEmitterCtlr` and `BSPSysMultiTargetEmitterCtlr`.
    PSysEmitter {
        modifier_name: Option<String>,
        visibility_interpolator: Ref,
        /// `(max emitters, master particle system)`, multi-target only.
        multi_target: Option<(u16, Ref)>,
    },
    /// `NiPSysUpdateCtlr`.
    PSysUpdate,
    /// `NiMultiTargetTransformController`.
    MultiTargetTransform { extra_targets: Vec<Ref> },
    /// `NiControllerManager`.
    Manager {
        cumulative: bool,
        sequences: Vec<Ref>,
        object_palette: Ref,
    },
    /// `BSLagBoneController`.
    LagBone(LagBone),
    /// `BSFrustumFOVController`.
    FrustumFov,
    /// `BSProceduralLightningController`.
    Lightning(Box<Lightning>),
    /// `NiBSBoneLODController`: LOD level, LOD count and node groups.
    BoneLod {
        lod: u32,
        num_lods: u32,
        node_groups: Vec<Vec<Ref>>,
    },
}

/// Any `NiTimeController` subclass.
#[derive(Debug, Clone, PartialEq)]
pub struct Controller {
    /// The block type name as stored in the file.
    pub type_name: String,
    pub base: TimeController,
    /// The driving interpolator (single-interpolator controllers).
    pub interpolator: Ref,
    pub kind: ControllerKind,
}

/// Block type names handled by [`parse_controller`].
pub(crate) fn is_controller(t: &str) -> bool {
    matches!(
        t,
        "NiTransformController"
            | "NiVisController"
            | "NiAlphaController"
            | "BSNiAlphaPropertyTestRefController"
            | "BSEffectShaderPropertyFloatController"
            | "BSLightingShaderPropertyFloatController"
            | "BSEffectShaderPropertyColorController"
            | "BSLightingShaderPropertyColorController"
            | "NiFloatExtraDataController"
            | "NiPSysModifierActiveCtlr"
            | "NiPSysEmitterSpeedCtlr"
            | "NiPSysGravityStrengthCtlr"
            | "NiPSysEmitterInitialRadiusCtlr"
            | "NiPSysEmitterLifeSpanCtlr"
            | "NiPSysEmitterDeclinationCtlr"
            | "NiPSysEmitterPlanarAngleCtlr"
            | "NiPSysInitialRotSpeedCtlr"
            | "NiPSysEmitterCtlr"
            | "BSPSysMultiTargetEmitterCtlr"
            | "NiPSysUpdateCtlr"
            | "NiMultiTargetTransformController"
            | "NiControllerManager"
            | "BSLagBoneController"
            | "BSFrustumFOVController"
            | "BSProceduralLightningController"
            | "NiBSBoneLODController"
    )
}

pub(crate) fn parse_controller(t: &str, r: &mut Reader, ctx: &Ctx) -> Result<Controller> {
    let base = TimeController::parse(r)?;
    let mut interpolator = None;
    let kind = match t {
        "NiTransformController" => {
            interpolator = r.block_ref("interpolator")?;
            ControllerKind::Transform
        }
        "NiVisController" => {
            interpolator = r.block_ref("interpolator")?;
            ControllerKind::Visibility
        }
        "NiAlphaController" => {
            interpolator = r.block_ref("interpolator")?;
            ControllerKind::Alpha
        }
        "BSNiAlphaPropertyTestRefController" => {
            interpolator = r.block_ref("interpolator")?;
            ControllerKind::AlphaTestRef
        }
        "BSEffectShaderPropertyFloatController" | "BSLightingShaderPropertyFloatController" => {
            interpolator = r.block_ref("interpolator")?;
            ControllerKind::ShaderFloat {
                variable: r.u32("controlled variable")?,
            }
        }
        "BSEffectShaderPropertyColorController" | "BSLightingShaderPropertyColorController" => {
            interpolator = r.block_ref("interpolator")?;
            ControllerKind::ShaderColor {
                color: r.u32("controlled color")?,
            }
        }
        "NiFloatExtraDataController" => {
            interpolator = r.block_ref("interpolator")?;
            ControllerKind::FloatExtraData {
                extra_data_name: ctx.string(r, "extra data name")?,
            }
        }
        "NiPSysEmitterCtlr" | "BSPSysMultiTargetEmitterCtlr" => {
            interpolator = r.block_ref("interpolator")?;
            let modifier_name = ctx.string(r, "modifier name")?;
            let visibility_interpolator = r.block_ref("visibility interpolator")?;
            let multi_target = if t == "BSPSysMultiTargetEmitterCtlr" {
                Some((
                    r.u16("max emitters")?,
                    r.block_ref("master particle system")?,
                ))
            } else {
                None
            };
            ControllerKind::PSysEmitter {
                modifier_name,
                visibility_interpolator,
                multi_target,
            }
        }
        "NiPSysUpdateCtlr" => ControllerKind::PSysUpdate,
        "NiMultiTargetTransformController" => {
            let n = u32::from(r.u16("num extra targets")?);
            let n = r.count(n, 4, "extra targets")?;
            ControllerKind::MultiTargetTransform {
                extra_targets: (0..n)
                    .map(|_| r.block_ref("extra target"))
                    .collect::<Result<_>>()?,
            }
        }
        "NiControllerManager" => ControllerKind::Manager {
            cumulative: r.bool("cumulative")?,
            sequences: r.ref_list("controller sequences")?,
            object_palette: r.block_ref("object palette")?,
        },
        "BSLagBoneController" => ControllerKind::LagBone(LagBone {
            linear_velocity: r.f32("linear velocity")?,
            linear_rotation: r.f32("linear rotation")?,
            maximum_distance: r.f32("maximum distance")?,
        }),
        "BSFrustumFOVController" => {
            interpolator = r.block_ref("interpolator")?;
            ControllerKind::FrustumFov
        }
        "BSProceduralLightningController" => {
            let mut interpolators = [None; 9];
            for slot in &mut interpolators {
                *slot = r.block_ref("lightning interpolator")?;
            }
            // The controller's `interpolator` is the first (generation) one.
            interpolator = interpolators[0];
            ControllerKind::Lightning(Box::new(Lightning {
                interpolators,
                subdivisions: r.u16("subdivisions")?,
                num_branches: r.u16("num branches")?,
                num_branches_variation: r.u16("num branches variation")?,
                length: r.f32("length")?,
                length_variation: r.f32("length variation")?,
                width: r.f32("width")?,
                child_width_mult: r.f32("child width mult")?,
                arc_offset: r.f32("arc offset")?,
                fade_main_bolt: r.bool("fade main bolt")?,
                fade_child_bolts: r.bool("fade child bolts")?,
                animate_arc_offset: r.bool("animate arc offset")?,
                shader_property: r.block_ref("shader property")?,
            }))
        }
        "NiBSBoneLODController" => {
            let lod = r.u32("lod")?;
            let num_lods = r.u32("num lods")?;
            r.u32("num node groups")?;
            let n = r.count(num_lods, 4, "node groups")?;
            let node_groups = (0..n)
                .map(|_| r.ref_list("node group"))
                .collect::<Result<_>>()?;
            ControllerKind::BoneLod {
                lod,
                num_lods,
                node_groups,
            }
        }
        // NiPSysModifierCtlr family.
        _ => {
            interpolator = r.block_ref("interpolator")?;
            ControllerKind::PSysModifier {
                modifier_name: ctx.string(r, "modifier name")?,
            }
        }
    };
    Ok(Controller {
        type_name: t.to_owned(),
        base,
        interpolator,
        kind,
    })
}

// ---- key data blocks -------------------------------------------------------

/// `NiFloatData`, `NiBoolData`, `NiPosData` and `NiTransformData`.
#[derive(Debug, Clone, PartialEq)]
pub enum AnimData {
    Float(KeyGroup<f32>),
    Bool(KeyGroup<bool>),
    Pos(KeyGroup<Vec3>),
    Transform(TransformData),
}

pub(crate) fn parse_anim_data(t: &str, r: &mut Reader) -> Result<AnimData> {
    Ok(match t {
        "NiFloatData" => AnimData::Float(read_group(r)?),
        "NiBoolData" => AnimData::Bool(read_group(r)?),
        "NiPosData" => AnimData::Pos(read_group(r)?),
        _ => AnimData::Transform(parse_transform_data(r)?),
    })
}

// ---- interpolators -----------------------------------------------------------

/// The value an `NiBlend*Interpolator` carries.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BlendValue {
    Float(f32),
    Bool(bool),
    Point3(Vec3),
}

/// `NiBlendInterpolator` state as stored (controller-managed in vanilla).
#[derive(Debug, Clone, PartialEq)]
pub struct BlendInterpolator {
    pub flags: u8,
    pub array_size: u8,
    pub weight_threshold: f32,
    pub value: BlendValue,
}

/// `NiPathInterpolator`.
#[derive(Debug, Clone, PartialEq)]
pub struct PathInterpolator {
    pub flags: u16,
    pub bank_direction: i32,
    pub max_bank_angle: f32,
    pub smoothing: f32,
    pub follow_axis: u16,
    pub path_data: Ref,
    pub percent_data: Ref,
}

/// `NiLookAtInterpolator`.
#[derive(Debug, Clone, PartialEq)]
pub struct LookAtInterpolator {
    pub flags: u16,
    pub look_at: Ref,
    pub look_at_name: Option<String>,
    pub translation: Vec3,
    pub rotation: Quat,
    pub scale: f32,
    pub translation_interpolator: Ref,
    pub roll_interpolator: Ref,
    pub scale_interpolator: Ref,
}

/// Any interpolator block.
#[derive(Debug, Clone, PartialEq)]
pub enum Interpolator {
    /// `NiTransformInterpolator`: a pose plus optional `NiTransformData`.
    Transform {
        translation: Vec3,
        rotation: Quat,
        scale: f32,
        data: Ref,
    },
    /// `NiFloatInterpolator` (data is `NiFloatData`).
    Float {
        value: f32,
        data: Ref,
    },
    /// `NiBoolInterpolator` / `NiBoolTimelineInterpolator`.
    Bool {
        value: bool,
        data: Ref,
    },
    /// `NiPoint3Interpolator` (data is `NiPosData`).
    Point3 {
        value: Vec3,
        data: Ref,
    },
    /// `NiBlendFloatInterpolator`, `NiBlendBoolInterpolator`, `NiBlendPoint3Interpolator`.
    Blend(BlendInterpolator),
    Path(PathInterpolator),
    LookAt(Box<LookAtInterpolator>),
}

/// Value written by the engine for "this channel is not set".
fn is_invalid(v: f32) -> bool {
    v <= -f32::MAX || v.is_nan()
}

impl Interpolator {
    /// Float channel at time `t`: the keys of `data` if any, else the
    /// static value (`None` when that is the "unset" sentinel).
    pub fn float_at(&self, data: Option<&AnimData>, t: f32) -> Option<f32> {
        let Interpolator::Float { value, .. } = self else {
            return None;
        };
        if let Some(AnimData::Float(g)) = data
            && let Some(v) = g.evaluate(t)
        {
            return Some(v);
        }
        (!is_invalid(*value)).then_some(*value)
    }

    /// Boolean channel at time `t` (steps between keys).
    pub fn bool_at(&self, data: Option<&AnimData>, t: f32) -> Option<bool> {
        let Interpolator::Bool { value, .. } = self else {
            return None;
        };
        if let Some(AnimData::Bool(g)) = data
            && let Some(v) = g.evaluate(t)
        {
            return Some(v);
        }
        Some(*value)
    }

    /// Point3 channel at time `t`.
    pub fn point3_at(&self, data: Option<&AnimData>, t: f32) -> Option<Vec3> {
        let Interpolator::Point3 { value, .. } = self else {
            return None;
        };
        if let Some(AnimData::Pos(g)) = data
            && let Some(v) = g.evaluate(t)
        {
            return Some(v);
        }
        (!value.iter().any(|x| is_invalid(*x))).then_some(*value)
    }

    /// Transform channels at time `t`; channels without keys fall back to
    /// the static pose, or `None` when that is the "unset" sentinel.
    pub fn transform_at(&self, data: Option<&AnimData>, t: f32) -> Option<TransformSample> {
        let Interpolator::Transform {
            translation,
            rotation,
            scale,
            ..
        } = self
        else {
            return None;
        };
        let keyed = match data {
            Some(AnimData::Transform(d)) => d.evaluate(t),
            _ => TransformSample {
                translation: None,
                rotation: None,
                scale: None,
            },
        };
        Some(TransformSample {
            translation: keyed
                .translation
                .or_else(|| (!translation.iter().any(|x| is_invalid(*x))).then_some(*translation)),
            rotation: keyed
                .rotation
                .or_else(|| (!rotation.iter().any(|x| is_invalid(*x))).then_some(*rotation)),
            scale: keyed
                .scale
                .or_else(|| (!is_invalid(*scale)).then_some(*scale)),
        })
    }
}

pub(crate) fn is_interpolator(t: &str) -> bool {
    matches!(
        t,
        "NiTransformInterpolator"
            | "NiFloatInterpolator"
            | "NiBoolInterpolator"
            | "NiBoolTimelineInterpolator"
            | "NiPoint3Interpolator"
            | "NiBlendFloatInterpolator"
            | "NiBlendBoolInterpolator"
            | "NiBlendPoint3Interpolator"
            | "NiPathInterpolator"
            | "NiLookAtInterpolator"
    )
}

pub(crate) fn parse_interpolator(t: &str, r: &mut Reader, ctx: &Ctx) -> Result<Interpolator> {
    Ok(match t {
        "NiTransformInterpolator" => Interpolator::Transform {
            translation: r.vec3("translation")?,
            rotation: r.vec4("rotation")?,
            scale: r.f32("scale")?,
            data: r.block_ref("transform data")?,
        },
        "NiFloatInterpolator" => Interpolator::Float {
            value: r.f32("value")?,
            data: r.block_ref("float data")?,
        },
        "NiBoolInterpolator" | "NiBoolTimelineInterpolator" => Interpolator::Bool {
            value: r.bool("value")?,
            data: r.block_ref("bool data")?,
        },
        "NiPoint3Interpolator" => Interpolator::Point3 {
            value: r.vec3("value")?,
            data: r.block_ref("pos data")?,
        },
        "NiPathInterpolator" => Interpolator::Path(PathInterpolator {
            flags: r.u16("path flags")?,
            bank_direction: r.i32("bank direction")?,
            max_bank_angle: r.f32("max bank angle")?,
            smoothing: r.f32("smoothing")?,
            follow_axis: r.u16("follow axis")?,
            path_data: r.block_ref("path data")?,
            percent_data: r.block_ref("percent data")?,
        }),
        "NiLookAtInterpolator" => Interpolator::LookAt(Box::new(LookAtInterpolator {
            flags: r.u16("look at flags")?,
            look_at: r.block_ref("look at")?,
            look_at_name: ctx.string(r, "look at name")?,
            translation: r.vec3("translation")?,
            rotation: r.vec4("rotation")?,
            scale: r.f32("scale")?,
            translation_interpolator: r.block_ref("translation interpolator")?,
            roll_interpolator: r.block_ref("roll interpolator")?,
            scale_interpolator: r.block_ref("scale interpolator")?,
        })),
        _ => {
            let flags = r.u8("blend flags")?;
            // Bit 0: the controller manager owns the blend items, so the
            // item array and bookkeeping are not stored. Vanilla only
            // contains managed interpolators.
            if flags & 1 == 0 {
                return Err(NifError::Invalid {
                    what: "unmanaged blend interpolator",
                    value: u64::from(flags),
                });
            }
            let array_size = r.u8("blend array size")?;
            let weight_threshold = r.f32("weight threshold")?;
            let value = match t {
                "NiBlendFloatInterpolator" => BlendValue::Float(r.f32("value")?),
                "NiBlendBoolInterpolator" => BlendValue::Bool(r.bool("value")?),
                _ => BlendValue::Point3(r.vec3("value")?),
            };
            Interpolator::Blend(BlendInterpolator {
                flags,
                array_size,
                weight_threshold,
                value,
            })
        }
    })
}

// ---- sequences and palettes -----------------------------------------------------

/// One animated channel of a [`ControllerSequence`].
#[derive(Debug, Clone, PartialEq)]
pub struct ControlledBlock {
    pub interpolator: Ref,
    pub controller: Ref,
    pub priority: u8,
    /// Name of the animated node.
    pub node_name: Option<String>,
    pub property_type: Option<String>,
    pub controller_type: Option<String>,
    pub controller_id: Option<String>,
    pub interpolator_id: Option<String>,
}

/// `NiControllerSequence`: one named animation.
#[derive(Debug, Clone, PartialEq)]
pub struct ControllerSequence {
    pub name: Option<String>,
    pub blocks: Vec<ControlledBlock>,
    pub weight: f32,
    /// `NiTextKeyExtraData`.
    pub text_keys: Ref,
    /// 0 loop, 1 reverse, 2 clamp.
    pub cycle_type: u32,
    pub frequency: f32,
    pub start_time: f32,
    pub stop_time: f32,
    pub manager: Ref,
    pub accum_root_name: Option<String>,
    pub anim_notes: Vec<Ref>,
}

pub(crate) fn parse_sequence(r: &mut Reader, ctx: &Ctx) -> Result<ControllerSequence> {
    let name = ctx.string(r, "sequence name")?;
    let n = r.u32("num controlled blocks")?;
    r.u32("array grow by")?;
    let n = r.count(n, 29, "controlled blocks")?;
    let blocks = (0..n)
        .map(|_| {
            Ok(ControlledBlock {
                interpolator: r.block_ref("interpolator")?,
                controller: r.block_ref("controller")?,
                priority: r.u8("priority")?,
                node_name: ctx.string(r, "node name")?,
                property_type: ctx.string(r, "property type")?,
                controller_type: ctx.string(r, "controller type")?,
                controller_id: ctx.string(r, "controller id")?,
                interpolator_id: ctx.string(r, "interpolator id")?,
            })
        })
        .collect::<Result<_>>()?;
    let weight = r.f32("weight")?;
    let text_keys = r.block_ref("text keys")?;
    let cycle_type = r.u32("cycle type")?;
    let frequency = r.f32("frequency")?;
    let start_time = r.f32("start time")?;
    let stop_time = r.f32("stop time")?;
    let manager = r.block_ref("manager")?;
    let accum_root_name = ctx.string(r, "accum root name")?;
    let notes = u32::from(r.u16("num anim notes")?);
    let notes = r.count(notes, 4, "anim notes")?;
    let anim_notes = (0..notes)
        .map(|_| r.block_ref("anim note"))
        .collect::<Result<_>>()?;
    Ok(ControllerSequence {
        name,
        blocks,
        weight,
        text_keys,
        cycle_type,
        frequency,
        start_time,
        stop_time,
        manager,
        accum_root_name,
        anim_notes,
    })
}

/// `NiDefaultAVObjectPalette`: named scene objects an animation may target.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectPalette {
    pub scene: Ref,
    pub objects: Vec<(String, Ref)>,
}

pub(crate) fn parse_palette(r: &mut Reader) -> Result<ObjectPalette> {
    let scene = r.block_ref("scene")?;
    let n = r.u32("num objects")?;
    let n = r.count(n, 8, "palette objects")?;
    let objects = (0..n)
        .map(|_| Ok((r.sized_string("object name")?, r.block_ref("object")?)))
        .collect::<Result<_>>()?;
    Ok(ObjectPalette { scene, objects })
}
