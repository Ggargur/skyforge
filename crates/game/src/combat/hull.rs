//! Fighting round a creature's hull ([`sky_physics::Hull`]): blows, lunges
//! and shots meet the shape, not a disc at the actor's feet. An actor
//! without one (people, the player) keeps its capsule.
//!
//! TODO(unverified): where the original measures a reach from. Here it is
//! over the room left between the two shapes, as it was between the two
//! capsules: what of the attacker's own hull reaches past its capsule
//! toward the foe (a wolf's head) is added to it.

use glam::Vec3;
use sky_ai::actor::AiActor;
use sky_loadorder::GlobalFormId;

use super::{Ai, Spot, in_arc, in_reach};
use crate::archery::segment_hits_cylinder;

/// How far from `id`'s feet its side is toward `toward`: its hull's, else
/// its radius.
pub(super) fn side(ai: &Ai, id: GlobalFormId, spot: &Spot, toward: Vec3) -> f32 {
    ai.actor(id)
        .and_then(AiActor::hull)
        .map(|h| h.extent(spot.feet, spot.yaw, toward))
        .filter(|&e| e > 0.0)
        .unwrap_or(spot.radius)
}

/// What the attacker's hull reaches past its capsule toward `toward`.
fn overhang(ai: &Ai, id: GlobalFormId, spot: &Spot, toward: Vec3) -> f32 {
    (side(ai, id, spot, toward) - spot.radius).max(0.0)
}

/// What a reach from `me` to `foe` gets on top of the weapon's.
pub(super) fn apart(
    ai: &Ai,
    (me_id, me): (GlobalFormId, &Spot),
    (foe_id, foe): (GlobalFormId, &Spot),
) -> f32 {
    side(ai, foe_id, foe, me.feet) + overhang(ai, me_id, me, foe.feet)
}

/// Whether a blow of `reach` from `me`, hitting within `half` of `yaw`,
/// meets `foe`: its middle, or any part of its hull.
pub(super) fn arc_meets(
    ai: &Ai,
    (me_id, me): (GlobalFormId, &Spot),
    (foe_id, foe): (GlobalFormId, &Spot),
    (yaw, half, reach): (f32, f32, f32),
) -> bool {
    let middle = reach + apart(ai, (me_id, me), (foe_id, foe));
    if in_arc(me.feet, yaw, half, foe.feet, middle) {
        return true;
    }
    let reach = reach + overhang(ai, me_id, me, foe.feet);
    ai.actor(foe_id).and_then(AiActor::hull).is_some_and(|h| {
        h.nearest(foe.feet, foe.yaw, me.feet)
            .any(|(p, r)| in_arc(me.feet, yaw, half, p.with_z(foe.feet.z), reach + r))
    })
}

/// Whether the player's swing from `from` meets the actor.
pub(super) fn swing_meets(a: &AiActor, from: Vec3, yaw: f32, reach: f32) -> bool {
    let c = a.capsule();
    let side = a
        .hull()
        .map(|h| h.extent(a.feet(), a.yaw(), from))
        .filter(|&e| e > 0.0)
        .unwrap_or(c.radius);
    in_reach(from, yaw, a.feet(), reach + side)
        || a.hull().is_some_and(|h| {
            h.nearest(a.feet(), a.yaw(), from)
                .any(|(p, r)| in_reach(from, yaw, p.with_z(a.feet().z), reach + r))
        })
}

/// Whether the actor `id` at `feet` is within `radius` of `at`: its
/// feet, or the hide of its hull.
pub(super) fn within(ai: &Ai, id: GlobalFormId, feet: Vec3, at: Vec3, radius: f32) -> bool {
    feet.distance(at) <= radius
        || ai.actor(id).is_some_and(|a| {
            a.hull().is_some_and(|h| {
                h.nearest(feet, a.yaw(), at)
                    .any(|(p, r)| p.distance(at) - r <= radius)
            })
        })
}

/// Where along `from`..`to` a shot of radius `pad` first meets the actor.
pub(super) fn shot(a: &AiActor, from: Vec3, to: Vec3, pad: f32) -> Option<f32> {
    let c = a.capsule();
    match a.hull() {
        Some(h) => h.segment_hit(a.feet(), a.yaw(), from, to, pad),
        None => segment_hits_cylinder(from, to, a.feet(), c.radius + pad, c.height),
    }
}
