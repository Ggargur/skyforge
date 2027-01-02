//! A character that stands still, or walks into what holds it, asks the
//! controller nothing more: a move that got nowhere, asked again the same
//! way from the same place against the same colliders, gets nowhere again. What is kept is
//! only that: where the feet stood, the move asked and what was around
//! them. It is a cache, so no save holds it.
//!
//! These are the moves that cost: a town is full of people who stand, and
//! one held in a bad contact spends all the controller's iterations,
//! milliseconds every step, to move nowhere.

use std::hash::{Hash, Hasher};

use glam::{Vec2, Vec3};
use rapier3d::math::Vector;
use rapier3d::parry::bounding_volume::Aabb;

use super::Player;
use crate::units::{havok_point, to_havok};
use crate::world::CollisionWorld;

/// A character that asks for no move and was moved no further than this
/// (game units) stands: the controller's own jitter on flat ground is under
/// a hundredth.
const STILL: f32 = 0.05;
/// Two asked moves this close, of their length, are the same one (an
/// animation's pace shifts the speed a little from step to step).
const SAME_WISH: f32 = 0.05;
/// How far round the capsule (game units) a change wakes it, beyond the
/// step height it may snap down or climb.
const AROUND: f32 = 16.0;

/// Where a character last got nowhere, what it asked for and what was
/// around it then.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Rest {
    feet: Vec3,
    wish: Vec2,
    around: u64,
}

impl Rest {
    fn holds(&self, feet: Vec3, wish: Vec2, around: u64) -> bool {
        self.feet == feet
            && self.around == around
            && (wish - self.wish).length() <= SAME_WISH * self.wish.length()
    }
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
            // A door that opens lets actors past its leaf where it is.
            c.collision_groups().memberships.bits().hash(&mut h);
            sum = sum.wrapping_add(h.finish());
        }
        sum
    }

    /// Before a step asking for the move `wish` (game units per second,
    /// across the ground): whether it can be left out, and what is around
    /// if the step may be remembered. `jumps` for a jump or a swim.
    pub(super) fn rest_check(
        &mut self,
        world: &mut CollisionWorld,
        wish: Vec2,
        jumps: bool,
    ) -> (bool, Option<u64>) {
        self.resting = false;
        if !self.rests || jumps || self.knock != Vec2::ZERO {
            self.rest = None;
            return (false, None);
        }
        // Squeezing past others meets other colliders.
        let around = self.around(world) ^ u64::from(self.squeeze);
        self.resting = self.grounded && self.rest.is_some_and(|r| r.holds(self.feet, wish, around));
        if self.resting {
            // Its own capsule is not among those around: one put elsewhere
            // (it is drawn anew) comes back.
            if let Some(key) = self.capsule_key {
                world.move_actor(key, self.feet);
            }
            // Its wait for `unwedge` runs out as it would have.
            self.gave_up.1 = self.gave_up.1.saturating_sub(1);
            self.prev_feet = self.feet;
        }
        (self.resting, Some(around))
    }

    /// After a step from `from` asking for `wish`. `tried` when it did all
    /// it could: `unwedge` was not waiting, and nothing it walked into is
    /// there to be pushed.
    pub(super) fn rest_after(&mut self, from: Vec3, wish: Vec2, around: Option<u64>, tried: bool) {
        // Walking only a step that moved it by nothing at all: along a wall
        // some steps move it by next to nothing and the next goes on, from
        // where that one left it.
        let limit = if wish == Vec2::ZERO { STILL } else { 0.0 };
        self.rest = around
            .filter(|_| tried && self.grounded && !self.swimming)
            // A held shake goes on from elsewhere than the feet.
            .filter(|_| self.shake.is_none_or(|s| s.ghost == self.feet))
            .filter(|_| self.feet.distance(from) <= limit)
            .map(|around| Rest {
                feet: self.feet,
                wish,
                around,
            });
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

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
    fn one_held_in_a_crack_rests_until_the_walls_go_or_it_asks_another_way() {
        let (mut w, _, mut p) = standing();
        let at = p.feet();
        // Narrower than the capsule, and shut ahead.
        let walls = [
            (Vec3::new(0.0, 40.0, 60.0), Vec3::new(200.0, 20.0, 100.0)),
            (Vec3::new(0.0, -40.0, 60.0), Vec3::new(200.0, 20.0, 100.0)),
            (Vec3::new(44.0, 0.0, 60.0), Vec3::new(20.0, 200.0, 100.0)),
        ]
        .map(|(centre, half)| w.insert_box(at + centre, half));
        assert!(w.settle(Duration::from_secs(5)));
        run(&mut p, &mut w, walk(), 120);
        let at = p.feet();
        assert!(p.resting(), "{at}");
        run(&mut p, &mut w, walk(), 30);
        assert_eq!(p.feet(), at);
        let aside = MoveInput {
            wish: Vec2::Y,
            facing: Vec2::Y,
            ..Default::default()
        };
        p.step(&mut w, &aside, STEP);
        assert!(!p.resting());
        run(&mut p, &mut w, walk(), 60);
        walls.into_iter().for_each(|c| w.remove_shape(c));
        run(&mut p, &mut w, walk(), 30);
        assert!(p.feet().x > at.x + 20.0, "{}", p.feet());
    }

    /// Along a wall some steps move it by next to nothing: they are no
    /// rest, or it would stay there for good.
    #[test]
    fn a_walk_along_a_wall_is_the_same_with_and_without_resting() {
        for (degrees, hz) in [(4.0f32, 60.0), (15.0, 60.0), (30.0, 60.0), (15.0, 144.0)] {
            let ends = [false, true].map(|rests| {
                let (mut w, _, mut p) = standing();
                p.set_rests(rests);
                let (sin, cos) = degrees.to_radians().sin_cos();
                let along = Vec3::new(-sin, cos, 0.0) * 1500.0;
                let foot = Vec3::X * 60.0;
                let up = Vec3::Z * 300.0;
                let corners = [
                    foot - along,
                    foot + along,
                    foot + along + up,
                    foot - along + up,
                ]
                .map(havok_point);
                let wall = SharedShape::trimesh(corners.to_vec(), vec![[0, 1, 2], [0, 2, 3]]);
                w.insert_shape(wall.expect("a mesh"), Vec3::ZERO);
                assert!(w.settle(Duration::from_secs(5)));
                for _ in 0..(6.0 * hz) as usize {
                    p.step(&mut w, &walk(), 1.0 / hz);
                }
                p.feet()
            });
            assert_eq!(ends[0], ends[1], "{degrees} degrees at {hz}");
            assert!(ends[1].y < -20.0, "{degrees} degrees at {hz}: {}", ends[1]);
        }
    }

    #[test]
    fn its_own_capsule_put_elsewhere_comes_back_to_it() {
        let (mut w, _, mut p) = standing();
        p = p.with_capsule(7);
        w.set_actor(7, p.feet(), 22.0, 128.0);
        run(&mut p, &mut w, MoveInput::default(), 10);
        assert!(p.resting());
        // Drawn anew (another outfit), it is added where it was placed.
        w.remove_actor(7);
        w.set_actor(7, Vec3::new(500.0, 0.0, 0.0), 22.0, 128.0);
        p.step(&mut w, &MoveInput::default(), STEP);
        assert_eq!(w.actor_feet(7), Some(p.feet()));
        assert!(p.resting(), "nothing else changed");
    }

    #[test]
    fn places_and_pushes_that_are_no_number_are_stepped_without_harm() {
        for bad in [f32::NAN, f32::INFINITY, 1e30] {
            let (mut w, _, mut p) = standing();
            p.teleport(Vec3::new(bad, 0.0, 0.0));
            run(&mut p, &mut w, MoveInput::default(), 5);
            run(&mut p, &mut w, walk(), 5);
            let (mut w, _, mut p) = standing();
            p.knock(Vec3::X * bad);
            run(&mut p, &mut w, MoveInput::default(), 5);
        }
    }

    #[test]
    fn without_being_let_it_never_rests() {
        let (mut w, _, mut p) = standing();
        p.set_rests(false);
        run(&mut p, &mut w, MoveInput::default(), 10);
        assert!(!p.resting());
    }
}
