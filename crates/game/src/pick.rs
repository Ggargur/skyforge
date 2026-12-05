//! The crosshair: which reference the camera looks at.
//!
//! A ray from the camera is first tested against the world-space bounds of
//! each shown instance (its model's box under its transform, enlarged to
//! an axis-aligned box). Where the box is reached, the model's triangles
//! decide when the scene knows them ([`SceneSink::ray_hit`]); otherwise
//! the box does, which can hit the corner of a box beside a thin object.
//!
//! Statics never activate, but their triangles stop the ray: a reference
//! behind a wall is not picked (#55). A static whose triangles are not
//! known yet does not occlude. The original picks against collision
//! geometry; render triangles stand in for it until physics exists.

use glam::{Mat4, Vec3};
use sky_loadorder::GlobalFormId;
use sky_render::{Aabb, ray_box};

use crate::sink::SceneSink;

/// How far behind a static surface a target still counts as reached, in
/// units: a door set flush into its frame is not hidden by the frame.
pub const OCCLUSION_TOLERANCE: f32 = 1.0;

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

/// A shown instance the crosshair may reach.
#[derive(Debug, Clone, Copy)]
pub struct Candidate<'a> {
    pub id: GlobalFormId,
    pub model: &'a str,
    pub transform: Mat4,
    /// False for statics: they only occlude.
    pub activatable: bool,
}

/// The activatable candidate the ray reaches first within `reach`, with
/// its distance, unless a static's triangles are nearer (see the module
/// docs). `dir` need not be normalised.
pub fn first<'a>(
    origin: Vec3,
    dir: Vec3,
    reach: f32,
    candidates: impl IntoIterator<Item = Candidate<'a>>,
    scene: &dyn SceneSink,
) -> Option<(GlobalFormId, f32)> {
    let dir = dir.try_normalize()?;
    let mut best: Option<(GlobalFormId, f32)> = None;
    let mut wall = f32::INFINITY;
    for c in candidates {
        let Some(local) = scene.model_bounds(c.model) else {
            continue;
        };
        let b = local.transformed(&c.transform);
        if c.activatable {
            let Some(at_box) = ray_enters(origin, dir, &b) else {
                continue;
            };
            if at_box > reach {
                continue;
            }
            let t = if scene.has_triangles(c.model) {
                match scene.ray_hit(c.model, &c.transform, origin, dir) {
                    Some(t) => t,
                    None => continue,
                }
            } else {
                at_box
            };
            if t <= reach && best.is_none_or(|(_, bt)| t < bt) {
                best = Some((c.id, t));
            }
        } else {
            let Some((near, _)) = ray_box(origin, dir, &b) else {
                continue;
            };
            if near > reach || near > wall {
                continue;
            }
            if let Some(t) = scene.ray_hit(c.model, &c.transform, origin, dir) {
                wall = wall.min(t);
            }
        }
    }
    best.filter(|&(_, t)| t <= wall + OCCLUSION_TOLERANCE)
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
