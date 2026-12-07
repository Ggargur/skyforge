//! Havok constraints (`bhk*Constraint`) of SSE files (Bethesda stream 100,
//! Havok 2010 layouts), after niftools `nif.xml`: `bhkConstraintCInfo`
//! (the two entities), then the constraint's own construction info. Pivots
//! and axes are in the space of their entity's rigid body, in Havok units.
//!
//! `bhkMalleableConstraint` and `bhkBreakableConstraint` wrap another
//! constraint; [`Constraint`] keeps the wrapped one as its
//! [`Constraint::kind`] and the wrapper's values beside it.

use crate::error::{NifError, Result};
use crate::reader::{Reader, Ref};

/// `hkConstraintType` values of `bhkWrappedConstraintData` and
/// `bhkMalleableConstraintCInfo`.
mod kind {
    pub const BALL_AND_SOCKET: u32 = 0;
    pub const HINGE: u32 = 1;
    pub const LIMITED_HINGE: u32 = 2;
    pub const PRISMATIC: u32 = 6;
    pub const RAGDOLL: u32 = 7;
    pub const STIFF_SPRING: u32 = 8;
    pub const MALLEABLE: u32 = 13;
}

/// A hinge's frame in one body: its axis, the two perpendicular axes
/// (zero angle and positive direction) and its pivot. `w` unused.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct HingeFrame {
    pub axis: [f32; 4],
    pub perp1: [f32; 4],
    pub perp2: [f32; 4],
    pub pivot: [f32; 4],
}

/// A ragdoll joint's frame in one body (Havok 2010 order).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RagdollFrame {
    /// The cone's axis.
    pub twist: [f32; 4],
    /// The plane's normal (orthogonal to `twist`).
    pub plane: [f32; 4],
    pub motor: [f32; 4],
    pub pivot: [f32; 4],
}

/// What a constraint holds between its two bodies.
#[derive(Debug, Clone, PartialEq)]
pub enum ConstraintKind {
    /// Pivot A of body A stays on pivot B of body B.
    BallAndSocket {
        pivot_a: [f32; 4],
        pivot_b: [f32; 4],
    },
    /// A free hinge.
    Hinge { a: HingeFrame, b: HingeFrame },
    /// A hinge between `min_angle` and `max_angle` (radians) from `perp1`.
    LimitedHinge {
        a: HingeFrame,
        b: HingeFrame,
        min_angle: f32,
        max_angle: f32,
        max_friction: f32,
        /// `hkMotorType` (0: none).
        motor: u8,
    },
    /// A cone around the twist axis, cut by the plane cones, with a twist
    /// range. Angles in radians.
    Ragdoll {
        a: RagdollFrame,
        b: RagdollFrame,
        cone_max_angle: f32,
        plane_min_angle: f32,
        plane_max_angle: f32,
        twist_min_angle: f32,
        twist_max_angle: f32,
        max_friction: f32,
        motor: u8,
    },
    /// A rail along `sliding` between the distances.
    Prismatic {
        /// Sliding, rotation, plane and pivot of A, then of B.
        a: [[f32; 4]; 4],
        b: [[f32; 4]; 4],
        min_distance: f32,
        max_distance: f32,
        friction: f32,
        motor: u8,
    },
    /// The pivots stay `length` apart.
    StiffSpring {
        pivot_a: [f32; 4],
        pivot_b: [f32; 4],
        length: f32,
    },
    /// `bhkBallSocketConstraintChain`: consecutive entities joined by ball
    /// and socket pivots (`(A in entity i, B in entity i + 1)`).
    Chain {
        entities: Vec<Ref>,
        pivots: Vec<([f32; 4], [f32; 4])>,
        tau: f32,
        damping: f32,
    },
}

/// `bhkBreakableConstraint`'s values.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Breakable {
    /// The larger, the harder to break.
    pub threshold: f32,
    pub remove_when_broken: bool,
}

/// A `bhk*Constraint` block.
#[derive(Debug, Clone, PartialEq)]
pub struct Constraint {
    pub type_name: String,
    /// The two rigid bodies (`bhkConstraintCInfo`).
    pub entity_a: Ref,
    pub entity_b: Ref,
    /// `ConstraintPriority` (1: PSI, 3: TOI).
    pub priority: u32,
    pub kind: ConstraintKind,
    /// `bhkMalleableConstraint`'s strength (softens the constraint).
    pub strength: Option<f32>,
    pub breakable: Option<Breakable>,
}

/// Whether `t` is a constraint this module decodes.
pub(crate) fn is_constraint(t: &str) -> bool {
    matches!(
        t,
        "bhkBallAndSocketConstraint"
            | "bhkHingeConstraint"
            | "bhkLimitedHingeConstraint"
            | "bhkRagdollConstraint"
            | "bhkPrismaticConstraint"
            | "bhkStiffSpringConstraint"
            | "bhkMalleableConstraint"
            | "bhkBreakableConstraint"
            | "bhkBallSocketConstraintChain"
    )
}

/// `bhkConstraintCInfo`: entity count (always 2), the entities, priority.
fn cinfo(r: &mut Reader) -> Result<(Ref, Ref, u32)> {
    r.u32("constraint entities")?;
    let a = r.block_ref("entity a")?;
    let b = r.block_ref("entity b")?;
    let priority = r.u32("constraint priority")?;
    Ok((a, b, priority))
}

/// `bhkConstraintMotorCInfo`: the motor type and its (skipped) values.
fn motor(r: &mut Reader) -> Result<u8> {
    let t = r.u8("motor type")?;
    let size = match t {
        0 => 0,
        1 => 25,
        2 => 18,
        3 => 17,
        _ => {
            return Err(NifError::Invalid {
                what: "motor type",
                value: t.into(),
            });
        }
    };
    r.bytes(size, "motor")?;
    Ok(t)
}

fn hinge_frame(r: &mut Reader) -> Result<HingeFrame> {
    Ok(HingeFrame {
        axis: r.vec4("hinge axis")?,
        perp1: r.vec4("hinge perp 1")?,
        perp2: r.vec4("hinge perp 2")?,
        pivot: r.vec4("hinge pivot")?,
    })
}

fn ragdoll_frame(r: &mut Reader) -> Result<RagdollFrame> {
    Ok(RagdollFrame {
        twist: r.vec4("ragdoll twist")?,
        plane: r.vec4("ragdoll plane")?,
        motor: r.vec4("ragdoll motor")?,
        pivot: r.vec4("ragdoll pivot")?,
    })
}

/// The construction info of a constraint of type `t` (`hkConstraintType`).
/// A malleable one gives its wrapped kind and its strength.
fn data(t: u32, r: &mut Reader) -> Result<(ConstraintKind, Option<f32>)> {
    let k = match t {
        kind::BALL_AND_SOCKET => ConstraintKind::BallAndSocket {
            pivot_a: r.vec4("pivot a")?,
            pivot_b: r.vec4("pivot b")?,
        },
        kind::HINGE => ConstraintKind::Hinge {
            a: hinge_frame(r)?,
            b: hinge_frame(r)?,
        },
        kind::LIMITED_HINGE => ConstraintKind::LimitedHinge {
            a: hinge_frame(r)?,
            b: hinge_frame(r)?,
            min_angle: r.f32("min angle")?,
            max_angle: r.f32("max angle")?,
            max_friction: r.f32("max friction")?,
            motor: motor(r)?,
        },
        kind::PRISMATIC => {
            let mut frame = || -> Result<[[f32; 4]; 4]> {
                Ok([
                    r.vec4("sliding")?,
                    r.vec4("rotation")?,
                    r.vec4("plane")?,
                    r.vec4("pivot")?,
                ])
            };
            let (a, b) = (frame()?, frame()?);
            ConstraintKind::Prismatic {
                a,
                b,
                min_distance: r.f32("min distance")?,
                max_distance: r.f32("max distance")?,
                friction: r.f32("friction")?,
                motor: motor(r)?,
            }
        }
        kind::RAGDOLL => ConstraintKind::Ragdoll {
            a: ragdoll_frame(r)?,
            b: ragdoll_frame(r)?,
            cone_max_angle: r.f32("cone max angle")?,
            plane_min_angle: r.f32("plane min angle")?,
            plane_max_angle: r.f32("plane max angle")?,
            twist_min_angle: r.f32("twist min angle")?,
            twist_max_angle: r.f32("twist max angle")?,
            max_friction: r.f32("max friction")?,
            motor: motor(r)?,
        },
        kind::STIFF_SPRING => ConstraintKind::StiffSpring {
            pivot_a: r.vec4("pivot a")?,
            pivot_b: r.vec4("pivot b")?,
            length: r.f32("length")?,
        },
        kind::MALLEABLE => {
            // bhkMalleableConstraintCInfo: the wrapped type, its own
            // entities, its data and the strength.
            let inner = r.u32("malleable type")?;
            cinfo(r)?;
            if inner == kind::MALLEABLE {
                return Err(NifError::Invalid {
                    what: "malleable in malleable",
                    value: inner.into(),
                });
            }
            let (k, _) = data(inner, r)?;
            return Ok((k, Some(r.f32("strength")?)));
        }
        _ => {
            return Err(NifError::Invalid {
                what: "constraint type",
                value: t.into(),
            });
        }
    };
    Ok((k, None))
}

pub(crate) fn parse_constraint(t: &str, r: &mut Reader) -> Result<Constraint> {
    let type_name = t.to_owned();
    if t == "bhkBallSocketConstraintChain" {
        let n = r.u32("chain pivots")?;
        let n = r.count(n / 2, 32, "chain pivots")?;
        let mut pivots = Vec::with_capacity(n);
        for _ in 0..n {
            pivots.push((r.vec4("pivot a")?, r.vec4("pivot b")?));
        }
        let tau = r.f32("tau")?;
        let damping = r.f32("damping")?;
        r.f32("constraint force mixing")?;
        r.f32("max error distance")?;
        let entities = r.ref_list("chained entities")?;
        let (entity_a, entity_b, priority) = cinfo(r)?;
        return Ok(Constraint {
            type_name,
            entity_a,
            entity_b,
            priority,
            kind: ConstraintKind::Chain {
                entities,
                pivots,
                tau,
                damping,
            },
            strength: None,
            breakable: None,
        });
    }
    let (entity_a, entity_b, priority) = cinfo(r)?;
    let (kind, strength, breakable) = match t {
        "bhkBreakableConstraint" => {
            // bhkWrappedConstraintData: type, entities, data.
            let inner = r.u32("wrapped type")?;
            cinfo(r)?;
            let (kind, strength) = data(inner, r)?;
            let threshold = r.f32("threshold")?;
            let remove_when_broken = r.bool("remove when broken")?;
            (
                kind,
                strength,
                Some(Breakable {
                    threshold,
                    remove_when_broken,
                }),
            )
        }
        _ => {
            let k = match t {
                "bhkBallAndSocketConstraint" => kind::BALL_AND_SOCKET,
                "bhkHingeConstraint" => kind::HINGE,
                "bhkLimitedHingeConstraint" => kind::LIMITED_HINGE,
                "bhkRagdollConstraint" => kind::RAGDOLL,
                "bhkPrismaticConstraint" => kind::PRISMATIC,
                "bhkStiffSpringConstraint" => kind::STIFF_SPRING,
                _ => kind::MALLEABLE,
            };
            if k == kind::MALLEABLE {
                // bhkMalleableConstraint: its CInfo starts with the type.
                let (kind, strength) = data(kind::MALLEABLE, r)?;
                (kind, strength, None)
            } else {
                let (kind, strength) = data(k, r)?;
                (kind, strength, None)
            }
        }
    };
    Ok(Constraint {
        type_name,
        entity_a,
        entity_b,
        priority,
        kind,
        strength,
        breakable,
    })
}
