//! A character that stands still asks the controller nothing: a move that
//! got nowhere, repeated against the same colliders, gets nowhere again.
//! What is kept is only that: where the feet stood and what was around
//! them. It is a cache, so no save holds it.
//!
//! It is what a standing actor costs that matters: a town is full of them,
//! and one held in a bad contact spends all the controller's iterations,
//! milliseconds every step, to move nowhere.

use std::hash::{Hash, Hasher};

use glam::Vec3;
use rapier3d::math::Vector;
use rapier3d::parry::bounding_volume::Aabb;

use super::Player;
use crate::units::{havok_point, to_havok};
use crate::world::CollisionWorld;

/// A step that moved the feet less than this (game units) got nowhere: the
/// controller's own jitter on flat ground is under a hundredth.
const STILL: f32 = 0.05;
/// How far round the capsule (game units) a change wakes it, beyond the
/// step height it may snap down or climb.
const AROUND: f32 = 16.0;

/// Where a character last got nowhere, and what was around it then.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Rest {
    feet: Vec3,
    around: u64,
}

impl Player {
    /// Lets the character rest (see the module docs). Off by default.
    pub fn set_rests(&mut self, on: bool) {
        self.rests = on;
        self.rest = None;
        self.resting = false;
    }

    /// Whether the last step found the character standing where it last
    /// got nowhere, nothing changed, and left it there.
    pub fn resting(&self) -> bool {
        self.resting
    }

    /// The colliders the controller would meet near the feet: which, where
    /// and with what shape, in no order.
    fn around(&self, world: &CollisionWorld) -> u64 {
        let reach = to_havok(self.cfg.radius + AROUND);
        let drop = to_havok(self.cfg.step_height + AROUND);
        let at = havok_point(self.feet);
        let high = to_havok(self.cfg.height + self.cfg.step_height);
        let aabb = Aabb::new(
            at - Vector::new(reach, reach, drop),
            at + Vector::new(reach, reach, high),
        );
        let queries = world.character_queries(self.capsule_key);
        let mut sum = 0u64;
        for (handle, c) in queries.intersect_aabb_conservative(aabb) {
            let mut h = std::hash::DefaultHasher::new();
            handle.into_raw_parts().hash(&mut h);
            let pose = c.position();
            for v in pose.translation.to_array() {
                v.to_bits().hash(&mut h);
            }
            for v in pose.rotation.to_array() {
                v.to_bits().hash(&mut h);
            }
            std::ptr::from_ref(c.shape()).cast::<u8>().hash(&mut h);
            sum = sum.wrapping_add(h.finish());
        }
        sum
    }

    /// Before a step that asks for no move across the ground and no jump:
    /// whether it can be left out, and what is around if the step may be
    /// remembered.
    pub(super) fn rest_check(
        &mut self,
        world: &CollisionWorld,
        still: bool,
    ) -> (bool, Option<u64>) {
        self.resting = false;
        if !(self.rests && still) {
            self.rest = None;
            return (false, None);
        }
        let around = self.around(world);
        self.resting = self.grounded
            && self.rest
                == Some(Rest {
                    feet: self.feet,
                    around,
                });
        if self.resting {
            // Its wait for `unwedge` runs out as it would have.
            self.gave_up.1 = self.gave_up.1.saturating_sub(1);
        }
        (self.resting, Some(around))
    }

    /// After such a step, taken from `from`.
    pub(super) fn rest_after(&mut self, from: Vec3, around: Option<u64>) {
        self.rest = around
            .filter(|_| self.grounded && !self.swimming && self.feet.distance(from) < STILL)
            .map(|around| Rest {
                feet: self.feet,
                around,
            });
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use glam::Vec2;
    use rapier3d::prelude::{ColliderHandle, SharedShape};

    use super::*;
    use crate::player::{MoveInput, PlayerConfig};
    use crate::units::to_game;
    use crate::world::STEP;

    /// A floor with its top at z = 0, and a character resting on it.
    fn standing() -> (CollisionWorld, ColliderHandle, Player) {
        let source: crate::loader::ModelSource =
            std::sync::Arc::new(|p: &str| Err(format!("{p}: no files")));
        let mut w = CollisionWorld::new(source, 1, crate::LayerMask::CHARACTER_DEFAULT);
        let floor = w.insert_shape(
            SharedShape::cuboid(50.0, 50.0, 0.5),
            Vec3::new(0.0, 0.0, -to_game(0.5)),
        );
        assert!(w.settle(Duration::from_secs(5)));
        let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, 0.0, 4.0));
        p.set_rests(true);
        run(&mut p, &mut w, MoveInput::default(), 60);
        assert!(p.resting() && p.grounded(), "{}", p.feet());
        (w, floor, p)
    }

    fn run(p: &mut Player, w: &mut CollisionWorld, input: MoveInput, steps: usize) {
        for _ in 0..steps {
            p.step(w, &input, STEP);
        }
    }

    fn walk() -> MoveInput {
        MoveInput {
            wish: Vec2::X,
            facing: Vec2::X,
            ..Default::default()
        }
    }

    #[test]
    fn a_resting_character_stands_where_it_stood_and_walks_off_when_asked() {
        let (mut w, _, mut p) = standing();
        let at = p.feet();
        run(&mut p, &mut w, MoveInput::default(), 120);
        assert_eq!(p.feet(), at);
        assert_eq!(p.feet_at(0.5), at);
        assert_eq!(p.vertical_speed(), 0.0);
        run(&mut p, &mut w, walk(), 60);
        assert!(!p.resting());
        assert!(p.feet().x > at.x + 50.0, "{}", p.feet());
    }

    #[test]
    fn a_floor_taken_away_drops_it() {
        let (mut w, floor, mut p) = standing();
        w.remove_shape(floor);
        run(&mut p, &mut w, MoveInput::default(), 30);
        assert!(!p.resting() && !p.grounded());
        assert!(p.feet().z < -50.0, "{}", p.feet());
    }

    #[test]
    fn a_floor_that_moves_down_is_followed_and_one_that_comes_near_wakes_it() {
        let (mut w, floor, mut p) = standing();
        let z = p.feet().z;
        w.place_shape(floor, Vec3::new(0.0, 0.0, -to_game(0.5) - 20.0));
        run(&mut p, &mut w, MoveInput::default(), 30);
        assert!((p.feet().z - (z - 20.0)).abs() < 2.0, "{}", p.feet());
        assert!(p.resting());
        // Another character walking up to it.
        w.set_actor(7, p.feet() + Vec3::X * 40.0, 20.0, 128.0);
        p.step(&mut w, &MoveInput::default(), STEP);
        assert!(!p.resting());
        p.step(&mut w, &MoveInput::default(), STEP);
        assert!(p.resting(), "nothing changed since");
    }

    #[test]
    fn a_teleport_a_push_and_a_shove_wake_it() {
        let (mut w, _, mut p) = standing();
        p.teleport(Vec3::new(100.0, 0.0, 200.0));
        p.step(&mut w, &MoveInput::default(), STEP);
        assert!(!p.resting() && !p.grounded());
        run(&mut p, &mut w, MoveInput::default(), 120);
        assert!(p.resting() && p.feet().z < 2.0, "{}", p.feet());
        p.knock(Vec3::X * 200.0);
        p.step(&mut w, &MoveInput::default(), STEP);
        assert!(!p.resting());
        run(&mut p, &mut w, MoveInput::default(), 120);
        let at = p.feet();
        p.shove(&mut w, Vec3::X * 10.0, STEP);
        p.step(&mut w, &MoveInput::default(), STEP);
        assert!(!p.resting());
        assert!(p.feet().x > at.x + 5.0);
    }

    #[test]
    fn without_being_let_it_never_rests() {
        let (mut w, _, mut p) = standing();
        p.set_rests(false);
        run(&mut p, &mut w, MoveInput::default(), 10);
        assert!(!p.resting());
    }
}
