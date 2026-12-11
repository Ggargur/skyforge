//! Root motion: how far a clip's root moves and turns, from the
//! project's animation data ([`sky_hkx::animdata::Motion`]), and where
//! that puts an actor.
//!
//! A motion's translations are the root's position at a time in the
//! frame the clip starts in (`x` right, `y` forward, `z` up: the actor's
//! model frame), its rotations the root's turn since the start; the root
//! is at rest at time 0. Between keys the translation is interpolated
//! linearly and the rotation spherically; past the last key it holds.
//! (The layout is the one the community tools document; the vanilla
//! walk moves its root along `+y` at its speed, and the turn clips turn
//! about `z`, counter-clockwise for a left turn.)

use glam::{Quat, Vec3};
use sky_hkx::animdata::Motion;

/// A root pose relative to another: offset in the other's frame (`y`
/// forward) and turn (radians, counter-clockwise).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Offset {
    pub at: Vec3,
    pub turn: f32,
}

impl Offset {
    /// No motion.
    pub const ZERO: Offset = Offset {
        at: Vec3::ZERO,
        turn: 0.0,
    };

    /// Where an actor at `feet` facing `yaw` (radians counter-clockwise
    /// from +x; its front is its model's +y) ends up after this.
    pub fn place(self, feet: Vec3, yaw: f32) -> (Vec3, f32) {
        let to_world = Quat::from_rotation_z(yaw - std::f32::consts::FRAC_PI_2);
        (feet + to_world * self.at, yaw + self.turn)
    }

    /// The pose `self` seen from `from` (both relative to the same
    /// frame): `from` followed by the result is `self`.
    pub fn relative_to(self, from: Offset) -> Offset {
        let back = Quat::from_rotation_z(-from.turn);
        Offset {
            at: back * (self.at - from.at),
            turn: self.turn - from.turn,
        }
    }
}

/// Where a clip's root is at `t` seconds, from its start.
pub fn sample(m: &Motion, t: f32) -> Offset {
    let at = interpolate(&m.translations, t, [0.0; 3], |a, b, f| {
        Vec3::from(a).lerp(Vec3::from(b), f).to_array()
    });
    let q = interpolate(&m.rotations, t, [0.0, 0.0, 0.0, 1.0], |a, b, f| {
        let (a, b) = (Quat::from_array(a), Quat::from_array(b));
        a.normalize().slerp(b.normalize(), f).to_array()
    });
    Offset {
        at: Vec3::from(at),
        turn: turn_of(Quat::from_array(q)),
    }
}

/// Where the root is at the end of the clip.
pub fn total(m: &Motion) -> Offset {
    sample(
        m,
        m.duration.max(m.translations.last().map_or(0.0, |k| k.0)),
    )
}

/// Whether a motion moves or turns the root at all (more than a unit or
/// about a degree).
pub fn moves(m: &Motion) -> bool {
    let end = total(m);
    end.at.length() > 1.0 || end.turn.abs() > 0.02
}

/// The turn about `z` of a rotation (radians, counter-clockwise).
fn turn_of(q: Quat) -> f32 {
    let q = if q.length_squared() > 1e-12 {
        q.normalize()
    } else {
        Quat::IDENTITY
    };
    // The heading of the rotated front.
    let front = q * Vec3::Y;
    if front.truncate().length_squared() < 1e-12 {
        return 0.0;
    }
    front.x.atan2(front.y) * -1.0
}

/// The value at `t` of keys `(time, value)` in time order, from `rest` at
/// time 0.
fn interpolate<const N: usize>(
    keys: &[(f32, [f32; N])],
    t: f32,
    rest: [f32; N],
    mix: impl Fn([f32; N], [f32; N], f32) -> [f32; N],
) -> [f32; N] {
    let mut before = (0.0f32, rest);
    for &(time, value) in keys {
        if time >= t {
            let span = time - before.0;
            let f = if span > 1e-6 {
                ((t - before.0) / span).clamp(0.0, 1.0)
            } else {
                1.0
            };
            return mix(before.1, value, f);
        }
        before = (time, value);
    }
    before.1
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::FRAC_PI_2;

    fn approx(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-3
    }

    /// A clip that walks 100 units forward over 2 s while turning a
    /// quarter turn left.
    fn walk_and_turn() -> Motion {
        let left = Quat::from_rotation_z(FRAC_PI_2).to_array();
        Motion {
            duration: 2.0,
            translations: vec![(1.0, [0.0, 50.0, 0.0]), (2.0, [0.0, 100.0, 0.0])],
            rotations: vec![(2.0, left)],
        }
    }

    #[test]
    fn samples_interpolate_from_rest_and_hold_past_the_end() {
        let m = walk_and_turn();
        assert!(approx(sample(&m, 0.0).at, Vec3::ZERO));
        assert!(approx(sample(&m, 0.5).at, Vec3::new(0.0, 25.0, 0.0)));
        assert!(approx(sample(&m, 1.5).at, Vec3::new(0.0, 75.0, 0.0)));
        assert!(approx(sample(&m, 9.0).at, Vec3::new(0.0, 100.0, 0.0)));
        assert!((sample(&m, 1.0).turn - FRAC_PI_2 / 2.0).abs() < 1e-3);
        assert!((total(&m).turn - FRAC_PI_2).abs() < 1e-3);
        assert!(moves(&m));
        assert!(!moves(&Motion::default()));
    }

    #[test]
    fn offsets_place_an_actor_in_its_frame() {
        // Facing +x (yaw 0): forward is +x, a left turn faces +y.
        let o = Offset {
            at: Vec3::new(0.0, 10.0, 0.0),
            turn: FRAC_PI_2,
        };
        let (feet, yaw) = o.place(Vec3::new(1.0, 2.0, 3.0), 0.0);
        assert!(approx(feet, Vec3::new(11.0, 2.0, 3.0)), "{feet}");
        assert!((yaw - FRAC_PI_2).abs() < 1e-5);
        // Facing +y, the right (the model's +x) is the world's +x.
        let side = Offset {
            at: Vec3::new(5.0, 0.0, 0.0),
            turn: 0.0,
        };
        let (feet, _) = side.place(Vec3::ZERO, FRAC_PI_2);
        assert!(approx(feet, Vec3::new(5.0, 0.0, 0.0)), "{feet}");
    }

    #[test]
    fn a_pose_relative_to_another_composes_back() {
        let m = walk_and_turn();
        let (a, b) = (sample(&m, 0.7), sample(&m, 1.8));
        let rel = b.relative_to(a);
        // From a, going rel lands on b.
        let start = (Vec3::new(3.0, -4.0, 0.0), 0.4);
        let (fa, ya) = a.place(start.0, start.1);
        let (fb, yb) = b.place(start.0, start.1);
        let (fr, yr) = rel.place(fa, ya);
        assert!(approx(fr, fb), "{fr} {fb}");
        assert!((yr - yb).abs() < 1e-4);
    }
}
