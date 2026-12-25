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
use sky_hkx::graph::ClipSample;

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

impl Offset {
    /// `self` followed by `then` (given in the frame `self` ends in).
    pub fn then(self, then: Offset) -> Offset {
        Offset {
            at: self.at + Quat::from_rotation_z(self.turn) * then.at,
            turn: self.turn + then.turn,
        }
    }
}

/// Follows the root motion of the clips a graph plays, update by update:
/// how far the root of the heaviest clip that moves it went since the
/// last update (an attack's lunge).
#[derive(Debug, Clone, Default)]
pub struct Follower {
    /// The animations with root motion at the last update, with their
    /// times.
    last: Vec<(u32, f32)>,
}

impl Follower {
    /// The root's move since the last call (in the frame the actor faced
    /// then), from the heaviest of `clips` whose motion moves the root,
    /// scaled by its weight and mirrored as the clip is; a clip new since
    /// starts from its rest.
    pub fn step<'m>(
        &mut self,
        clips: &[ClipSample],
        motion: impl Fn(u32) -> Option<&'m Motion>,
    ) -> Offset {
        let moving: Vec<(&ClipSample, &Motion)> = clips
            .iter()
            .filter_map(|c| Some((c, motion(c.animation).filter(|m| moves(m))?)))
            .collect();
        let out = match moving.first() {
            None => Offset::ZERO,
            Some((c, m)) => {
                let before = self
                    .last
                    .iter()
                    .find(|(a, _)| *a == c.animation)
                    .map_or(0.0, |(_, t)| *t);
                let mut step = travelled(m, before, c.time);
                if c.mirrored {
                    (step.at.x, step.turn) = (-step.at.x, -step.turn);
                }
                let w = c.weight.clamp(0.0, 1.0);
                Offset {
                    at: step.at * w,
                    turn: step.turn * w,
                }
            }
        };
        self.last.clear();
        self.last
            .extend(moving.iter().map(|(c, _)| (c.animation, c.time)));
        out
    }

    /// Forgets the clips seen (the next one starts from its rest).
    pub fn reset(&mut self) {
        self.last.clear();
    }
}

/// `clips` as they move the root: each by its weight times what its bone
/// weights give the root bone (`root`), those sharing what the clips that
/// weigh it hold. Under a bone switch one half holds the root and the
/// other none, so the half that does moves the actor as if it were alone.
/// Heaviest on the root first, as [`Follower::step`] takes them.
pub fn on_root(clips: &[ClipSample], root: impl Fn(&ClipSample) -> f32) -> Vec<ClipSample> {
    let root = |c: &ClipSample| share(root(c));
    let all: f32 = clips.iter().map(|c| c.weight * root(c)).sum();
    let mut out: Vec<ClipSample> = (clips.iter())
        .filter_map(|c| {
            let w = c.weight * root(c);
            (w > 0.0).then_some(ClipSample {
                weight: w / all,
                ..*c
            })
        })
        .collect();
    out.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    out
}

/// A bone weight as a share of a move: within 0..1, no number being 0 (a
/// list may hold anything).
pub fn share(weight: f32) -> f32 {
    if weight.is_nan() {
        0.0
    } else {
        weight.clamp(0.0, 1.0)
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

/// How fast the root moves at `t` seconds into the clip (units per
/// second, in the clip's frame, `y` forward): its mean over a window of
/// [`VELOCITY_WINDOW`] around `t`, within the clip.
pub fn velocity(m: &Motion, t: f32) -> Vec3 {
    // Never below zero, so that it bounds a clamp from above.
    let last = m.translations.last().map_or(0.0, |k| k.0);
    let end = m.duration.max(last).max(0.0);
    let from = (t - VELOCITY_WINDOW * 0.5).clamp(0.0, end);
    let to = (t + VELOCITY_WINDOW * 0.5).clamp(0.0, end);
    if to - from < 1e-4 {
        return Vec3::ZERO;
    }
    (sample(m, to).at - sample(m, from).at) / (to - from)
}

/// Seconds [`velocity`] averages over (a tenth of a second keeps the
/// pace of a stride steady between the keys of a clip's motion).
pub const VELOCITY_WINDOW: f32 = 0.1;

/// Where the root is at the end of the clip.
pub fn total(m: &Motion) -> Offset {
    sample(
        m,
        m.duration.max(m.translations.last().map_or(0.0, |k| k.0)),
    )
}

/// How far the root moved while the clip's time went from `from` to
/// `to`, in the frame it stood in at `from`: a time that went back wrapped
/// over the end of the (looping) clip.
pub fn travelled(m: &Motion, from: f32, to: f32) -> Offset {
    if to >= from {
        sample(m, to).relative_to(sample(m, from))
    } else {
        // Looped: to the end, then from the start.
        total(m).relative_to(sample(m, from)).then(sample(m, to))
    }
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
    -front.x.atan2(front.y)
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

    fn playing(animation: u32, time: f32, weight: f32) -> ClipSample {
        ClipSample {
            animation,
            time,
            weight,
            raw_weight: weight,
            mask: None,
            paced: false,
            mirrored: false,
        }
    }

    #[test]
    fn a_mirrored_clip_turns_and_steps_the_other_way() {
        let m = walk_and_turn();
        let mut aside = m.clone();
        aside.translations = vec![(2.0, [40.0, 100.0, 0.0])];
        let clip = ClipSample {
            mirrored: true,
            ..playing(3, 2.0, 1.0)
        };
        let step = Follower::default().step(&[clip], |_| Some(&aside));
        assert!((step.turn + FRAC_PI_2).abs() < 1e-3, "{step:?}");
        assert!(approx(step.at, Vec3::new(-40.0, 100.0, 0.0)), "{step:?}");
    }

    /// A lunge: 120 units forward over a second.
    fn lunge() -> Motion {
        Motion {
            duration: 1.0,
            translations: vec![(1.0, [0.0, 120.0, 0.0])],
            rotations: Vec::new(),
        }
    }

    #[test]
    fn a_follower_adds_up_the_heaviest_moving_clip_s_steps() {
        let (l, still) = (lunge(), Motion::default());
        let motion = |a: u32| match a {
            7 => Some(&l),
            1 => Some(&still),
            _ => None,
        };
        let mut f = Follower::default();
        let mut total_y = 0.0;
        // An idle without motion first: nothing.
        assert_eq!(f.step(&[playing(1, 0.3, 1.0)], motion), Offset::ZERO);
        // The lunge starts (from its rest) and plays out, an idle beside it.
        for i in 1..=12 {
            let t = (i as f32 * 0.1).min(1.0);
            let s = f.step(&[playing(1, 0.5, 0.2), playing(7, t, 1.0)], motion);
            total_y += s.at.y;
        }
        assert!((total_y - 120.0).abs() < 1e-3, "{total_y}");
        // Half weight: half the step.
        let mut f = Follower::default();
        let s = f.step(&[playing(7, 0.5, 0.5)], motion);
        assert!((s.at.y - 30.0).abs() < 1e-3, "{s:?}");
        // Looping round: to the end and on from the start.
        let s = f.step(&[playing(7, 0.25, 1.0)], motion);
        assert!((s.at.y - 90.0).abs() < 1e-3, "{s:?}");
        f.reset();
        let s = f.step(&[playing(7, 0.5, 1.0)], motion);
        assert!(
            (s.at.y - 60.0).abs() < 1e-3,
            "after a reset, from rest: {s:?}"
        );
    }

    #[test]
    fn velocity_is_the_root_s_speed_within_the_clip() {
        let m = walk_and_turn();
        // 50 units a second along the whole clip.
        for t in [0.0, 0.3, 1.0, 1.5, 1.95] {
            let v = velocity(&m, t);
            assert!((v.y - 50.0).abs() < 1e-2, "{t}: {v}");
        }
        // Past the end it holds still, and a clip without motion is still.
        assert_eq!(velocity(&m, 9.0), Vec3::ZERO);
        assert_eq!(velocity(&Motion::default(), 0.3), Vec3::ZERO);
        // A clip that stops and goes: the speed follows the keys.
        let stop_go = Motion {
            duration: 2.0,
            translations: vec![(1.0, [0.0, 0.0, 0.0]), (2.0, [0.0, 100.0, 0.0])],
            rotations: Vec::new(),
        };
        assert!(velocity(&stop_go, 0.5).y.abs() < 1e-3);
        assert!((velocity(&stop_go, 1.5).y - 100.0).abs() < 1e-2);
    }

    #[test]
    fn offsets_chain() {
        let a = Offset {
            at: Vec3::new(0.0, 10.0, 0.0),
            turn: FRAC_PI_2,
        };
        let b = Offset {
            at: Vec3::new(0.0, 5.0, 0.0),
            turn: 0.0,
        };
        // After a quarter turn left, forward is the old -x.
        let c = a.then(b);
        assert!(approx(c.at, Vec3::new(-5.0, 10.0, 0.0)), "{c:?}");
        assert!((c.turn - FRAC_PI_2).abs() < 1e-6);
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

    #[test]
    fn only_what_weighs_the_root_moves_it() {
        let halves = [playing(1, 0.0, 0.5), playing(2, 0.0, 0.5)];
        let moved = on_root(&halves, |c| f32::from(u8::from(c.animation == 2)));
        assert_eq!(moved.len(), 1);
        assert_eq!((moved[0].animation, moved[0].weight), (2, 1.0));
        assert!(on_root(&halves, |_| 0.0).is_empty());
        let bad = on_root(&halves, |c| if c.animation == 1 { f32::NAN } else { 1e30 });
        assert_eq!((bad.len(), bad[0].weight), (1, 1.0));
    }

    #[test]
    fn the_heaviest_on_the_root_comes_first() {
        // The first clip weighs the most on the pose, the second on the
        // root: the second is the one that moves the actor.
        let clips = [playing(1, 0.0, 0.7), playing(2, 0.0, 0.3)];
        let moved = on_root(&clips, |c| if c.animation == 1 { 0.2 } else { 1.0 });
        assert_eq!(moved[0].animation, 2, "{moved:?}");
    }

    #[test]
    fn a_clip_that_ends_before_it_starts_does_not_move() {
        let mut m = walk_and_turn();
        m.duration = -1.0;
        for k in &mut m.translations {
            k.0 = -1.0;
        }
        assert_eq!(velocity(&m, 0.5), Vec3::ZERO);
    }
}
