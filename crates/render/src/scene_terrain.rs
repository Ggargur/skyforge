//! Landscape streaming inside a [`Scene`]: quadrant meshes are built by the
//! caller (on worker threads), queued here and uploaded in
//! [`Scene::update`]; their textures stream through the scene's texture
//! cache, and quadrants are rebound as textures arrive. Textures a live
//! landscape binds are touched in every frame that may evict
//! (`Scene::residency_due_now`), so they are never evicted.

use std::collections::{HashMap, VecDeque};

use super::{Res, Scene};
use crate::cache::AssetState;
use crate::gpu::{Renderer, TerrainId};
use crate::terrain::TerrainMesh;

/// A resident quadrant.
pub(super) struct ResidentQuad {
    id: TerrainId,
    /// Diffuse and normal paths it binds.
    textures: Vec<String>,
    /// How many of `textures` were on the GPU when it was last bound.
    bound: usize,
}

/// Landscape state of a scene.
#[derive(Default)]
pub(super) struct TerrainState {
    resident: HashMap<u64, Vec<ResidentQuad>>,
    queued: VecDeque<(u64, TerrainMesh)>,
    removed: Vec<u64>,
}

fn quad_textures(t: &[crate::terrain::TerrainTexture]) -> Vec<String> {
    t.iter()
        .flat_map(|t| std::iter::once(t.diffuse.clone()).chain(t.normal.clone()))
        .collect()
}

impl Scene {
    /// Queues a cell's landscape under `key` (replacing any landscape with
    /// that key) and starts loading its textures. Uploaded in
    /// [`update`](Self::update); never blocks.
    pub fn add_terrain(&mut self, key: u64, mesh: TerrainMesh) {
        for t in mesh.texture_paths() {
            self.textures.request(&t);
        }
        self.terrain.queued.retain(|(k, _)| *k != key);
        if self.terrain.resident.contains_key(&key) {
            self.terrain.removed.push(key);
        }
        self.terrain.queued.push_back((key, mesh));
    }

    /// Drops the landscape stored under `key` (freed in the next update).
    pub fn remove_terrain(&mut self, key: u64) {
        self.terrain.queued.retain(|(k, _)| *k != key);
        self.terrain.removed.push(key);
    }

    /// Landscape cells uploaded and not removed.
    pub fn terrain_cells(&self) -> usize {
        self.terrain.resident.len()
    }

    /// Landscape cells queued for upload.
    pub fn terrain_pending(&self) -> usize {
        self.terrain.queued.len()
    }

    /// Frees removed landscapes, uploads queued ones and, with `look` or
    /// after an upload, touches their textures and rebinds quadrants whose
    /// textures arrived.
    pub(super) fn update_terrain(&mut self, r: &mut Renderer, look: bool) {
        for key in std::mem::take(&mut self.terrain.removed) {
            for q in self.terrain.resident.remove(&key).unwrap_or_default() {
                r.remove_terrain(q.id);
            }
        }
        let came = !self.terrain.queued.is_empty();
        while let Some((key, mesh)) = self.terrain.queued.pop_front() {
            // Hidden quadrants are not drawn: nothing to upload.
            let quads = mesh
                .quads
                .iter()
                .filter(|q| !q.hidden)
                .map(|q| {
                    let textures = quad_textures(&q.textures);
                    let bound = textures.iter().filter(|t| r.has_texture(t)).count();
                    ResidentQuad {
                        id: r.upload_terrain(q),
                        textures,
                        bound,
                    }
                })
                .collect();
            self.terrain.resident.insert(key, quads);
        }
        if !(look || came) {
            return;
        }
        let mut rebind = Vec::new();
        for q in self.terrain.resident.values_mut().flatten() {
            let mut now = 0;
            for t in &q.textures {
                self.lru.touch(&Res::Texture(t.clone()), self.frame);
                if r.has_texture(t) {
                    now += 1;
                } else if matches!(self.textures.get(t), AssetState::Unknown) {
                    // Evicted while unused, needed again.
                    self.textures.request(t);
                }
            }
            if now != q.bound {
                q.bound = now;
                rebind.push(q.id);
            }
        }
        r.refresh_terrain(rebind);
    }
}
