//! Water inside a [`Scene`]: planes are queued by the caller, uploaded in
//! [`Scene::update`], and the noise textures of their styles stream through
//! the scene's texture cache (touched in every frame that may evict,
//! `Scene::residency_due_now`, so never evicted while a plane, the mesh
//! style or a placed instance's water type uses them).
//! Water meshes are drawn with their instance's water type
//! ([`crate::Instance::water`], styles from [`Scene::set_water_type`]),
//! else with the mesh style.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::{Res, Scene};
use crate::cache::AssetState;
use crate::gpu::{Renderer, WaterId};
use crate::water::{WaterPlane, WaterStyle};

/// The noise textures of a style and of its related waters.
fn noise_paths(style: &WaterStyle) -> impl Iterator<Item = &str> {
    style
        .with_related()
        .flat_map(|s| s.noise_textures.iter().flatten().map(String::as_str))
}

/// Water state of a scene.
#[derive(Default)]
pub(super) struct WaterState {
    resident: HashMap<u64, (WaterId, Arc<WaterStyle>)>,
    queued: Vec<(u64, WaterPlane)>,
    removed: Vec<u64>,
    mesh_style: Option<Arc<WaterStyle>>,
    mesh_style_dirty: bool,
    /// Water types by caller id ([`Scene::set_water_type`]).
    types: HashMap<u64, Arc<WaterStyle>>,
    /// Water types the placed instances name ([`crate::Instance::water`]).
    used: HashSet<u64>,
    /// Renderer style slot of each used water type, once registered.
    slots: HashMap<u64, u32>,
}

impl Scene {
    /// Queues a water plane under `key` (replacing any plane with that key)
    /// and starts loading its noise texture. Uploaded in
    /// [`update`](Self::update); never blocks.
    pub fn add_water(&mut self, key: u64, plane: WaterPlane) {
        for t in noise_paths(&plane.style) {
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
        for t in noise_paths(&style) {
            self.textures.request(t);
        }
        self.water.mesh_style = Some(style);
        self.water.mesh_style_dirty = true;
    }

    /// The style of water type `id` (see [`crate::Instance::water`]):
    /// the water shapes of instances naming it are drawn with it instead
    /// of the mesh style. Its noise textures load once an instance names
    /// it.
    pub fn set_water_type(&mut self, id: u64, style: Arc<WaterStyle>) {
        if self.water.used.contains(&id) {
            for t in noise_paths(&style) {
                self.textures.request(t);
            }
        }
        self.water.slots.remove(&id);
        self.water.types.insert(id, style);
        self.residency_due = true;
    }

    /// An instance names water type `id`.
    pub(super) fn water_type_used(&mut self, id: u64) {
        if self.water.used.insert(id)
            && let Some(style) = self.water.types.get(&id)
        {
            for t in noise_paths(style) {
                self.textures.request(t);
            }
        }
    }

    /// The renderer's style slot of water type `id`, once uploaded.
    pub(super) fn water_slot(&self, id: u64) -> Option<u32> {
        self.water.slots.get(&id).copied()
    }

    /// Water planes uploaded and not removed.
    pub fn water_planes(&self) -> usize {
        self.water.resident.len()
    }

    /// `look`: the noise textures are marked and asked for, as they are
    /// whenever a plane or a style came.
    pub(super) fn update_water(&mut self, r: &mut Renderer, look: bool) {
        for key in std::mem::take(&mut self.water.removed) {
            if let Some((id, _)) = self.water.resident.remove(&key) {
                r.remove_water_plane(id);
            }
        }
        let mut came = !self.water.queued.is_empty();
        for (key, plane) in std::mem::take(&mut self.water.queued) {
            let id = r.add_water_plane(&plane);
            self.water.resident.insert(key, (id, plane.style));
        }
        if self.water.mesh_style_dirty
            && let Some(s) = &self.water.mesh_style
        {
            r.set_mesh_water_style(s);
            came = true;
            self.water.mesh_style_dirty = false;
        }
        for id in &self.water.used {
            if self.water.slots.contains_key(id) {
                continue;
            }
            if let Some(style) = self.water.types.get(id) {
                let slot = r.register_water_style(style);
                self.water.slots.insert(*id, slot);
                came = true;
            }
        }
        if !(look || came) {
            return;
        }
        let used_types = self
            .water
            .used
            .iter()
            .filter_map(|id| self.water.types.get(id));
        let paths: HashSet<String> = self
            .water
            .resident
            .values()
            .map(|(_, s)| s)
            .chain(self.water.mesh_style.as_ref())
            .chain(used_types)
            .flat_map(|s| noise_paths(s).map(str::to_owned))
            .collect();
        for p in paths {
            self.lru.touch(&Res::Texture(p.clone()), self.frame);
            if !r.has_texture(&p) && matches!(self.textures.get(&p), AssetState::Unknown) {
                self.textures.request(&p);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::water::RelatedWaters;

    fn textured(path: &str) -> WaterStyle {
        WaterStyle {
            noise_textures: [Some(path.into()), None, None],
            ..WaterStyle::default()
        }
    }

    /// The related waters' noise streams in with the water that names
    /// them, so a swap at dusk or on diving does not wait for a file.
    #[test]
    fn a_water_needs_the_noise_of_its_related_waters() {
        let style = WaterStyle {
            related: RelatedWaters {
                nighttime: Some(Arc::new(textured("textures/water/night.dds"))),
                underwater: Some(Arc::new(textured("textures/water/under.dds"))),
                ..RelatedWaters::default()
            },
            ..textured("textures/water/day.dds")
        };
        let mut paths: Vec<&str> = noise_paths(&style).collect();
        paths.sort_unstable();
        assert_eq!(
            paths,
            [
                "textures/water/day.dds",
                "textures/water/night.dds",
                "textures/water/under.dds"
            ]
        );
    }
}
