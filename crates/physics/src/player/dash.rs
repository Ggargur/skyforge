//! A dash: the character is carried along a clip's root motion
//! (Whirlwind Sprint; `sky_game::combat::shout`), whatever its keys say.
//!
//! - It goes level: no gravity, no pull to the ground. Slopes and steps
//!   it can walk are climbed; off a ledge it stays in the air until the
//!   dash ends, and falls from there (UESP "Skyrim:Whirlwind Sprint":
//!   "This shout carries you horizontally [...] you will find yourself in
//!   mid-air when the sprint ends").
//! - It is swept, never put: walls, closed gates and actors are in its
//!   way as in a walk's (it slides along or round them), and it senses
//!   triggers every radius of the way (UESP "Skyrim:Traps": a Whirlwind
//!   Sprint over flame spout tiles triggers them).
//! - Dynamic bodies in the way are pushed, no faster than a sprint.
//! - Water deep enough to swim in ends it. One shouted while swimming
//!   waits, and goes once the shouter is out, the way it then faces (UESP
//!   "Skyrim:Whirlwind Sprint": "upon exiting the water, [...] Whirlwind
//!   Sprint will immediately activate", "in whatever direction you are
//!   facing when you exit the water").
//! - A push, a teleport or a load ends it.
//!
//! TODO(unverified): that the game slides a dash along a wall and round
//! an actor, and what water does to it.

use super::*;

/// Longest dash (game units) and longest time (seconds) a curve can ask.
pub const MAX_DASH: f32 = 4000.0;
pub const MAX_DASH_TIME: f32 = 2.0;
/// Keys of a curve read at most.
const MAX_KEYS: usize = 128;
/// Pieces a fixed step's move is swept in at most.
const MAX_PIECES: usize = 200;

/// A dash under way.
#[derive(Debug, Clone)]
pub(super) struct Dash {
    /// Unit direction on the ground plane.
    dir: Vec2,
    /// Distance covered at each time, both rising; (0, 0) is implied.
    keys: Vec<(f32, f32)>,
    elapsed: f32,
    covered: f32,
    /// Begun on the ground: the fall starts where the dash leaves it.
    level: bool,
}

impl Dash {
    /// `None` without a direction or a way to go.
    fn new(dir: Vec2, keys: &[(f32, f32)], level: bool) -> Option<Dash> {
        let dir = dir.try_normalize().filter(|d| d.is_finite())?;
        let mut curve: Vec<(f32, f32)> = Vec::new();
        for &(t, d) in keys.iter().take(MAX_KEYS) {
            let (last_t, last_d) = curve.last().copied().unwrap_or((0.0, 0.0));
            if t.is_finite() && d.is_finite() && t > last_t && t <= MAX_DASH_TIME {
                curve.push((t, d.clamp(last_d, MAX_DASH)));
            }
        }
        curve.last().is_some_and(|k| k.1 > 0.0).then_some(Dash {
            dir,
            keys: curve,
            elapsed: 0.0,
            covered: 0.0,
            level,
        })
    }

    fn at(&self, t: f32) -> f32 {
        let mut from = (0.0, 0.0);
        for &(kt, kd) in &self.keys {
            if t < kt {
                return from.1 + (kd - from.1) * (t - from.0) / (kt - from.0);
            }
            from = (kt, kd);
        }
        from.1
    }

    fn over(&self) -> bool {
        self.keys.last().is_none_or(|k| self.elapsed >= k.0)
    }
}

impl Player {
    /// Carries the character along `dir` (on the ground plane) as `keys`
    /// say: the distance (game units) covered at each time (seconds).
    /// Refused for a curve that goes nowhere. A swimmer's waits for it to
    /// be out of the water.
    pub fn dash(&mut self, dir: Vec2, keys: &[(f32, f32)]) -> bool {
        let Some(dash) = Dash::new(dir, keys, self.grounded()) else {
            return false;
        };
        self.drop_shake();
        self.knock = Vec2::ZERO;
        self.dash = Some(dash);
        true
    }

    /// Whether a dash carries it (one waiting in the water does not).
    pub fn dashing(&self) -> bool {
        self.dash
            .as_ref()
            .is_some_and(|d| d.elapsed > 0.0 || !self.swimming)
    }

    /// Ends the dash where it is.
    pub fn end_dash(&mut self) {
        self.dash = None;
    }

    /// One fixed step of a dash. False without one (or one that water
    /// ended): the step is walked.
    pub(super) fn dash_step(&mut self, world: &mut CollisionWorld, facing: Vec2, dt: f32) -> bool {
        if self.can_swim && self.dash.is_some() && self.deep(world) {
            // One not begun waits.
            if self.dash.as_ref().is_some_and(|d| d.elapsed > 0.0) {
                self.dash = None;
            }
            return false;
        }
        let Some(mut dash) = self.dash.take() else {
            return false;
        };
        if dash.elapsed == 0.0 {
            dash.level = self.grounded();
            // It waited in the water, and is out.
            if std::mem::take(&mut self.swimming) {
                let facing = facing.try_normalize().filter(|f| f.is_finite());
                dash.dir = facing.unwrap_or(dash.dir);
            }
        }
        self.prev_feet = self.feet;
        dash.elapsed += dt;
        let ahead = dash.at(dash.elapsed);
        let way = ahead - dash.covered;
        dash.covered = ahead;
        let pieces = ((way / self.cfg.radius.max(1.0)).ceil() as usize).clamp(1, MAX_PIECES);
        let piece = dash.dir * to_havok(way / pieces as f32);
        let desired = Vector::new(piece.x, piece.y, 0.0);
        let speed = to_havok((way / dt).min(self.cfg.movement.sprint.forward));
        let mut kcc = self.kcc;
        kcc.snap_to_ground = None;
        self.vz = 0.0;
        for _ in 0..pieces {
            let from = self.feet;
            let mut touched: Vec<(ColliderHandle, Vector, Vector)> = Vec::new();
            let mv = {
                let queries = world.character_queries(self.capsule_key);
                let pos = self.centre();
                kcc.move_shape(dt, &queries, &*self.shape, &pos, desired, |c| {
                    touched.push((c.handle, c.hit.normal1, c.hit.witness1));
                })
            };
            self.feet = game_point(havok_point(from) + mv.translation);
            self.grounded = mv.grounded;
            if let Some(key) = self.capsule_key {
                world.move_actor(key, self.feet);
            }
            if self.grounded {
                self.fall.stand(self.feet.z, false);
            } else if dash.level {
                self.fall.carried(self.feet.z);
            } else {
                self.fall.air(from.z, self.feet.z, 0.0);
            }
            // Triggers are told of the player alone.
            if self.capsule_key.is_none_or(|k| k == PLAYER) {
                self.sense(world);
            }
            for (handle, normal, at) in touched {
                let into = -Vector::new(normal.x, normal.y, 0.0);
                if let Some(into) = into.try_normalize() {
                    let closing = speed * dash.dir.dot(Vec2::new(into.x, into.y));
                    if closing > 0.0 {
                        world.push(handle, into, closing, self.cfg.mass, Some(at));
                    }
                }
            }
        }
        if !dash.over() {
            self.dash = Some(dash);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::world::STEP;
    use crate::{LayerMask, PlayerConfig};

    /// A curve that covers `far` at an even pace in half a second.
    fn even(far: f32) -> [(f32, f32); 1] {
        [(0.5, far)]
    }

    /// A floor under x < `end`, with its top at 0, and what `add` puts in.
    fn world(end: f32, add: impl FnOnce(&mut CollisionWorld)) -> CollisionWorld {
        let source: crate::ModelSource = std::sync::Arc::new(|p: &str| Err(p.to_owned()));
        let mut w = CollisionWorld::new(source, 1, LayerMask::CHARACTER_DEFAULT);
        cuboid(
            &mut w,
            Vec3::new(end - 4000.0, 0.0, -35.0),
            Vec3::new(4000.0, 2000.0, 35.0),
        );
        add(&mut w);
        assert!(w.settle(Duration::from_secs(5)));
        w
    }

    fn cuboid(w: &mut CollisionWorld, centre: Vec3, half: Vec3) {
        let h = half / crate::HAVOK_SCALE;
        w.insert_shape(SharedShape::cuboid(h.x, h.y, h.z), centre);
    }

    fn standing(w: &mut CollisionWorld) -> Player {
        let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, 0.0, 1.0));
        steps(&mut p, w, 0.3);
        assert!(p.grounded());
        p
    }

    fn steps(p: &mut Player, w: &mut CollisionWorld, seconds: f32) {
        for _ in 0..(seconds / STEP).round() as usize {
            p.step(w, &MoveInput::default(), STEP);
        }
    }

    #[test]
    fn a_dash_goes_as_far_as_its_curve_whatever_the_keys_say() {
        let mut w = world(4000.0, |_| {});
        let mut p = standing(&mut w);
        assert!(p.dash(Vec2::X, &[(0.1, 100.0), (0.5, 1000.0)]));
        let back = MoveInput {
            wish: -Vec2::X,
            jump: true,
            ..Default::default()
        };
        for _ in 0..(0.5 / STEP) as usize + 1 {
            p.step(&mut w, &back, STEP);
        }
        assert!(!p.dashing());
        assert!((p.feet().x - 1000.0).abs() < 3.0, "{}", p.feet());
        assert!(p.feet().z.abs() < 2.0, "{}", p.feet());
        assert_eq!(p.take_fall(), None);
    }

    #[test]
    fn a_thin_wall_stops_it_and_a_step_does_not() {
        // A step 24 high at 200, a wall 2 thick at 600.
        let mut w = world(4000.0, |w| {
            cuboid(
                w,
                Vec3::new(300.0, 0.0, 12.0),
                Vec3::new(100.0, 500.0, 12.0),
            );
            cuboid(
                w,
                Vec3::new(600.0, 0.0, 100.0),
                Vec3::new(1.0, 500.0, 100.0),
            );
        });
        let mut p = standing(&mut w);
        // The whole way in one step.
        assert!(p.dash(Vec2::X, &[(STEP * 0.5, 2000.0)]));
        steps(&mut p, &mut w, STEP);
        let x = p.feet().x;
        assert!(x > 560.0 && x < 600.0 - 20.0, "{}", p.feet());
    }

    #[test]
    fn off_a_ledge_it_stays_level_and_falls_from_there() {
        let mut w = world(200.0, |w| {
            cuboid(
                w,
                Vec3::new(2000.0, 0.0, -635.0),
                Vec3::new(4000.0, 500.0, 35.0),
            );
        });
        let mut p = standing(&mut w);
        assert!(p.dash(Vec2::X, &even(1000.0)));
        steps(&mut p, &mut w, 0.4);
        assert!(p.feet().x > 600.0 && p.feet().z > -2.0, "{}", p.feet());
        steps(&mut p, &mut w, 2.0);
        assert!((p.feet().z + 600.0).abs() < 3.0, "{}", p.feet());
        let fell = p.take_fall().expect("a fall");
        assert!((fell - 600.0).abs() < 8.0, "{fell}");
    }

    #[test]
    fn a_trigger_passed_within_one_step_is_entered_and_left() {
        let mut w = crate::world::tests::world();
        cuboid(
            &mut w,
            Vec3::new(0.0, 0.0, -35.0),
            Vec3::new(3000.0, 500.0, 35.0),
        );
        w.add_reference(
            21,
            "meshes/trigger.nif",
            glam::Mat4::from_translation(Vec3::new(500.0, 0.0, 60.0)),
        );
        assert!(w.settle(Duration::from_secs(5)));
        let mut p = standing(&mut w);
        p.sense(&mut w);
        assert!(w.take_trigger_events().is_empty());
        assert!(p.dash(Vec2::X, &[(STEP * 0.5, 2000.0)]));
        steps(&mut p, &mut w, STEP);
        let entered: Vec<bool> = w.take_trigger_events().iter().map(|e| e.entered).collect();
        assert_eq!(entered, [true, false]);
    }

    #[test]
    fn a_ramp_is_climbed_and_an_actor_is_gone_round() {
        // A ramp of about 20 degrees up from x = 200.
        let mut w = world(4000.0, |w| {
            // (along, height) of the wedge's side.
            let points: Vec<Vector> = [(0.0, -2.0), (800.0, 290.0), (800.0, -2.0)]
                .iter()
                .flat_map(|&(x, z)| [-400.0, 400.0].map(|y| Vec3::new(x, y, z)))
                .map(|p| Vector::new(p.x, p.y, p.z) / crate::HAVOK_SCALE)
                .collect();
            let wedge = SharedShape::convex_hull(&points).expect("a hull");
            w.insert_shape(wedge, Vec3::new(200.0, 0.0, 0.0));
        });
        let mut p = standing(&mut w);
        assert!(p.dash(Vec2::X, &even(600.0)));
        steps(&mut p, &mut w, 0.5);
        assert!(p.feet().z > 100.0 && p.feet().x > 450.0, "{}", p.feet());

        let mut w = world(4000.0, |_| {});
        let mut p = standing(&mut w);
        w.set_actor(7, Vec3::new(300.0, 0.0, 0.0), 22.0, 128.0);
        assert!(p.dash(Vec2::X, &[(STEP * 0.5, 2000.0)]));
        steps(&mut p, &mut w, STEP);
        // Slid round its side, as a walker is: never through it.
        assert!(p.feet().y.abs() > 2.0 * 22.0 - 2.0, "{}", p.feet());
    }

    #[test]
    fn a_dash_in_the_middle_of_a_fall_keeps_its_height() {
        let mut w = world(4000.0, |_| {});
        let mut p = standing(&mut w);
        p.teleport(Vec3::new(0.0, 0.0, 1.0));
        steps(&mut p, &mut w, 0.3);
        p.knock(Vec3::new(0.0, 0.0, 900.0));
        steps(&mut p, &mut w, 0.6);
        let top = p.feet().z;
        assert!(top > 200.0, "{top}");
        assert!(p.dash(Vec2::X, &even(500.0)));
        steps(&mut p, &mut w, 3.0);
        let fell = p.take_fall().expect("a fall");
        assert!(fell >= top - 8.0, "{fell} {top}");
    }

    #[test]
    fn what_puts_or_pushes_the_character_ends_it() {
        let mut w = world(4000.0, |_| {});
        let ends: [fn(&mut Player); 5] = [
            |p| p.teleport(Vec3::new(0.0, 0.0, 1.0)),
            |p| p.stand_at(Vec3::ZERO),
            |p| p.knock(Vec3::new(0.0, 100.0, 0.0)),
            Player::forget_fall,
            Player::end_dash,
        ];
        for end in ends {
            let mut p = standing(&mut w);
            assert!(p.dash(Vec2::X, &even(1000.0)));
            end(&mut p);
            assert!(!p.dashing());
        }
    }

    #[test]
    fn a_swimmer_s_dash_goes_once_it_is_out_of_the_water() {
        let mut w = world(4000.0, |_| {});
        w.set_water(1, Vec2::splat(-4000.0), Vec2::splat(4000.0), 500.0);
        let mut p = standing(&mut w);
        p.set_can_swim(true);
        steps(&mut p, &mut w, 0.5);
        assert!(p.swimming());
        assert!(p.dash(Vec2::X, &even(1000.0)));
        steps(&mut p, &mut w, 1.0);
        let x = p.feet().x;
        assert!(!p.dashing() && x.abs() < 1.0, "{}", p.feet());
        w.set_water(1, Vec2::splat(-4000.0), Vec2::splat(4000.0), -500.0);
        // It has turned since: it goes the way it faces now.
        let input = MoveInput {
            facing: Vec2::Y,
            ..MoveInput::default()
        };
        let y = p.feet().y;
        p.step(&mut w, &input, STEP);
        assert!(p.dashing() && !p.swimming(), "no swimmer's pose");
        for _ in 0..(1.5 / STEP) as usize {
            p.step(&mut w, &input, STEP);
        }
        assert!((p.feet().y - y - 1000.0).abs() < 30.0, "{}", p.feet());
        assert!((p.feet().x - x).abs() < 1.0, "{}", p.feet());
    }

    #[test]
    fn a_curve_of_nonsense_is_refused_or_kept_in_bounds() {
        let mut w = world(4000.0, |_| {});
        let mut p = standing(&mut w);
        for keys in [
            &[][..],
            &[(0.0, 100.0)],
            &[(-1.0, 100.0)],
            &[(f32::NAN, 100.0)],
            &[(0.5, f32::NAN)],
            &[(0.5, f32::INFINITY)],
            &[(0.5, 0.0)],
            &[(0.5, -100.0)],
            &[(1.0e30, 100.0)],
        ] {
            assert!(!p.dash(Vec2::X, keys), "{keys:?}");
        }
        for dir in [
            Vec2::ZERO,
            Vec2::new(f32::NAN, 0.0),
            Vec2::splat(f32::INFINITY),
        ] {
            assert!(!p.dash(dir, &even(100.0)), "{dir}");
        }
        assert!(p.dash(Vec2::X, &[(0.1, 1.0e30), (0.2, 1.0)]));
        steps(&mut p, &mut w, 0.3);
        assert!(!p.dashing() && p.feet().is_finite());
        assert!(p.feet().x <= MAX_DASH + 1.0, "{}", p.feet());
    }
}
