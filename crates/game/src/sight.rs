//! What a line of sight question of a script
//! ([`sky_runtime::sight`]) is answered from: a viewer's eye and view,
//! three points of the target (top, middle and bottom) and a ray against
//! the collision to each. One clear ray is enough.
//!
//! The player sees with the camera: a point out of the picture is not
//! seen (the description of `HasLOS` at papyrus.bellcube.dev, which also
//! names the three checks). An actor sees as it does in
//! [`crate::combat::detection`]: within its view cone and reach.
//! TODO(unverified): the description says nothing of an actor's cone or
//! reach, nor of how far the player sees, nor of where the three points
//! are.

use glam::Vec3;
use sky_physics::CollisionWorld;

/// The picture's width over its height the player's view is taken with.
/// TODO(unverified): the window may be another shape.
const ASPECT: f32 = 16.0 / 9.0;
/// How near an object's point a ray has to get at least: what it stands
/// on or hangs from is hit short of it. The markers a word wall's script
/// looks for are up to some 24 units inside the wall in High Gate Ruins,
/// and its word is learned only with `HasLOS` on them.
/// TODO(unverified): the original's own slack.
const LEAST_SLACK: f32 = 32.0;

/// The camera the player looks through.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Eye {
    pub position: Vec3,
    /// The direction looked in, of length one.
    pub forward: Vec3,
    /// Radians, vertical.
    pub fov_y: f32,
}

impl Eye {
    /// Whether `point` is in the picture.
    pub fn frames(&self, point: Vec3) -> bool {
        let to = point - self.position;
        let depth = to.dot(self.forward);
        let right = self.forward.cross(Vec3::Z).normalize_or_zero();
        let up = right.cross(self.forward);
        let tall = depth * (self.fov_y * 0.5).tan();
        depth > 0.0 && to.dot(up).abs() <= tall && to.dot(right).abs() <= tall * ASPECT
    }
}

/// What is looked at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Looked {
    pub points: [Vec3; 3],
    /// How short of a point a ray may stop and still have reached it: an
    /// object's own collision is around its points.
    pub slack: f32,
}

impl Looked {
    /// A body `height` tall standing at `feet`.
    pub fn actor(feet: Vec3, height: f32) -> Looked {
        Looked {
            points: [0.95, 0.5, 0.1].map(|share| feet + Vec3::Z * height * share),
            slack: 0.0,
        }
    }

    /// An object at `at` whose base has the bounds `min` to `max`
    /// (`OBND`; zero for a marker).
    pub fn object(at: Vec3, min: Vec3, max: Vec3) -> Looked {
        let mid = (min.z + max.z) * 0.5;
        let across = (max.x - min.x).max(max.y - min.y) * 0.5;
        Looked {
            points: [max.z, mid, min.z].map(|z| at + Vec3::Z * z),
            slack: across.max(LEAST_SLACK),
        }
    }

    /// Whether one of the points `wanted` is reached from `from`; without
    /// collision nothing is in the way.
    pub fn seen_from(
        &self,
        from: Vec3,
        world: Option<&CollisionWorld>,
        wanted: impl Fn(Vec3) -> bool,
    ) -> bool {
        self.points.iter().any(|&p| {
            let way = p - from;
            let length = way.length();
            length.is_finite()
                && wanted(p)
                && world.is_none_or(|w| {
                    w.world_ray(from, way, length)
                        .is_none_or(|hit| hit >= length - self.slack)
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eye() -> Eye {
        Eye {
            position: Vec3::ZERO,
            forward: Vec3::X,
            fov_y: 60f32.to_radians(),
        }
    }

    #[test]
    fn the_camera_sees_what_is_in_its_picture() {
        assert!(eye().frames(Vec3::new(1000.0, 0.0, 0.0)));
        assert!(!eye().frames(Vec3::new(-1000.0, 0.0, 0.0)), "behind");
        // Wider than tall.
        assert!(eye().frames(Vec3::new(1000.0, 900.0, 0.0)));
        assert!(!eye().frames(Vec3::new(1000.0, 0.0, 900.0)));
        assert!(!eye().frames(Vec3::splat(f32::NAN)));
    }

    #[test]
    fn one_point_wanted_and_clear_is_enough() {
        let body = Looked::actor(Vec3::new(100.0, 0.0, 0.0), 100.0);
        assert!(body.seen_from(Vec3::ZERO, None, |p| p.z > 90.0));
        assert!(!body.seen_from(Vec3::ZERO, None, |_| false));
        let nowhere = Looked::object(Vec3::splat(f32::INFINITY), Vec3::ZERO, Vec3::ZERO);
        assert!(!nowhere.seen_from(Vec3::ZERO, None, |_| true));
    }
}
