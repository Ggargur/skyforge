//! The crosshair: which reference the camera looks at.
//!
//! A living actor is met on the bodies of its skeleton's ragdoll, posed
//! as it is drawn (seated, lying, a small creature or a dragon), and on
//! its capsule when no pose is known
//! ([`sky_physics::CollisionWorld::actor_ray`]). It hides what is behind
//! it, as anything that activates does.
//! TODO(unverified): what the original's pick meets on an actor.
//!
//! The original picks against collision geometry, so a reference's
//! collision decides where it is reached when it has some in the world
//! ([`CollisionRays`]: a door, a simulated barrel, a table). A reference
//! without collision (a banner, a rug, a mesh whose collision is not built
//! yet) falls back to the render side: a ray from the camera is tested
//! against the world-space bounds of the instance (its model's box under
//! its transform, enlarged to an axis-aligned box); where the box is
//! reached, the model's triangles decide when the scene knows them
//! ([`SceneSink::ray_hit`]); otherwise the box does, which can hit the
//! corner of a box beside a thin object.
//!
//! A talking activator whose model has no such triangle (the Augur of
//! Dunlain draws only effects) is met on the shapes the model hides.
//! TODO(unverified): what the original's pick meets on it.
//!
//! Statics never activate, but their collision (or triangles) stops the
//! ray: a reference behind a wall is not picked (#55). One exception: a
//! static placed at the place and turn of the reference, all but exactly
//! ([`FRAME_PLACE`], [`FRAME_TURN`]), is the piece it is built into, and
//! does not hide what lies no deeper than [`FRAME_DEPTH`] under its
//! surface. The etched tablets on the way to High Hrothgar are such: the
//! plate that is activated lies behind the collision of the stone it
//! stands in.
//! TODO(unverified): how the original's pick reaches them (its settings
//! name a pick radius, `fActivatePickRadius`).
//!
//! A static with neither collision nor triangles known yet does not
//! occlude. The same goes for references the
//! player cannot activate: a base without a name (`FULL`), such as the
//! practice dummies or an unnamed activator ([`PickRole::Occlude`]).
//! Water (an activator with a water type) and trigger volumes are not
//! seen by the ray at all ([`PickRole::Ignore`]), as the original's
//! activation pick passes through its water and trigger layers (#144).
//!
//! # Reach
//!
//! The activate key reaches `fActivatePickLength` units (the game
//! setting; [`DEFAULT_ACTIVATE_REACH`], the engine's default, when no
//! plugin sets it, which vanilla's masters do not). The ray is the one
//! through the crosshair, measured from where it passes the player's eye
//! (#139): in third person the camera stands behind the player, and
//! nothing between the two is picked or stops the ray
//! ([`crate::view::crosshair_origin`]).
//! TODO(unverified): where the original measures its third-person reach
//! from; telekinesis is not used: the viewer has none.

use glam::{Mat4, Vec3};
use sky_loadorder::GlobalFormId;
use sky_render::{Aabb, BonePose, ray_box};
use sky_world::World;

use crate::sink::SceneSink;

/// How far behind a static surface a target still counts as reached, in
/// units: a door set flush into its frame is not hidden by the frame.
pub const OCCLUSION_TOLERANCE: f32 = 1.0;

/// How far under the surface of the static it is built into a reference is
/// still reached, in units: twice the default of the original's
/// `fActivatePickRadius`, 16 (Step Mods wiki, "Guide:Skyrim INI/Interface").
/// TODO(unverified): the original's rule.
pub const FRAME_DEPTH: f32 = 32.0;

/// How far from the static's place, in units along each axis, and from its
/// turn, in each component of the axes, a reference built into it may
/// stand: the plate of the second tablet on the way to High Hrothgar
/// (000B830F) is 2.6 units and 0.025 radians off its stone.
/// TODO(unverified): the original's rule.
pub const FRAME_PLACE: f32 = 4.0;
/// See [`FRAME_PLACE`].
pub const FRAME_TURN: f32 = 0.05;

/// How far the activate key reaches, in units, when the load order does
/// not set `fActivatePickLength`: the engine's default for that setting
/// (UESP, "Skyrim:Game Settings").
pub const DEFAULT_ACTIVATE_REACH: f32 = 180.0;

/// The activation reach of the load order: `fActivatePickLength`, else
/// [`DEFAULT_ACTIVATE_REACH`]. Reads the settings: call once, at boot.
pub fn activate_reach(world: &World<'_>) -> f32 {
    sky_world::settings::float_settings(world, &["fActivatePickLength"])
        .first()
        .copied()
        .flatten()
        .filter(|r| r.is_finite() && *r > 0.0)
        .unwrap_or(DEFAULT_ACTIVATE_REACH)
}

/// What a reference is to the crosshair (see the module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PickRole {
    /// The player can activate it: the crosshair shows its prompt.
    #[default]
    Activate,
    /// [`PickRole::Activate`] of a talking activator: one whose model has
    /// nothing for the ray to meet is met on its hidden shapes.
    Talker,
    /// It stops the ray but cannot be activated (statics, nameless
    /// bases).
    Occlude,
    /// The ray passes through it (water, trigger volumes).
    Ignore,
}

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

/// Where rays meet the collision of references, by reference.
pub trait CollisionRays {
    /// Where the ray first crosses the solid collision of reference `key`
    /// within `max` units: `None` when it has no collision to pick against
    /// (fall back to the render side), `Some(None)` for a miss.
    fn ray(&self, key: u64, origin: Vec3, dir: Vec3, max: f32) -> Option<Option<f32>>;

    /// The same for the living actor `key`, drawn as `pose` says (asked
    /// for only when the ray passes near): `None` when it is none.
    fn actor_ray(
        &self,
        _key: u64,
        _origin: Vec3,
        _dir: Vec3,
        _max: f32,
        _pose: &dyn Fn() -> Option<BonePose>,
    ) -> Option<Option<f32>> {
        None
    }
}

/// No collision anywhere: everything picks against the render side.
pub struct NoCollision;

impl CollisionRays for NoCollision {
    fn ray(&self, _: u64, _: Vec3, _: Vec3, _: f32) -> Option<Option<f32>> {
        None
    }
}

/// A shown instance the crosshair may reach.
#[derive(Debug, Clone, Copy)]
pub struct Candidate<'a> {
    pub id: GlobalFormId,
    pub model: &'a str,
    pub transform: Mat4,
    pub role: PickRole,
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
    collision: &dyn CollisionRays,
) -> Option<(GlobalFormId, f32)> {
    let dir = dir.try_normalize()?;
    let mut best: Option<(GlobalFormId, f32, Mat4)> = None;
    let mut wall = Wall::default();
    for c in candidates {
        if c.role == PickRole::Ignore {
            continue;
        }
        let activatable = matches!(c.role, PickRole::Activate | PickRole::Talker);
        // Collision first, where the reference has some.
        let pose = || scene.actor_pose(c.model);
        let solid = collision
            .actor_ray(c.id.0, origin, dir, reach, &pose)
            .or_else(|| collision.ray(c.id.0, origin, dir, reach));
        if let Some(hit) = solid {
            let Some(t) = hit else {
                continue;
            };
            if activatable {
                if t <= reach && best.is_none_or(|(_, bt, _)| t < bt) {
                    best = Some((c.id, t, c.transform));
                }
            } else {
                wall.add(t, c.transform);
            }
            continue;
        }
        // A model with no bounds of its own may still have these.
        if c.role == PickRole::Talker
            && let Some(t) = scene.hidden_hit(c.model, &c.transform, origin, dir)
        {
            if t <= reach && best.is_none_or(|(_, bt, _)| t < bt) {
                best = Some((c.id, t, c.transform));
            }
            continue;
        }
        let Some(local) = scene.model_bounds(c.model) else {
            continue;
        };
        let b = local.transformed(&c.transform);
        if activatable {
            // Triangles answer for themselves, also from inside their
            // box (a tall bush's holds the eye of who stands by it); a
            // box alone is picked only from outside.
            let t = if scene.has_triangles(c.model) {
                if ray_box(origin, dir, &b).is_none_or(|(near, _)| near > reach) {
                    continue;
                }
                match scene.ray_hit(c.model, &c.transform, origin, dir) {
                    Some(t) => t,
                    None => continue,
                }
            } else {
                match ray_enters(origin, dir, &b) {
                    Some(t) => t,
                    None => continue,
                }
            };
            if t <= reach && best.is_none_or(|(_, bt, _)| t < bt) {
                best = Some((c.id, t, c.transform));
            }
        } else {
            let Some((near, _)) = ray_box(origin, dir, &b) else {
                continue;
            };
            if near > reach || near > wall.t {
                continue;
            }
            if let Some(t) = scene.ray_hit(c.model, &c.transform, origin, dir) {
                wall.add(t, c.transform);
            }
        }
    }
    best.filter(|&(_, t, at)| !wall.hides(t, at))
        .map(|(id, t, _)| (id, t))
}

/// The nearest static surface on the ray and where that static is placed.
/// What else the ray meets behind it is left out, also for a reference
/// built into it: the mountain reaches into the stone of the first etched
/// tablet, between the stone's surface and the plate.
struct Wall {
    t: f32,
    at: Mat4,
}

impl Default for Wall {
    fn default() -> Self {
        Self {
            t: f32::INFINITY,
            at: Mat4::ZERO,
        }
    }
}

impl Wall {
    fn add(&mut self, t: f32, at: Mat4) {
        if t < self.t {
            *self = Self { t, at };
        }
    }

    /// Whether it hides a reference placed at `at` and met at `t`.
    fn hides(&self, t: f32, at: Mat4) -> bool {
        let depth = if built_into(at, self.at) {
            FRAME_DEPTH
        } else {
            OCCLUSION_TOLERANCE
        };
        t > self.t + depth
    }
}

/// Whether what is placed at `at` is built into the static at `frame`.
fn built_into(at: Mat4, frame: Mat4) -> bool {
    at.w_axis.abs_diff_eq(frame.w_axis, FRAME_PLACE)
        && at.x_axis.abs_diff_eq(frame.x_axis, FRAME_TURN)
        && at.y_axis.abs_diff_eq(frame.y_axis, FRAME_TURN)
        && at.z_axis.abs_diff_eq(frame.z_axis, FRAME_TURN)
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
    use crate::sink::RecordingScene;
    use std::collections::HashMap;

    /// Collision by key: a hit distance, a miss (None) or no entry at all.
    struct Rays(HashMap<u64, Option<f32>>);

    impl CollisionRays for Rays {
        fn ray(&self, key: u64, _: Vec3, _: Vec3, _: f32) -> Option<Option<f32>> {
            self.0.get(&key).copied()
        }
    }

    fn cand(n: u32, activatable: bool) -> Candidate<'static> {
        Candidate {
            id: GlobalFormId::new(0, n),
            model: "meshes/a.nif",
            transform: Mat4::from_translation(Vec3::new(100.0, 0.0, 0.0)),
            role: if activatable {
                PickRole::Activate
            } else {
                PickRole::Occlude
            },
        }
    }

    fn scene_with_bounds() -> RecordingScene {
        RecordingScene {
            bounds: Some(cube(Vec3::ZERO, 10.0)),
            ..RecordingScene::default()
        }
    }

    fn pick(cands: Vec<Candidate<'static>>, rays: &Rays) -> Option<(u32, f32)> {
        let scene = scene_with_bounds();
        first(Vec3::ZERO, Vec3::X, 512.0, cands, &scene, rays).map(|(id, t)| (id.local_id(), t))
    }

    #[test]
    fn collision_decides_where_a_reference_is_reached() {
        // The render box would say 90; the collision says 130.
        let rays = Rays(HashMap::from([(1, Some(130.0))]));
        assert_eq!(pick(vec![cand(1, true)], &rays), Some((1, 130.0)));
        // A collision miss is a miss, even where the box is in the way.
        let rays = Rays(HashMap::from([(1, None)]));
        assert_eq!(pick(vec![cand(1, true)], &rays), None);
        // Out of reach by collision.
        let rays = Rays(HashMap::from([(1, Some(600.0))]));
        assert_eq!(pick(vec![cand(1, true)], &rays), None);
    }

    #[test]
    fn a_mesh_is_picked_from_inside_its_box() {
        let square = vec![
            Vec3::new(0.0, -5.0, -5.0),
            Vec3::new(0.0, 5.0, -5.0),
            Vec3::new(0.0, 5.0, 5.0),
            Vec3::new(0.0, -5.0, 5.0),
        ];
        let mut scene = RecordingScene {
            bounds: Some(cube(Vec3::ZERO, 200.0)),
            ..RecordingScene::default()
        };
        let mesh = sky_render::PickMesh::from_triangles(square, vec![[0, 1, 2], [0, 2, 3]]);
        scene.picks.insert("meshes/a.nif".into(), mesh);
        let rays = Rays(HashMap::new());
        let hit = first(Vec3::ZERO, Vec3::X, 512.0, [cand(1, true)], &scene, &rays);
        assert!(
            hit.is_some_and(|(_, t)| (t - 100.0).abs() < 1e-3),
            "{hit:?}"
        );
    }

    #[test]
    fn references_without_collision_fall_back_to_the_render_box() {
        let rays = Rays(HashMap::new());
        let (id, t) = pick(vec![cand(2, true)], &rays).unwrap();
        assert_eq!(id, 2);
        assert!((t - 90.0).abs() < 1e-3, "{t}");
        // Mixed: the nearer of collision and render hits wins.
        let rays = Rays(HashMap::from([(1, Some(40.0))]));
        assert_eq!(
            pick(vec![cand(2, true), cand(1, true)], &rays).map(|r| r.0),
            Some(1)
        );
    }

    #[test]
    fn static_collision_occludes_what_is_behind_it() {
        // A wall at 50 hides the activator at 130 (the render box would not).
        let rays = Rays(HashMap::from([(1, Some(130.0)), (9, Some(50.0))]));
        let mut wall = cand(9, false);
        wall.transform = Mat4::from_translation(Vec3::new(50.0, 0.0, 0.0));
        assert_eq!(pick(vec![cand(1, true), wall], &rays), None);
        // A wall behind it does not.
        let rays = Rays(HashMap::from([(1, Some(130.0)), (9, Some(300.0))]));
        assert_eq!(pick(vec![cand(1, true), wall], &rays).map(|r| r.0), Some(1));
    }

    #[test]
    fn a_static_does_not_hide_what_is_built_into_it() {
        // An etched tablet's plate, 18 units under its stone's surface.
        let rays = Rays(HashMap::from([(1, Some(75.0)), (9, Some(57.0))]));
        let (plate, stone) = (cand(1, true), cand(9, false));
        assert_eq!(
            pick(vec![plate, stone], &rays).map(|r| r.0),
            Some(1),
            "in its stone"
        );
        // The second tablet's is a little off its stone's place and turn.
        let mut off = stone;
        off.transform =
            Mat4::from_translation(Vec3::new(102.6, -0.6, 0.0)) * Mat4::from_rotation_z(0.025);
        assert_eq!(pick(vec![plate, off], &rays).map(|r| r.0), Some(1));
        // A static in front of the stone still hides it.
        let rays = Rays(HashMap::from([
            (1, Some(75.0)),
            (9, Some(57.0)),
            (8, Some(30.0)),
        ]));
        let mut front = cand(8, false);
        front.transform = Mat4::from_translation(Vec3::new(30.0, 0.0, 0.0));
        assert_eq!(pick(vec![plate, front, stone], &rays), None);
        // Deeper in the stone than that it is hidden.
        let rays = Rays(HashMap::from([(1, Some(160.0)), (9, Some(57.0))]));
        assert_eq!(pick(vec![plate, stone], &rays), None);
    }

    #[test]
    fn water_and_triggers_are_seen_through_and_nameless_ones_occlude() {
        // Water at 50 in front of a chest at 130: the chest is picked,
        // and the water itself never is.
        let rays = Rays(HashMap::from([(1, Some(130.0)), (9, Some(50.0))]));
        let mut water = cand(9, true);
        water.role = PickRole::Ignore;
        assert_eq!(
            pick(vec![cand(1, true), water], &rays).map(|r| r.0),
            Some(1)
        );
        assert_eq!(pick(vec![water], &rays), None);
        // A nameless activator there stops the ray, like a wall.
        let mut dummy = cand(9, true);
        dummy.role = PickRole::Occlude;
        assert_eq!(pick(vec![cand(1, true), dummy], &rays), None);
        assert_eq!(pick(vec![dummy], &rays), None);
    }

    #[test]
    fn only_a_talker_is_met_on_its_hidden_shapes() {
        let scene = RecordingScene {
            hidden: Some(50.0),
            ..RecordingScene::default()
        };
        let rays = Rays(HashMap::new());
        let see = |role| {
            let c = Candidate {
                role,
                ..cand(1, true)
            };
            first(Vec3::ZERO, Vec3::X, 180.0, [c], &scene, &rays).map(|r| r.1)
        };
        assert_eq!(see(PickRole::Talker), Some(50.0));
        assert_eq!(see(PickRole::Activate), None);
    }

    /// Living actors by key, met where `.0` says.
    struct People(HashMap<u64, Option<f32>>, Rays);

    impl CollisionRays for People {
        fn ray(&self, key: u64, o: Vec3, d: Vec3, max: f32) -> Option<Option<f32>> {
            self.1.ray(key, o, d, max)
        }

        fn actor_ray(
            &self,
            key: u64,
            _: Vec3,
            _: Vec3,
            _: f32,
            _: &dyn Fn() -> Option<BonePose>,
        ) -> Option<Option<f32>> {
            self.0.get(&key).copied()
        }
    }

    #[test]
    fn a_person_hides_and_is_hidden_like_anything_else() {
        let scene = RecordingScene::default();
        let see = |people: &People, c: Vec<Candidate<'static>>| {
            first(Vec3::ZERO, Vec3::X, 180.0, c, &scene, people).map(|(id, _)| id.local_id())
        };
        // Person 1 at 100, person 2 at 60, a counter 9 at 40.
        let met = HashMap::from([(1, Some(100.0)), (2, Some(60.0))]);
        let counter = Rays(HashMap::from([(9, Some(40.0))]));
        let people = People(met, counter);
        assert_eq!(see(&people, vec![cand(1, true)]), Some(1));
        assert_eq!(see(&people, vec![cand(1, true), cand(2, true)]), Some(2));
        assert_eq!(see(&people, vec![cand(1, true), cand(9, false)]), None);
    }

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
