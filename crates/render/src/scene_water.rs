//! Water inside a [`Scene`]: planes are queued by the caller, uploaded in
//! [`Scene::update`], and the noise textures of their styles stream through
//! the scene's texture cache (touched every frame, so never evicted while a
//! plane or the mesh style uses them).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::{Res, Scene};
use crate::cache::AssetState;
use crate::gpu::{Renderer, WaterId};
use crate::water::{WaterPlane, WaterStyle};

/// Water state of a scene.
#[derive(Default)]
pub(super) struct WaterState {
    resident: HashMap<u64, (WaterId, Arc<WaterStyle>)>,
    queued: Vec<(u64, WaterPlane)>,
    removed: Vec<u64>,
    mesh_style: Option<Arc<WaterStyle>>,
    mesh_style_dirty: bool,
}

impl Scene {
    /// Queues a water plane under `key` (replacing any plane with that key)
    /// and starts loading its noise texture. Uploaded in
    /// [`update`](Self::update); never blocks.
    pub fn add_water(&mut self, key: u64, plane: WaterPlane) {
        for t in plane.style.noise_textures.iter().flatten() {
            self.textures.request(t);
        }
        self.water.queued.retain(|(k, _)| *k != key);
        if self.water.resident.contains_key(&key) {
            self.water.removed.push(key);
        }
        self.water.queued.push((key, plane));
    }

    /// Drops the water plane stored under `key`.
    pub fn remove_water(&mut self, key: u64) {
        self.water.queued.retain(|(k, _)| *k != key);
        self.water.removed.push(key);
    }

    /// Draws `BSWaterShaderProperty` meshes (streams, waterfalls) with this
    /// style; without one they stay hidden.
    pub fn set_water_mesh_style(&mut self, style: Arc<WaterStyle>) {
        for t in style.noise_textures.iter().flatten() {
            self.textures.request(t);
        }
        self.water.mesh_style = Some(style);
        self.water.mesh_style_dirty = true;
    }

    /// Water planes uploaded and not removed.
    pub fn water_planes(&self) -> usize {
        self.water.resident.len()
    }

    pub(super) fn update_water(&mut self, r: &mut Renderer) {
        for key in std::mem::take(&mut self.water.removed) {
            if let Some((id, _)) = self.water.resident.remove(&key) {
                r.remove_water_plane(id);
            }
        }
        for (key, plane) in std::mem::take(&mut self.water.queued) {
            let id = r.add_water_plane(&plane);
            self.water.resident.insert(key, (id, plane.style));
        }
        if self.water.mesh_style_dirty
            && let Some(s) = &self.water.mesh_style
        {
            r.set_mesh_water_style(s);
            self.water.mesh_style_dirty = false;
        }
        let paths: HashSet<String> = self
            .water
            .resident
            .values()
            .map(|(_, s)| s)
            .chain(self.water.mesh_style.as_ref())
            .flat_map(|s| s.noise_textures.iter().flatten().cloned())
            .collect();
        for p in paths {
            self.lru.touch(&Res::Texture(p.clone()), self.frame);
            if !r.has_texture(&p) && matches!(self.textures.get(&p), AssetState::Unknown) {
                self.textures.request(&p);
            }
        }
    }
}
