//! Actors drawn see-through (`Actor.SetAlpha`): the draws of a faded
//! actor, what is worn and held included, use copies of its materials at
//! its opacity ([`shaded::faded`]), blended.

use std::collections::HashMap;
use std::ops::Range;

use sky_vfs::normalize_path;

use super::Scene;
use super::effects::shaded;
use crate::scene::MaterialId;
use crate::{Material, Renderer};

/// One material of one actor at its opacity.
struct Faded {
    id: MaterialId,
    source: Material,
    textures: Vec<String>,
}

#[derive(Default)]
pub(super) struct Alphas {
    /// The opacity by actor key, of those not opaque.
    pub(super) of: HashMap<String, f32>,
    /// Their draws in `actor_skinned` and `actor_static`, from the last
    /// rebuild.
    pub(super) spans: Vec<(String, Range<usize>, Range<usize>)>,
    copies: HashMap<(String, MaterialId), Faded>,
    /// The draws were rebuilt with their own materials.
    pub(super) rebuilt: bool,
    /// An opacity changed.
    changed: bool,
}

impl Scene {
    /// Draws the actors `alphas` names (by key) at that opacity (0 to 1),
    /// every other actor opaque. The whole list, each time it is asked.
    pub fn set_actor_alphas(&mut self, alphas: &[(String, f32)]) {
        let new: HashMap<String, f32> = alphas
            .iter()
            .filter(|(_, a)| *a < 0.999)
            .map(|(k, a)| (normalize_path(k), a.max(0.0)))
            .collect();
        if new == self.alphas.of {
            return;
        }
        let same = new.len() == self.alphas.of.len()
            && new.keys().all(|k| self.alphas.of.contains_key(k));
        // Others are faded: the draws start over from their own materials.
        self.actors_dirty |= !same;
        self.alphas.of = new;
        self.alphas.changed = true;
    }

    /// Puts the faded materials on the draws after a rebuild, else moves
    /// their opacity.
    pub(super) fn fade_actors(&mut self, r: &mut Renderer) {
        let rebuilt = std::mem::take(&mut self.alphas.rebuilt);
        let changed = std::mem::take(&mut self.alphas.changed);
        if !rebuilt {
            if changed {
                for ((key, _), c) in &self.alphas.copies {
                    let alpha = self.alphas.of.get(key).copied().unwrap_or(1.0);
                    r.update_material(c.id, &shaded::faded(c.source.clone(), alpha));
                }
            }
            return;
        }
        let mut old = std::mem::take(&mut self.alphas.copies);
        let spans = std::mem::take(&mut self.alphas.spans);
        for (key, skinned, statics) in &spans {
            let Some(&alpha) = self.alphas.of.get(key) else {
                continue;
            };
            for i in skinned.clone() {
                let from = self.actor_skinned[i].material;
                if let Some(id) = self.faded_copy(r, &mut old, key, from, alpha) {
                    self.actor_skinned[i].material = id;
                    self.actor_skinned[i].blended = true;
                }
            }
            for i in statics.clone() {
                let from = self.actor_static[i].material;
                if let Some(id) = self.faded_copy(r, &mut old, key, from, alpha) {
                    self.actor_static[i].material = id;
                    self.actor_static[i].blended = true;
                }
            }
        }
        for c in old.into_values() {
            r.remove_material(c.id);
            self.waiters.forget_material(c.id);
            for t in &c.textures {
                if let Some(users) = self.users.get_mut(t) {
                    users.retain(|&m| m != c.id);
                }
            }
        }
    }

    /// The copy of `from` for the actor `key` at `alpha`: kept from before,
    /// or made.
    fn faded_copy(
        &mut self,
        r: &mut Renderer,
        old: &mut HashMap<(String, MaterialId), Faded>,
        key: &str,
        from: MaterialId,
        alpha: f32,
    ) -> Option<MaterialId> {
        let k = (key.to_owned(), from);
        if let Some(c) = self.alphas.copies.get(&k) {
            return Some(c.id);
        }
        let c = match old.remove(&k) {
            Some(c) => {
                r.update_material(c.id, &shaded::faded(c.source.clone(), alpha));
                c
            }
            None => {
                let source = r.material_of(from)?.clone();
                let faded = shaded::faded(source.clone(), alpha);
                let (id, textures) = self.bind_material(r, &faded);
                Faded {
                    id,
                    source,
                    textures,
                }
            }
        };
        let id = c.id;
        self.alphas.copies.insert(k, c);
        Some(id)
    }

    /// Materials made for faded actors.
    pub fn faded_material_count(&self) -> usize {
        self.alphas.copies.len()
    }
}
