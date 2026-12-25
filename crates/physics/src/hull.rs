//! The hull of a creature: the shapes others meet, walk round, strike and
//! shoot, as long as its race's skeleton says. Its own walking keeps the
//! upright capsule ([`crate::capsule_of_bound`]).
//!
//! A skeleton may author one: a `bhkSimpleShapePhantom` on Havok's
//! character controller layer (30) at a node on the ground (deer, mammoth,
//! giant, troll, dragon, ...); those hung higher (people's
//! `CharacterBumper`, the draugr's and the dragon's `Capsule09` ahead) are
//! not the body. Where there is none and the bound (`BSBound`) is longer
//! than wide, a capsule lies along the facing at the bound's height,
//! besides the upright one.
//!
//! TODO(unverified): the shape the original gives an actor, with and
//! without such a phantom.
//!
//! A hull is in the actor's frame (feet at the origin, facing +y, game
//! units); queries take the feet and the yaw (radians from +x, as the AI's).

use std::f32::consts::FRAC_PI_2;

use glam::{Quat, Vec2, Vec3};
use rapier3d::math::Vector;
use rapier3d::parry::query::{Ray, RayCast};
use rapier3d::parry::shape::Capsule;

/// Havok's character controller layer (`SKYL_CHARCONTROLLER`, nif.xml).
pub(crate) const CONTROLLER_LAYER: u8 = 30;
/// Most parts a hull keeps (the vanilla ones have at most eight).
const MAX_PARTS: usize = 32;
/// Farthest a part may reach from the feet (the dragon's is some 500).
const MAX_REACH: f32 = 4096.0;

/// A capsule of a hull: its two ends and radius.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HullPart {
    pub a: Vec3,
    pub b: Vec3,
    pub radius: f32,
}

/// See the module docs. Never empty.
#[derive(Debug, Clone, PartialEq)]
pub struct Hull {
    parts: Vec<HullPart>,
}

/// Parry's vectors are another glam's.
fn vector(v: Vec3) -> Vector {
    Vector::new(v.x, v.y, v.z)
}

fn turn(yaw: f32) -> Quat {
    let yaw = if yaw.is_finite() { yaw } else { 0.0 };
    Quat::from_rotation_z(yaw - FRAC_PI_2)
}

impl Hull {
    /// The parts that make sense (a broken file's are left out); `None`
    /// without one.
    pub fn new(parts: impl IntoIterator<Item = HullPart>) -> Option<Hull> {
        let ok = |v: Vec3| v.is_finite() && v.abs().max_element() <= MAX_REACH;
        let parts: Vec<HullPart> = parts
            .into_iter()
            .filter(|p| ok(p.a) && ok(p.b) && p.radius > 0.5 && p.radius <= MAX_REACH)
            .take(MAX_PARTS)
            .collect();
        (!parts.is_empty()).then_some(Hull { parts })
    }

    /// The hull of a bound (centre and half extents) longer than wide: the
    /// upright capsule and one lying along y at the centre's height, as
    /// wide as the bound and ending where it ends.
    pub fn lying(center: Vec3, half: Vec3) -> Option<Hull> {
        let half = half.abs();
        if half.y <= half.x || half.y.is_nan() || half.x.is_nan() {
            return None;
        }
        let (radius, height) = crate::capsule_of_bound(center, half, 1.0)?;
        let reach = Vec3::Y * (half.y - half.x);
        let at = Vec3::new(center.x, center.y, center.z);
        Hull::new([
            HullPart {
                a: Vec3::Z * radius,
                b: Vec3::Z * (height - radius),
                radius,
            },
            HullPart {
                a: at - reach,
                b: at + reach,
                radius: half.x,
            },
        ])
    }

    /// The hull of an actor drawn at `scale`.
    pub fn scaled(&self, scale: f32) -> Option<Hull> {
        let s = scale.abs();
        Hull::new(self.parts.iter().map(|p| HullPart {
            a: p.a * s,
            b: p.b * s,
            radius: p.radius * s,
        }))
    }

    pub fn parts(&self) -> &[HullPart] {
        &self.parts
    }

    /// Each part as seen from above: a disc's centre or a segment's
    /// nearest point to `at` (world), and the radius.
    pub fn nearest(&self, feet: Vec3, yaw: f32, at: Vec3) -> impl Iterator<Item = (Vec3, f32)> {
        let q = turn(yaw);
        self.parts.iter().map(move |p| {
            let (a, b) = (feet + q * p.a, feet + q * p.b);
            let (flat, to) = ((b - a).truncate(), (at - a).truncate());
            let len = flat.length_squared();
            let t = if len > 1e-6 {
                (to.dot(flat) / len).clamp(0.0, 1.0)
            } else {
                0.0
            };
            (a + (b - a) * t, p.radius)
        })
    }

    /// How far from the feet the hull's side is, on the way (seen from
    /// above) to `from`: 0 when nothing of it lies that way.
    pub fn extent(&self, feet: Vec3, yaw: f32, from: Vec3) -> f32 {
        let Some(dir) = (from - feet).truncate().try_normalize() else {
            return 0.0;
        };
        let local = (turn(yaw).inverse() * dir.extend(0.0)).truncate();
        let far = 4.0 * MAX_REACH;
        let flat = |v: Vec3| Vector::new(v.x, v.y, 0.0);
        let ray = Ray::new(
            vector((local * far).extend(0.0)),
            vector((-local).extend(0.0)),
        );
        self.parts
            .iter()
            .filter_map(|p| {
                Capsule::new(flat(p.a), flat(p.b), p.radius).cast_local_ray(&ray, far, true)
            })
            .map(|toi| far - toi)
            .fold(0.0, f32::max)
    }

    /// Where along `from`..`to` (0 to 1) a ball of radius `pad` moving
    /// there first meets the hull.
    pub fn segment_hit(&self, feet: Vec3, yaw: f32, from: Vec3, to: Vec3, pad: f32) -> Option<f32> {
        let q = turn(yaw).inverse();
        let (a, b) = (q * (from - feet), q * (to - feet));
        if !(a.is_finite() && b.is_finite() && pad.is_finite()) {
            return None;
        }
        let ray = Ray::new(vector(a), vector(b - a));
        self.parts
            .iter()
            .filter_map(|p| {
                let (a, b) = (vector(p.a), vector(p.b));
                Capsule::new(a, b, p.radius + pad.max(0.0)).cast_local_ray(&ray, 1.0, true)
            })
            .min_by(f32::total_cmp)
    }

    /// Discs that cover the hull from above, for steering round it: along
    /// each part, no farther apart than its radius.
    pub fn discs(&self, feet: Vec3, yaw: f32) -> impl Iterator<Item = (Vec2, f32)> {
        let q = turn(yaw);
        self.parts.iter().flat_map(move |p| {
            let (a, b) = ((feet + q * p.a).truncate(), (feet + q * p.b).truncate());
            let steps = ((a.distance(b) / p.radius).ceil() as u32).min(4);
            (0..=steps).map(move |i| (a.lerp(b, i as f32 / steps.max(1) as f32), p.radius))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The wolf's bound: half extents 20 x 74 x 39, its centre 39 up.
    fn wolf() -> Hull {
        Hull::lying(Vec3::new(0.0, 0.0, 39.0), Vec3::new(20.0, 74.0, 39.0)).expect("longer")
    }

    #[test]
    fn a_long_animal_reaches_its_length_and_a_square_one_keeps_its_capsule() {
        let h = wolf();
        // Facing +x (yaw 0): 74 ahead and behind, 20 at the sides.
        for (from, want) in [
            (Vec3::X, 74.0),
            (-Vec3::X, 74.0),
            (Vec3::Y, 20.0),
            (-Vec3::Y, 20.0),
        ] {
            let got = h.extent(Vec3::ZERO, 0.0, from * 500.0);
            assert!((got - want).abs() < 0.5, "{from}: {got}");
        }
        assert!(Hull::lying(Vec3::ZERO, Vec3::new(22.0, 14.0, 64.0)).is_none());
        let double = h.scaled(2.0).expect("scaled");
        assert!((double.extent(Vec3::ZERO, 0.0, Vec3::X) - 148.0).abs() < 0.5);
    }

    #[test]
    fn a_shot_meets_the_hind_part() {
        let h = wolf();
        // Across the hind part, 50 behind the middle of a wolf facing +x.
        let from = Vec3::new(-50.0, -200.0, 39.0);
        let t = h
            .segment_hit(Vec3::ZERO, 0.0, from, from + Vec3::Y * 400.0, 0.0)
            .expect("hit");
        assert!((t - 0.45).abs() < 0.01, "{t}");
        // Facing +y it is not there.
        let miss = h.segment_hit(Vec3::ZERO, FRAC_PI_2, from, from + Vec3::Y * 400.0, 0.0);
        assert!(miss.is_none_or(|t| t > 0.5), "{miss:?}");
    }

    #[test]
    fn broken_numbers_make_no_hull() {
        for v in [f32::NAN, f32::INFINITY, 1e30, 0.0] {
            let p = HullPart {
                a: Vec3::splat(v),
                b: Vec3::ZERO,
                radius: v,
            };
            assert!(Hull::new([p]).is_none(), "{v}");
        }
        assert!(wolf().scaled(f32::NAN).is_none());
        assert!(
            wolf()
                .segment_hit(Vec3::ZERO, f32::NAN, Vec3::NAN, Vec3::X, 1.0)
                .is_none()
        );
    }
}
