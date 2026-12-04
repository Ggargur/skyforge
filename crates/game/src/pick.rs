//! The crosshair: which reference the camera looks at.
//!
//! A ray from the camera is tested against the world-space bounds of each
//! candidate instance (its model's box under its transform). That is a
//! coarse test: a rotated box is replaced by its enclosing axis-aligned
//! box, so a ray can hit the corner of the box beside a thin object. The
//! original's pick uses the collision of the 3D; this is enough for the
//! activate key until physics exists.

use glam::Vec3;
use sky_render::Aabb;

/// How far the activate key reaches, in units (the original's default
/// activation range is much shorter; the viewer's camera flies, so this is
/// a viewer choice, not a game value).
pub const ACTIVATE_REACH: f32 = 512.0;

/// Distance along the ray at which it enters `b`. `None` when it misses,
/// when the box is behind the origin, or when the origin is inside the box
/// (a room shell is not what the player points at).
pub fn ray_enters(origin: Vec3, dir: Vec3, b: &Aabb) -> Option<f32> {
    let mut near = f32::NEG_INFINITY;
    let mut far = f32::INFINITY;
    for axis in 0..3 {
        let (o, d) = (origin[axis], dir[axis]);
        let (lo, hi) = (b.min[axis], b.max[axis]);
        if d.abs() < 1e-9 {
            if o < lo || o > hi {
                return None;
            }
            continue;
        }
        let (t0, t1) = ((lo - o) / d, (hi - o) / d);
        near = near.max(t0.min(t1));
        far = far.min(t0.max(t1));
    }
    (near <= far && near > 0.0).then_some(near)
}

/// The candidate hit first within `reach`, with its distance; ties go to
/// the earlier candidate. `dir` need not be normalised.
pub fn nearest<T>(
    origin: Vec3,
    dir: Vec3,
    reach: f32,
    candidates: impl IntoIterator<Item = (T, Aabb)>,
) -> Option<(T, f32)> {
    let dir = dir.try_normalize()?;
    candidates
        .into_iter()
        .filter_map(|(t, b)| ray_enters(origin, dir, &b).map(|d| (t, d)))
        .filter(|&(_, d)| d <= reach)
        .reduce(|best, c| if c.1 < best.1 { c } else { best })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(centre: Vec3, half: f32) -> Aabb {
        Aabb {
            min: centre - Vec3::splat(half),
            max: centre + Vec3::splat(half),
        }
    }

    #[test]
    fn a_ray_enters_the_box_in_front_of_it() {
        let b = cube(Vec3::new(100.0, 0.0, 0.0), 10.0);
        let t = ray_enters(Vec3::ZERO, Vec3::X, &b).expect("hit");
        assert!((t - 90.0).abs() < 1e-4);
        // Looking away, or sideways past it, misses.
        assert!(ray_enters(Vec3::ZERO, Vec3::NEG_X, &b).is_none());
        assert!(ray_enters(Vec3::ZERO, Vec3::Y, &b).is_none());
        assert!(ray_enters(Vec3::new(0.0, 11.0, 0.0), Vec3::X, &b).is_none());
        // A ray parallel to a face but inside its slab still hits.
        assert!(ray_enters(Vec3::new(0.0, 9.0, 0.0), Vec3::X, &b).is_some());
    }

    #[test]
    fn a_box_around_the_origin_is_not_picked() {
        let shell = cube(Vec3::ZERO, 1000.0);
        assert!(ray_enters(Vec3::ZERO, Vec3::X, &shell).is_none());
    }

    #[test]
    fn the_nearest_box_within_reach_wins() {
        let boxes = [
            ("far", cube(Vec3::new(400.0, 0.0, 0.0), 10.0)),
            ("near", cube(Vec3::new(200.0, 0.0, 0.0), 10.0)),
            ("aside", cube(Vec3::new(100.0, 90.0, 0.0), 10.0)),
        ];
        // The direction is normalised for the caller.
        let (who, d) = nearest(Vec3::ZERO, Vec3::new(5.0, 0.0, 0.0), 512.0, boxes).expect("hit");
        assert_eq!(who, "near");
        assert!((d - 190.0).abs() < 1e-3);
        // Out of reach: nothing.
        assert!(nearest(Vec3::ZERO, Vec3::X, 100.0, boxes).is_none());
        // Zero direction: nothing, not a panic.
        assert!(nearest(Vec3::ZERO, Vec3::ZERO, 512.0, boxes).is_none());
    }
}
