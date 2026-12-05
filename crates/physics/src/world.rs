//! The collision world: fixed bodies of placed models and landscape,
//! mirrored from what the scene shows, plus the fixed-step clock.
//!
//! The world follows the scene: [`CollisionWorld::add_instance`] and
//! [`CollisionWorld::retain_instances`] take the same calls as the
//! renderer's scene, so references that scripts enable, disable or move
//! gain, lose or move their collision too. Shapes are built on the
//! loader's workers; [`CollisionWorld::update`] inserts the ready ones
//! within a time budget, so neither a load nor a large cell blocks the
//! frame.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{Mat4, Vec2, Vec3};
use rapier3d::math::{Pose, Rotation, Vector};
use rapier3d::prelude::{
    ColliderBuilder, ColliderHandle, PhysicsWorld, QueryFilter, QueryPipeline, Ray, SharedShape,
};

use crate::build::ModelShapes;
use crate::layers::LayerMask;
use crate::loader::{Done, Job, Loader, ModelKey, ModelSource};
use crate::units::{havok_point, to_game, to_havok};

/// The original's physics rate: Havok steps at 60 Hz (`fMaxTime` =
/// 0.0166 in `Skyrim.ini` `[HAVOK]`).
pub const STEP: f32 = 1.0 / 60.0;
/// Gravity in Havok units (m/s²). TODO(unverified): Havok's default
/// (9.8); the original's `bhkWorld` value is not publicly documented.
pub const GRAVITY: f32 = 9.8;
/// Steps run at most per frame; a slower frame drops the rest of its time
/// (the world slows down instead of spiralling).
pub const MAX_STEPS_PER_FRAME: u32 = 4;
/// Recent step times kept for [`WorldStats`].
const STEP_SAMPLES: usize = 600;
/// Models whose shapes are kept with no instance using them.
const SPARE_MODELS: usize = 4096;

#[derive(Clone)]
enum ModelState {
    Pending,
    Ready(Arc<ModelShapes>),
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryState {
    Waiting,
    Inserted,
    /// The model has no collision for the character (or failed to load).
    Empty,
}

struct Entry {
    model: String,
    xf: Mat4,
    key: ModelKey,
    pose: Pose,
    /// Game units.
    position: Vec3,
    state: EntryState,
    handles: Vec<ColliderHandle>,
}

struct Terrain {
    origin: Vec2,
    pending: bool,
    handle: Option<ColliderHandle>,
}

/// Counts and timings of a [`CollisionWorld`].
#[derive(Debug, Clone, Default)]
pub struct WorldStats {
    /// Placed instances mirrored from the scene.
    pub instances: usize,
    /// Instances whose shapes are still being built.
    pub waiting: usize,
    pub colliders: usize,
    pub terrain_cells: usize,
    pub models_ready: usize,
    pub models_pending: usize,
    pub model_failures: usize,
    pub triangles: usize,
    pub steps: u64,
    /// Step time percentiles over the recent steps.
    pub step_p50: Duration,
    pub step_p99: Duration,
    pub step_max: Duration,
    /// Worker time per model build, total.
    pub build_time: Duration,
}

/// Fixed-step accumulator: how many [`STEP`]s a frame of `dt` runs and
/// how far between the last two states to draw.
#[derive(Debug, Clone, Copy, Default)]
pub struct FixedStep {
    acc: f32,
}

impl FixedStep {
    /// Adds a frame of `dt` seconds; returns the steps to run now.
    pub fn advance(&mut self, dt: f32) -> u32 {
        self.acc += dt.max(0.0);
        let mut n = 0;
        while self.acc >= STEP && n < MAX_STEPS_PER_FRAME {
            self.acc -= STEP;
            n += 1;
        }
        if n == MAX_STEPS_PER_FRAME {
            self.acc = self.acc.min(STEP);
        }
        n
    }

    /// Interpolation factor between the previous and the current step.
    pub fn alpha(&self) -> f32 {
        (self.acc / STEP).clamp(0.0, 1.0)
    }
}

/// See the module docs.
pub struct CollisionWorld {
    physics: PhysicsWorld,
    loader: Loader,
    models: HashMap<ModelKey, ModelState>,
    entries: Vec<Entry>,
    /// Models a staged space will need; their shapes are kept.
    prefetched: HashSet<ModelKey>,
    terrain: HashMap<u64, Terrain>,
    /// Instances to insert, oldest first (indices go stale on removal and
    /// are re-checked).
    ready_queue: VecDeque<usize>,
    step_times: VecDeque<Duration>,
    steps: u64,
    build_time: Duration,
    failures: Vec<(String, String)>,
    triangles: usize,
}

fn pose_of(xf: &Mat4) -> (Pose, f32, Vec3) {
    let (scale, rot, t) = xf.to_scale_rotation_translation();
    let r = Rotation::from_xyzw(rot.x, rot.y, rot.z, rot.w);
    let r = if r.is_finite() { r } else { Rotation::IDENTITY };
    (Pose::from_parts(havok_point(t), r), scale.x.abs(), t)
}

impl CollisionWorld {
    /// A world loading models through `source` on `threads` workers; the
    /// character collides with the layers in `character`.
    pub fn new(source: ModelSource, threads: usize, character: LayerMask) -> CollisionWorld {
        let mut physics = PhysicsWorld::new();
        physics.gravity = Vector::new(0.0, 0.0, -GRAVITY);
        physics.integration_parameters.dt = STEP;
        CollisionWorld {
            physics,
            loader: Loader::new(source, threads, character),
            models: HashMap::new(),
            entries: Vec::new(),
            prefetched: HashSet::new(),
            terrain: HashMap::new(),
            ready_queue: VecDeque::new(),
            step_times: VecDeque::new(),
            steps: 0,
            build_time: Duration::ZERO,
            failures: Vec::new(),
            triangles: 0,
        }
    }

    fn request(&mut self, key: &ModelKey) {
        if !self.models.contains_key(key) {
            self.models.insert(key.clone(), ModelState::Pending);
            self.loader.send(Job::Model(key.clone()));
        }
    }

    /// Mirrors one placed instance of `model` (its world transform, game
    /// units, uniform scale).
    pub fn add_instance(&mut self, model: &str, xf: Mat4) {
        let (pose, scale, position) = pose_of(&xf);
        let key = ModelKey::new(model, scale);
        self.request(&key);
        let i = self.entries.len();
        self.entries.push(Entry {
            model: model.to_owned(),
            xf,
            key,
            pose,
            position,
            state: EntryState::Waiting,
            handles: Vec::new(),
        });
        self.ready_queue.push_back(i);
    }

    /// Keeps the instances `keep` accepts (model, transform); the others
    /// lose their collision.
    pub fn retain_instances(&mut self, mut keep: impl FnMut(&str, &Mat4) -> bool) {
        let mut removed: Vec<ColliderHandle> = Vec::new();
        self.entries.retain_mut(|e| {
            let k = keep(&e.model, &e.xf);
            if !k {
                removed.append(&mut e.handles);
            }
            k
        });
        for h in removed {
            self.physics.remove_collider(h);
        }
        // Indices shifted: rebuild the queue from the waiting entries.
        self.ready_queue = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.state == EntryState::Waiting)
            .map(|(i, _)| i)
            .collect();
    }

    /// Loads the collision of `models` (at scale 1) ahead of their
    /// instances, keeping it until the next call.
    pub fn prefetch(&mut self, models: &[String]) {
        self.prefetched = models.iter().map(|m| ModelKey::new(m, 1.0)).collect();
        let keys: Vec<ModelKey> = self.prefetched.iter().cloned().collect();
        for k in &keys {
            self.request(k);
        }
    }

    /// Adds the landscape of a cell (`key` chosen by the caller) whose
    /// south-west corner is `origin`, from 33 × 33 heights (game units).
    pub fn add_terrain(&mut self, key: u64, origin: Vec2, heights: Vec<f32>) {
        self.remove_terrain(key);
        self.terrain.insert(
            key,
            Terrain {
                origin,
                pending: true,
                handle: None,
            },
        );
        self.loader.send(Job::Terrain {
            key,
            origin,
            heights,
        });
    }

    pub fn remove_terrain(&mut self, key: u64) {
        if let Some(t) = self.terrain.remove(&key)
            && let Some(h) = t.handle
        {
            self.physics.remove_collider(h);
        }
    }

    /// Inserts a fixed shape (Havok units, placed at `at` in game units);
    /// for tests and for bodies built by the caller.
    pub fn insert_shape(&mut self, shape: SharedShape, at: Vec3) -> ColliderHandle {
        let c = ColliderBuilder::new(shape)
            .position(Pose::from_translation(havok_point(at)))
            .build();
        self.physics.insert_collider(c, None)
    }

    #[cfg(test)]
    pub(crate) fn insert_collider_for_tests(
        &mut self,
        c: rapier3d::prelude::Collider,
    ) -> ColliderHandle {
        self.physics.insert_collider(c, None)
    }

    fn insert_entry(&mut self, i: usize, shapes: &ModelShapes) {
        let Some(e) = self.entries.get_mut(i) else {
            return;
        };
        if e.state != EntryState::Waiting {
            return;
        }
        if shapes.is_empty() {
            e.state = EntryState::Empty;
            return;
        }
        let pose = e.pose;
        let mut handles = Vec::new();
        for s in shapes.shapes() {
            let c = ColliderBuilder::new(s.clone()).position(pose).build();
            handles.push(self.physics.insert_collider(c, None));
        }
        if let Some(e) = self.entries.get_mut(i) {
            e.handles = handles;
            e.state = EntryState::Inserted;
        }
    }

    fn apply(&mut self, done: Done) {
        match done {
            Done::Model { key, shapes, took } => {
                self.build_time += took;
                let state = match shapes {
                    Ok(s) => {
                        self.triangles += s.triangles;
                        ModelState::Ready(s)
                    }
                    Err(e) => {
                        self.failures.push((key.path.clone(), e));
                        ModelState::Failed
                    }
                };
                if let Some(slot) = self.models.get_mut(&key) {
                    *slot = state;
                }
            }
            Done::Terrain { key, shape, took } => {
                self.build_time += took;
                let Some(t) = self.terrain.get_mut(&key) else {
                    return;
                };
                if !t.pending {
                    return;
                }
                t.pending = false;
                if let Some(s) = shape {
                    let c = ColliderBuilder::new(s).build();
                    t.handle = Some(self.physics.insert_collider(c, None));
                }
            }
        }
    }

    /// Applies finished builds and inserts ready instances for at most
    /// `budget` (always at least a few). Never blocks.
    pub fn update(&mut self, budget: Duration) {
        let done: Vec<Done> = self.loader.poll().collect();
        for d in done {
            self.apply(d);
        }
        self.insert_ready(budget);
        self.evict();
    }

    fn insert_ready(&mut self, budget: Duration) {
        let t = Instant::now();
        let mut n = 0usize;
        let mut still_waiting = VecDeque::new();
        while let Some(i) = self.ready_queue.pop_front() {
            if n >= 16 && t.elapsed() >= budget {
                self.ready_queue.push_front(i);
                break;
            }
            let Some(e) = self.entries.get(i) else {
                continue;
            };
            if e.state != EntryState::Waiting {
                continue;
            }
            match self.models.get(&e.key) {
                Some(ModelState::Ready(s)) => {
                    let s = Arc::clone(s);
                    self.insert_entry(i, &s);
                    n += 1;
                }
                Some(ModelState::Failed) | None => {
                    if let Some(e) = self.entries.get_mut(i) {
                        e.state = EntryState::Empty;
                    }
                }
                Some(ModelState::Pending) => still_waiting.push_back(i),
            }
        }
        self.ready_queue.extend(still_waiting);
    }

    /// Drops shapes no instance or prefetch uses when too many pile up.
    fn evict(&mut self) {
        if self.models.len() <= SPARE_MODELS + self.entries.len() {
            return;
        }
        let used: HashSet<&ModelKey> = self
            .entries
            .iter()
            .map(|e| &e.key)
            .chain(self.prefetched.iter())
            .collect();
        let drop: Vec<ModelKey> = self
            .models
            .iter()
            .filter(|(k, s)| !matches!(s, ModelState::Pending) && !used.contains(k))
            .map(|(k, _)| k.clone())
            .collect();
        for k in drop {
            self.models.remove(&k);
        }
    }

    /// Blocks until every requested build is applied and inserted, or
    /// `timeout` passes (tests and headless runs only). Returns whether
    /// everything settled.
    pub fn settle(&mut self, timeout: Duration) -> bool {
        let t = Instant::now();
        loop {
            self.update(Duration::from_secs(1));
            let pending = self
                .models
                .values()
                .any(|s| matches!(s, ModelState::Pending))
                || self.terrain.values().any(|t| t.pending);
            if !pending && self.ready_queue.is_empty() {
                // Let the broad phase see the new colliders.
                self.physics.detect_collisions(&(), &());
                return true;
            }
            let left = timeout.saturating_sub(t.elapsed());
            if left.is_zero() {
                return false;
            }
            if let Some(d) = self.loader.wait(left.min(Duration::from_millis(50))) {
                self.apply(d);
            }
        }
    }

    /// Instances within `radius` (game units, horizontal) of `at` whose
    /// collision is not in the world yet, plus landscape cells there still
    /// building.
    pub fn pending_near(&self, at: Vec3, radius: f32) -> usize {
        let near = |p: Vec2| p.distance_squared(at.truncate()) <= radius * radius;
        let entries = self
            .entries
            .iter()
            .filter(|e| e.state == EntryState::Waiting && near(e.position.truncate()))
            .count();
        let cell = 4096.0;
        let terrain = self
            .terrain
            .values()
            .filter(|t| {
                t.pending && {
                    let lo = t.origin - Vec2::splat(radius);
                    let hi = t.origin + Vec2::splat(cell + radius);
                    let p = at.truncate();
                    p.cmpge(lo).all() && p.cmple(hi).all()
                }
            })
            .count();
        entries + terrain
    }

    /// Whether everything within `radius` of `at` collides already.
    pub fn resident_around(&self, at: Vec3, radius: f32) -> bool {
        self.pending_near(at, radius) == 0
    }

    /// Runs one fixed step of [`STEP`] seconds.
    pub fn step(&mut self) {
        let t = Instant::now();
        self.physics.step();
        let took = t.elapsed();
        self.steps += 1;
        if self.step_times.len() == STEP_SAMPLES {
            self.step_times.pop_front();
        }
        self.step_times.push_back(took);
    }

    /// The scene queries for a character (sensors excluded).
    pub fn queries(&self) -> QueryPipeline<'_> {
        self.physics
            .query_pipeline_with_filter(QueryFilter::default().exclude_sensors())
    }

    /// Height (game units) of the first surface straight below `from`
    /// within `max` units; `None` when nothing is there.
    pub fn ground_below(&self, from: Vec3, max: f32) -> Option<f32> {
        let ray = Ray::new(havok_point(from), Vector::new(0.0, 0.0, -1.0));
        let (_, toi) = self.queries().cast_ray(&ray, to_havok(max), true)?;
        Some(from.z - to_game(toi))
    }

    pub fn stats(&self) -> WorldStats {
        let mut times: Vec<Duration> = self.step_times.iter().copied().collect();
        times.sort_unstable();
        let pct = |p: f32| {
            times
                .get(((times.len() as f32 - 1.0) * p).round() as usize)
                .copied()
                .unwrap_or_default()
        };
        let (mut ready, mut pending, mut failed) = (0, 0, 0);
        for s in self.models.values() {
            match s {
                ModelState::Ready(_) => ready += 1,
                ModelState::Pending => pending += 1,
                ModelState::Failed => failed += 1,
            }
        }
        WorldStats {
            instances: self.entries.len(),
            waiting: self
                .entries
                .iter()
                .filter(|e| e.state == EntryState::Waiting)
                .count(),
            colliders: self.physics.colliders.len(),
            terrain_cells: self.terrain.len(),
            models_ready: ready,
            models_pending: pending,
            model_failures: failed,
            triangles: self.triangles,
            steps: self.steps,
            step_p50: pct(0.5),
            step_p99: pct(0.99),
            step_max: times.last().copied().unwrap_or_default(),
            build_time: self.build_time,
        }
    }

    /// Models whose collision failed to load, with the reason.
    pub fn failures(&self) -> &[(String, String)] {
        &self.failures
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layers::LayerMask;
    use crate::testutil::{NifWriter, rigid_body};

    /// A model with a 2 m box (top at 1 m), a static-layer body.
    fn box_model() -> Vec<u8> {
        let mut w = NifWriter::new();
        w.node(&[], 1, [0.0; 3], 1.0);
        w.collision_object(0, 2);
        w.block("bhkRigidBody", rigid_body(3, 1, [0.0; 3], 0.0, 7));
        w.box_shape([1.0, 1.0, 1.0], 0.0);
        w.bytes()
    }

    /// The same box on the trigger layer.
    fn trigger_model() -> Vec<u8> {
        let mut w = NifWriter::new();
        w.node(&[], 1, [0.0; 3], 1.0);
        w.collision_object(0, 2);
        w.block("bhkRigidBody", rigid_body(3, 12, [0.0; 3], 0.0, 7));
        w.box_shape([1.0, 1.0, 1.0], 0.0);
        w.bytes()
    }

    pub(crate) fn world() -> CollisionWorld {
        let source: ModelSource = Arc::new(|p: &str| match p {
            "meshes/box.nif" => Ok(box_model()),
            "meshes/trigger.nif" => Ok(trigger_model()),
            _ => Err(format!("{p}: not found")),
        });
        CollisionWorld::new(source, 2, LayerMask::CHARACTER_DEFAULT)
    }

    fn at(x: f32, y: f32, z: f32) -> Mat4 {
        Mat4::from_translation(Vec3::new(x, y, z))
    }

    #[test]
    fn fixed_step_runs_at_sixty_hertz() {
        let mut f = FixedStep::default();
        assert_eq!(f.advance(0.010), 0);
        assert_eq!(f.advance(0.010), 1);
        assert!((f.alpha() - (0.02 - STEP) / STEP).abs() < 1e-4);
        // A long frame runs at most MAX_STEPS_PER_FRAME.
        assert_eq!(f.advance(1.0), MAX_STEPS_PER_FRAME);
        assert!(f.alpha() <= 1.0);
    }

    #[test]
    fn instances_gain_collision_once_built_and_lose_it_when_removed() {
        let mut w = world();
        w.add_instance("meshes/box.nif", at(1000.0, 0.0, 0.0));
        w.add_instance("meshes/missing.nif", at(0.0, 0.0, 0.0));
        assert!(!w.resident_around(Vec3::new(1000.0, 0.0, 0.0), 100.0));
        assert!(w.settle(Duration::from_secs(5)));
        assert!(w.resident_around(Vec3::new(1000.0, 0.0, 0.0), 100.0));
        let top = w
            .ground_below(Vec3::new(1000.0, 0.0, 500.0), 1000.0)
            .unwrap();
        assert!(
            (top - crate::HAVOK_SCALE).abs() < 0.1,
            "box top at 1 m: {top}"
        );
        assert_eq!(w.failures().len(), 1);
        assert_eq!(w.stats().colliders, 1);

        w.retain_instances(|m, _| m != "meshes/box.nif");
        w.update(Duration::from_millis(1));
        w.physics.detect_collisions(&(), &());
        assert!(
            w.ground_below(Vec3::new(1000.0, 0.0, 500.0), 1000.0)
                .is_none()
        );
        assert_eq!(w.stats().colliders, 0);
    }

    #[test]
    fn scaled_and_rotated_instances() {
        let mut w = world();
        let xf = Mat4::from_scale_rotation_translation(
            Vec3::splat(2.0),
            glam::Quat::from_rotation_z(0.7),
            Vec3::new(0.0, 0.0, 100.0),
        );
        w.add_instance("meshes/box.nif", xf);
        assert!(w.settle(Duration::from_secs(5)));
        let top = w.ground_below(Vec3::new(0.0, 0.0, 1000.0), 2000.0).unwrap();
        assert!(
            (top - (100.0 + 2.0 * crate::HAVOK_SCALE)).abs() < 0.2,
            "{top}"
        );
    }

    #[test]
    fn triggers_do_not_block() {
        let mut w = world();
        w.add_instance("meshes/trigger.nif", at(0.0, 0.0, 0.0));
        assert!(w.settle(Duration::from_secs(5)));
        assert!(w.ground_below(Vec3::new(0.0, 0.0, 500.0), 1000.0).is_none());
        assert_eq!(w.stats().colliders, 0);
    }

    #[test]
    fn terrain_is_built_on_workers_and_replaced_by_key() {
        let mut w = world();
        let flat = vec![-200.0f32; 33 * 33];
        w.add_terrain(7, Vec2::new(0.0, 0.0), flat);
        assert!(!w.resident_around(Vec3::new(100.0, 100.0, 0.0), 10.0));
        assert!(w.settle(Duration::from_secs(5)));
        let g = w
            .ground_below(Vec3::new(100.0, 100.0, 0.0), 1000.0)
            .unwrap();
        assert!((g + 200.0).abs() < 0.1, "{g}");
        w.add_terrain(7, Vec2::new(0.0, 0.0), vec![50.0; 33 * 33]);
        assert!(w.settle(Duration::from_secs(5)));
        let g = w
            .ground_below(Vec3::new(100.0, 100.0, 1000.0), 2000.0)
            .unwrap();
        assert!((g - 50.0).abs() < 0.1, "{g}");
        assert_eq!(w.stats().terrain_cells, 1);
        w.remove_terrain(7);
        assert_eq!(w.stats().colliders, 0);
    }
}
