//! Where streamed cells and the script host put what they show.
//!
//! [`SceneSink`] is the part of [`sky_render::Scene`] that streaming uses;
//! [`RecordingScene`] implements it without a GPU, for tests and for
//! headless runs.

use std::collections::{HashMap, HashSet};

use glam::{Mat4, Vec3};
use sky_render::terrain::TerrainMesh;
use sky_render::{Aabb, BonePose, ClipMix, GrassMesh, Instance, PickMesh, Scene, WaterPlane};

/// Instances, landscape and water of the world being shown.
pub trait SceneSink {
    fn add_instances(&mut self, instances: Vec<Instance>);
    /// Keeps only the instances `keep` accepts (model path, transform).
    fn retain_instances(&mut self, keep: &mut dyn FnMut(&str, &Mat4) -> bool);
    fn add_terrain(&mut self, key: u64, mesh: TerrainMesh);
    fn remove_terrain(&mut self, key: u64);
    fn add_water(&mut self, key: u64, plane: WaterPlane);
    fn remove_water(&mut self, key: u64);
    /// Draws a cell's landscape grass under `key`. Nothing by default.
    fn add_grass(&mut self, _key: u64, _grass: GrassMesh) {}
    /// Stops drawing the grass under `key`.
    fn remove_grass(&mut self, _key: u64) {}
    /// Local bounds of a model, once known.
    fn model_bounds(&self, model: &str) -> Option<Aabb>;
    /// Where the ray `origin + t * dir` first crosses a triangle of `model`
    /// placed at `xf`; `None` when it misses or the model's triangles are
    /// not known (yet).
    fn ray_hit(&self, model: &str, xf: &Mat4, origin: Vec3, dir: Vec3) -> Option<f32>;
    /// Whether [`SceneSink::ray_hit`] knows `model`'s triangles (so a
    /// `None` from it is a miss).
    fn has_triangles(&self, model: &str) -> bool;
    /// Models and textures to load ahead of being drawn (replaces the
    /// previous set).
    fn set_prefetch(&mut self, models: Vec<String>, textures: Vec<String>);
    /// Prefetched assets still loading.
    fn prefetch_pending(&self) -> usize;

    /// Adds instances of references, each under its reference's key (the
    /// id the physics and later calls know it by).
    fn add_references(&mut self, refs: Vec<(u64, Instance)>) {
        self.add_instances(refs.into_iter().map(|(_, i)| i).collect());
    }

    /// Takes out the instances of references: key, model and the
    /// transform they were added with.
    fn remove_references(&mut self, refs: &[(u64, String, Mat4)]) {
        remove_by_transform(self, refs);
    }

    /// Draws `model` at `transform` for the reference `key` (a simulated
    /// body), whatever else is drawn for it. Nothing by default.
    fn set_moving(&mut self, _key: u64, _model: &str, _transform: Mat4) {}

    /// Stops drawing what [`SceneSink::set_moving`] drew for `key`.
    fn remove_moving(&mut self, _key: u64) {}

    /// Poses the actor drawn under `key` by its ragdoll's bones (world
    /// transforms by lowercase name), or (`None`) as before. Nothing by
    /// default.
    fn set_ragdoll(&mut self, _key: &str, _bones: Option<BonePose>) {}

    /// The actor `key`'s bones as last drawn (world transforms by
    /// lowercase name): the pose it dies in. `None` by default.
    fn actor_pose(&self, _key: &str) -> Option<BonePose> {
        None
    }

    /// Cuts the head of the actor `key` off at its node `node`; where
    /// the head is (node to world). `None` by default.
    fn sever_head(&mut self, _key: &str, _node: &str) -> Option<Mat4> {
        None
    }

    /// Moves the actor `key`'s severed head (its node to world), or
    /// (`None`) stops drawing it. Nothing by default.
    fn set_severed_head(&mut self, _key: &str, _world: Option<Mat4>) {}

    /// Turns the collision of the reference `key` on or off (a door's
    /// follows its open state). Nothing by default.
    fn set_collision_enabled(&mut self, _key: u64, _enabled: bool) {}

    /// Draws the actor `key` ([`crate::adapt::actor_key`]) at `transform`,
    /// posed by `pose` (the AI moving it). Nothing by default.
    fn set_actor_motion(&mut self, _key: &str, _transform: Mat4, _pose: Option<ClipMix>) {}

    /// Puts the weapon `hand` of the actor `key` (0 melee, 1 ranged) in
    /// its hand and its others in their sheaths; None sheathes them all.
    /// Nothing by default.
    fn set_actor_weapon_drawn(&mut self, _key: &str, _hand: Option<u8>) {}
}

/// Removes from `scene` one instance per entry of `refs` with that model
/// and exactly that transform.
pub fn remove_by_transform(scene: &mut (impl SceneSink + ?Sized), refs: &[(u64, String, Mat4)]) {
    let mut left: HashMap<[u32; 16], Vec<&str>> = HashMap::new();
    for (_, model, xf) in refs {
        left.entry(matrix_bits(xf)).or_default().push(model);
    }
    if left.is_empty() {
        return;
    }
    scene.retain_instances(&mut |model, xf| {
        let Some(models) = left.get_mut(&matrix_bits(xf)) else {
            return true;
        };
        match models.iter().position(|m| *m == model) {
            Some(p) => {
                models.swap_remove(p);
                false
            }
            None => true,
        }
    });
}

/// The bits of a matrix, to compare transforms exactly.
pub fn matrix_bits(m: &Mat4) -> [u32; 16] {
    m.to_cols_array().map(f32::to_bits)
}

impl SceneSink for Scene {
    fn add_instances(&mut self, instances: Vec<Instance>) {
        Scene::add_instances(self, instances);
    }

    fn retain_instances(&mut self, keep: &mut dyn FnMut(&str, &Mat4) -> bool) {
        Scene::retain_instances(self, |model, m| keep(model, m));
    }

    fn add_terrain(&mut self, key: u64, mesh: TerrainMesh) {
        Scene::add_terrain(self, key, mesh);
    }

    fn remove_terrain(&mut self, key: u64) {
        Scene::remove_terrain(self, key);
    }

    fn add_water(&mut self, key: u64, plane: WaterPlane) {
        Scene::add_water(self, key, plane);
    }

    fn remove_water(&mut self, key: u64) {
        Scene::remove_water(self, key);
    }

    fn add_grass(&mut self, key: u64, grass: GrassMesh) {
        Scene::add_grass(self, key, grass);
    }

    fn remove_grass(&mut self, key: u64) {
        Scene::remove_grass(self, key);
    }

    fn model_bounds(&self, model: &str) -> Option<Aabb> {
        self.model_aabb(model)
    }

    fn ray_hit(&self, model: &str, xf: &Mat4, origin: Vec3, dir: Vec3) -> Option<f32> {
        Scene::ray_hit(self, model, xf, origin, dir)
    }

    fn has_triangles(&self, model: &str) -> bool {
        Scene::has_pick_mesh(self, model)
    }

    fn set_prefetch(&mut self, models: Vec<String>, textures: Vec<String>) {
        Scene::set_prefetch(self, models, textures);
    }

    fn prefetch_pending(&self) -> usize {
        self.stats().prefetch_pending
    }

    fn set_moving(&mut self, key: u64, model: &str, transform: Mat4) {
        Scene::set_moving(self, key, model, transform);
    }

    fn remove_moving(&mut self, key: u64) {
        Scene::remove_moving(self, key);
    }

    fn set_ragdoll(&mut self, key: &str, bones: Option<BonePose>) {
        Scene::set_ragdoll(self, key, bones);
    }

    fn actor_pose(&self, key: &str) -> Option<BonePose> {
        Scene::actor_pose(self, key)
    }

    fn sever_head(&mut self, key: &str, node: &str) -> Option<Mat4> {
        Scene::sever_head(self, key, node)
    }

    fn set_severed_head(&mut self, key: &str, world: Option<Mat4>) {
        Scene::set_severed_head(self, key, world);
    }

    fn set_actor_motion(&mut self, key: &str, transform: Mat4, pose: Option<ClipMix>) {
        Scene::set_actor_motion(self, key, transform, pose);
    }

    fn set_actor_weapon_drawn(&mut self, key: &str, hand: Option<u8>) {
        Scene::set_actor_weapon_drawn(self, key, hand);
    }
}

/// A scene that only remembers what it was given.
#[derive(Debug, Default)]
pub struct RecordingScene {
    pub instances: Vec<Instance>,
    pub terrain: HashSet<u64>,
    pub water: HashSet<u64>,
    /// Grass instances per key.
    pub grass: HashMap<u64, usize>,
    /// Bounds reported for every model (none by default).
    pub bounds: Option<Aabb>,
    /// Triangles of models, for [`SceneSink::ray_hit`] (none by default:
    /// no model has known triangles).
    pub picks: HashMap<String, PickMesh>,
    /// The last [`SceneSink::set_prefetch`] call.
    pub prefetch: (Vec<String>, Vec<String>),
    /// Prefetched models not resident yet: the prefetched models not in
    /// this set count as pending.
    pub resident: HashSet<String>,
    /// Instances added and removed over the run.
    pub added: usize,
    pub removed: usize,
    /// Instances drawn by the id of the reference that moves them.
    pub moving: HashMap<u64, (String, Mat4)>,
    /// Collision switches, last value per reference.
    pub collision: HashMap<u64, bool>,
    /// The keys of references added through [`SceneSink::add_references`]
    /// and not removed.
    pub keyed: HashSet<u64>,
    /// Calls of [`SceneSink::remove_references`] (each may scan the whole
    /// scene in the real one).
    pub removal_calls: usize,
    /// Actors holding a weapon, and which
    /// ([`SceneSink::set_actor_weapon_drawn`]).
    pub weapons_drawn: HashMap<String, u8>,
    /// The last [`SceneSink::set_actor_motion`] of each actor.
    pub motions: HashMap<String, (Mat4, Option<ClipMix>)>,
    /// The last [`SceneSink::set_severed_head`] of each actor.
    pub severed_heads: HashMap<String, Option<Mat4>>,
}

impl RecordingScene {
    /// How many instances of `model` are placed.
    pub fn count(&self, model: &str) -> usize {
        self.instances.iter().filter(|i| i.model == model).count()
    }
}

impl SceneSink for RecordingScene {
    fn set_severed_head(&mut self, key: &str, world: Option<Mat4>) {
        self.severed_heads.insert(key.to_owned(), world);
    }

    fn add_instances(&mut self, instances: Vec<Instance>) {
        self.added += instances.len();
        self.instances.extend(instances);
    }

    fn retain_instances(&mut self, keep: &mut dyn FnMut(&str, &Mat4) -> bool) {
        let before = self.instances.len();
        self.instances.retain(|i| keep(&i.model, &i.transform));
        self.removed += before - self.instances.len();
    }

    fn add_terrain(&mut self, key: u64, _: TerrainMesh) {
        self.terrain.insert(key);
    }

    fn remove_terrain(&mut self, key: u64) {
        self.terrain.remove(&key);
    }

    fn add_water(&mut self, key: u64, _: WaterPlane) {
        self.water.insert(key);
    }

    fn remove_water(&mut self, key: u64) {
        self.water.remove(&key);
    }

    fn add_grass(&mut self, key: u64, grass: GrassMesh) {
        self.grass.insert(key, grass.instance_count());
    }

    fn remove_grass(&mut self, key: u64) {
        self.grass.remove(&key);
    }

    fn model_bounds(&self, _: &str) -> Option<Aabb> {
        self.bounds
    }

    fn ray_hit(&self, model: &str, xf: &Mat4, origin: Vec3, dir: Vec3) -> Option<f32> {
        self.picks.get(model)?.ray_placed(xf, origin, dir)
    }

    fn has_triangles(&self, model: &str) -> bool {
        self.picks.contains_key(model)
    }

    fn set_prefetch(&mut self, models: Vec<String>, textures: Vec<String>) {
        self.prefetch = (models, textures);
    }

    fn prefetch_pending(&self) -> usize {
        self.prefetch
            .0
            .iter()
            .filter(|m| !self.resident.contains(*m))
            .count()
    }

    fn add_references(&mut self, refs: Vec<(u64, Instance)>) {
        self.keyed.extend(refs.iter().map(|(k, _)| *k));
        self.add_instances(refs.into_iter().map(|(_, i)| i).collect());
    }

    fn remove_references(&mut self, refs: &[(u64, String, Mat4)]) {
        self.removal_calls += 1;
        for (k, _, _) in refs {
            self.keyed.remove(k);
        }
        remove_by_transform(self, refs);
    }

    fn set_moving(&mut self, key: u64, model: &str, transform: Mat4) {
        self.moving.insert(key, (model.to_owned(), transform));
    }

    fn remove_moving(&mut self, key: u64) {
        self.moving.remove(&key);
    }

    fn set_collision_enabled(&mut self, key: u64, enabled: bool) {
        self.collision.insert(key, enabled);
    }

    fn set_actor_motion(&mut self, key: &str, transform: Mat4, pose: Option<ClipMix>) {
        self.motions.insert(key.to_owned(), (transform, pose));
    }

    fn set_actor_weapon_drawn(&mut self, key: &str, hand: Option<u8>) {
        match hand {
            Some(h) => self.weapons_drawn.insert(key.to_owned(), h),
            None => self.weapons_drawn.remove(key),
        };
    }
}
