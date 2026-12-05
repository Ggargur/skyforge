//! Where streamed cells and the script host put what they show.
//!
//! [`SceneSink`] is the part of [`sky_render::Scene`] that streaming uses;
//! [`RecordingScene`] implements it without a GPU, for tests and for
//! headless runs.

use std::collections::{HashMap, HashSet};

use glam::{Mat4, Vec3};
use sky_render::terrain::TerrainMesh;
use sky_render::{Aabb, Instance, PickMesh, Scene, WaterPlane};

/// Instances, landscape and water of the world being shown.
pub trait SceneSink {
    fn add_instances(&mut self, instances: Vec<Instance>);
    /// Keeps only the instances `keep` accepts (model path, transform).
    fn retain_instances(&mut self, keep: &mut dyn FnMut(&str, &Mat4) -> bool);
    fn add_terrain(&mut self, key: u64, mesh: TerrainMesh);
    fn remove_terrain(&mut self, key: u64);
    fn add_water(&mut self, key: u64, plane: WaterPlane);
    fn remove_water(&mut self, key: u64);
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
}

/// A scene that only remembers what it was given.
#[derive(Debug, Default)]
pub struct RecordingScene {
    pub instances: Vec<Instance>,
    pub terrain: HashSet<u64>,
    pub water: HashSet<u64>,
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
}

impl RecordingScene {
    /// How many instances of `model` are placed.
    pub fn count(&self, model: &str) -> usize {
        self.instances.iter().filter(|i| i.model == model).count()
    }
}

impl SceneSink for RecordingScene {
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
}
