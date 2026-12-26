//! The way out for a capsule the controller cannot move.
//!
//! The controller's shape casts report a hit at once for a capsule that
//! starts within the skin's width of a face, or inside a mesh, even when
//! the move runs along the face or leaves it: between a few faces, or
//! overlapping one, no direction is left. It then keeps the character
//! there for good.

use rapier3d::control::CharacterLength;
use rapier3d::geometry::BoundingVolume;
use rapier3d::math::{Pose, Vector};
use rapier3d::pipeline::QueryPipeline;
use rapier3d::prelude::Ray;

use super::Player;
use crate::units::{game_point, havok_point, to_havok};

/// Passes over the contacts: a push out of one face can be into the next.
const PASSES: usize = 8;

/// How a freed capsule gets out, and whether it was inside something.
pub(super) struct Freed {
    pub by: Vector,
    pub feet: glam::Vec3,
    pub overlapped: bool,
}

impl Player {
    /// The feet taken out to twice the skin's width from what the capsule
    /// at `feet` touches or overlaps, no further than two radii and never
    /// across anything. `None`: nothing to get out of, or no such way.
    pub(super) fn unwedge(&self, queries: &QueryPipeline, feet: glam::Vec3) -> Option<Freed> {
        let CharacterLength::Absolute(skin) = self.kcc.offset else {
            return None;
        };
        // Two capsules on the same spot are this far apart once freed.
        let most = to_havok(2.0 * self.cfg.radius);
        let start = self.centre_at(feet);
        let mut moved = Vector::ZERO;
        let mut overlapped = false;
        for pass in 0..PASSES {
            let pos = Pose::from_translation(moved) * start;
            let near = self.shape.compute_aabb(&pos).loosened(2.0 * skin);
            let mut pushed = false;
            for (_, collider) in queries.intersect_aabb_conservative(near) {
                let at = Pose::from_translation(moved) * start;
                let pos12 = at.inv_mul(collider.position());
                let Ok(Some(c)) =
                    queries
                        .dispatcher
                        .contact(&pos12, &*self.shape, collider.shape(), 2.0 * skin)
                else {
                    continue;
                };
                // Loose clutter gives way to the push of walking into it,
                // but not one that is already inside it.
                let loose = collider.parent().and_then(|b| queries.bodies.get(b));
                if loose.is_some_and(|b| b.is_dynamic()) && c.dist > -skin {
                    continue;
                }
                overlapped |= pass == 0 && c.dist < -skin;
                let push = 2.0 * skin - c.dist;
                if push > 0.1 * skin {
                    // `normal1` points from the capsule to the obstacle.
                    moved -= at.rotation * c.normal1 * push.min(most);
                    pushed = true;
                }
            }
            if !pushed {
                break;
            }
        }
        let far = moved.length();
        if !(far > 0.0 && far <= most) || !self.clear(queries, start.translation, moved) {
            return None;
        }
        Some(Freed {
            by: moved,
            feet: game_point(havok_point(feet) + moved),
            overlapped,
        })
    }

    /// Whether the capsule's axis meets nothing on its way by `moved`: it
    /// does not come out on a wall's other side. A solid the axis starts
    /// in (another's capsule, a box) is what it is getting out of.
    fn clear(&self, queries: &QueryPipeline, centre: Vector, moved: Vector) -> bool {
        let half = (to_havok(self.cfg.height) * 0.5 - to_havok(self.cfg.radius)).max(0.0);
        [-half, 0.0, half].into_iter().all(|z| {
            let from = centre + Vector::new(0.0, 0.0, z);
            queries
                .intersect_ray(Ray::new(from, moved), 1.0, false)
                .all(|(_, c, _)| c.shape().contains_point(c.position(), from))
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use glam::{Vec2, Vec3};
    use rapier3d::math::Vector;
    use rapier3d::prelude::SharedShape;

    use crate::player::{MoveInput, Player, PlayerConfig};
    use crate::units::to_havok;
    use crate::world::{CollisionWorld, STEP};

    /// A floor at z = 0 and the faces `quads` (game units, corners in
    /// order), as one mesh each.
    fn room(quads: &[[Vec3; 4]]) -> CollisionWorld {
        let source: crate::loader::ModelSource = Arc::new(|p: &str| Err(format!("{p}: no files")));
        let mut w = CollisionWorld::new(source, 1, crate::LayerMask::CHARACTER_DEFAULT);
        let floor = [
            Vec3::new(-2000.0, -2000.0, 0.0),
            Vec3::new(2000.0, -2000.0, 0.0),
            Vec3::new(2000.0, 2000.0, 0.0),
            Vec3::new(-2000.0, 2000.0, 0.0),
        ];
        for q in std::iter::once(&floor).chain(quads) {
            let points = q.map(|p| Vector::new(to_havok(p.x), to_havok(p.y), to_havok(p.z)));
            let mesh = SharedShape::trimesh(points.to_vec(), vec![[0, 1, 2], [0, 2, 3]]);
            w.insert_shape(mesh.expect("a mesh"), Vec3::ZERO);
        }
        assert!(w.settle(Duration::from_secs(5)));
        w
    }

    /// A wall across x = `x`, from the floor to over the head.
    fn wall(x: f32) -> [Vec3; 4] {
        [
            Vec3::new(x, -500.0, -10.0),
            Vec3::new(x, 500.0, -10.0),
            Vec3::new(x, 500.0, 300.0),
            Vec3::new(x, -500.0, 300.0),
        ]
    }

    #[test]
    fn nobody_comes_out_on_the_other_side_of_a_wall() {
        // The wall runs through the capsule, the axis short of it.
        for x in [1.0, 6.0, 15.0] {
            let mut w = room(&[wall(x)]);
            for i in 0..8 {
                let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, 0.0, 0.5));
                let input = MoveInput {
                    wish: Vec2::from_angle(i as f32 * std::f32::consts::FRAC_PI_4),
                    ..MoveInput::default()
                };
                for _ in 0..120 {
                    p.step(&mut w, &input, STEP);
                    assert!(p.feet().x < x, "{x}: {}", p.feet());
                }
            }
        }
    }

    #[test]
    fn walking_into_a_wall_stays_where_it_stops() {
        let mut w = room(&[wall(60.0)]);
        let mut p = Player::new(PlayerConfig::default(), Vec3::new(0.0, 0.0, 0.5));
        let input = MoveInput {
            wish: Vec2::X,
            ..MoveInput::default()
        };
        for _ in 0..60 {
            p.step(&mut w, &input, STEP);
        }
        let at = p.feet();
        for _ in 0..60 {
            p.step(&mut w, &input, STEP);
            assert!(p.feet().distance(at) < 1.0, "{at} {}", p.feet());
        }
    }
}
