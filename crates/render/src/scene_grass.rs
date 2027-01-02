//! Landscape grass inside a [`Scene`]: a cell's instances are built by the
//! caller (on worker threads), queued here and uploaded a few cells per
//! [`Scene::update`]. The grass models are read by their own loader and
//! stay resident (there are a few dozen small ones); their textures stream
//! through the scene's texture cache and are touched every frame, so they
//! are never evicted.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use sky_vfs::Vfs;

use super::{Res, Scene};
use crate::cache::{AssetCache, AssetState};
use crate::gpu::{GrassId, Renderer};
use crate::grass::GrassMesh;
use crate::model::{Model, ModelOptions};

/// Cells of grass uploaded per [`Scene::update`].
pub const GRASS_UPLOADS_PER_UPDATE: usize = 2;

/// A grass model on the GPU.
struct ResidentModel {
    textures: Vec<String>,
    /// How many of `textures` were on the GPU when it was last bound.
    bound: usize,
}

/// Grass state of a scene.
pub(super) struct GrassState {
    models: AssetCache<Model>,
    resident_models: HashMap<String, ResidentModel>,
    resident: HashMap<u64, Vec<GrassId>>,
    queued: VecDeque<(u64, GrassMesh)>,
    removed: Vec<u64>,
}

impl GrassState {
    pub(super) fn new(vfs: Arc<Vfs>) -> GrassState {
        let models = AssetCache::new(1, move |path: &str| {
            let bytes = vfs.read(path).map_err(|e| e.to_string())?;
            Model::from_nif_bytes_with(&bytes, ModelOptions::default()).map_err(|e| e.to_string())
        });
        GrassState {
            models,
            resident_models: HashMap::new(),
            resident: HashMap::new(),
            queued: VecDeque::new(),
            removed: Vec::new(),
        }
    }
}

impl Scene {
    /// Queues a cell's grass under `key` (replacing any grass with that
    /// key) and starts loading its models. Uploaded in
    /// [`update`](Self::update); never blocks.
    pub fn add_grass(&mut self, key: u64, mesh: GrassMesh) {
        for b in &mesh.batches {
            if !self.grass.resident_models.contains_key(&b.model) {
                self.grass.models.request(&b.model);
            }
        }
        self.grass.queued.retain(|(k, _)| *k != key);
        if self.grass.resident.contains_key(&key) {
            self.grass.removed.push(key);
        }
        self.grass.queued.push_back((key, mesh));
    }

    /// Drops the grass stored under `key` (freed in the next update).
    pub fn remove_grass(&mut self, key: u64) {
        self.grass.queued.retain(|(k, _)| *k != key);
        self.grass.removed.push(key);
    }

    /// Cells of grass uploaded and not removed, and how many are queued.
    pub fn grass_cells(&self) -> (usize, usize) {
        (self.grass.resident.len(), self.grass.queued.len())
    }

    pub(super) fn update_grass(&mut self, r: &mut Renderer) {
        for key in std::mem::take(&mut self.grass.removed) {
            for id in self.grass.resident.remove(&key).unwrap_or_default() {
                r.remove_grass(id);
            }
        }
        for path in self.grass.models.poll() {
            match self.grass.models.get(&path) {
                AssetState::Ready(model) => {
                    let textures = r.add_grass_model(&path, &model);
                    for t in &textures {
                        self.textures.request(t);
                    }
                    let bound = textures.iter().filter(|t| r.has_texture(t)).count();
                    self.grass
                        .resident_models
                        .insert(path, ResidentModel { textures, bound });
                }
                AssetState::Failed(e) => {
                    self.failures.push((path, e.to_string()));
                }
                _ => {}
            }
        }
        for _ in 0..GRASS_UPLOADS_PER_UPDATE {
            let Some((key, mesh)) = self.grass.queued.pop_front() else {
                break;
            };
            let ids = mesh
                .batches
                .iter()
                .map(|b| r.upload_grass(b, mesh.bounds))
                .collect();
            self.grass.resident.insert(key, ids);
        }
        for (path, m) in &mut self.grass.resident_models {
            let mut now = 0;
            for t in &m.textures {
                self.lru.touch(&Res::Texture(t.clone()), self.frame);
                if r.has_texture(t) {
                    now += 1;
                } else if matches!(self.textures.get(t), AssetState::Unknown) {
                    // Evicted while unused, needed again.
                    self.textures.request(t);
                }
            }
            if now != m.bound {
                m.bound = now;
                r.refresh_grass_model(path);
            }
        }
    }
}
