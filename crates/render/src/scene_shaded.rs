//! Effect shaders on models, not on an actor's skin: the glow of an
//! enchanted weapon ([`Scene::set_model_membrane`]: a model's shapes drawn
//! again with a membrane material) and the addon models of a shader
//! (`EFSH` addon models, [`Scene::set_skin_addons`]: models hung over an
//! actor's body that scale and fade with the shader). A child of
//! [`super`] (the effects).
//!
//! Both are asked for every frame they are shown and end the update after
//! the last ask (or with their actor): nothing outlives its caller, so a
//! save loaded or a cell left cannot leave one behind.

use std::collections::HashMap;
use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};

use super::{EffectInst, Hung, MembraneInst};
use crate::batch::{DrawItem, MaterialId};
use crate::gpu::Renderer;
use crate::material::{AlphaBlend, BlendFactor, Material};
use crate::particles::Rng;
use crate::scene::Scene;

/// Tag of the effect ids of skin addon models (the top byte).
const ADDON_TAG: u64 = 0xB5 << 56;
/// Models drawn with a membrane at most at once.
pub const MAX_MODEL_MEMBRANES: usize = 64;
/// Actors that carry addon models at most at once, and models each.
pub const MAX_ADDON_SETS: usize = 16;
pub const MAX_ADDON_MODELS: usize = 24;

/// A model drawn with a membrane (see [`Scene::set_model_membrane`]).
pub(super) struct ModelMembrane {
    model: String,
    transform: Mat4,
    view_model: bool,
    source: Material,
    bound: Option<MembraneInst>,
    /// Asked for since the last update.
    fresh: bool,
    /// The actor and node it hangs from
    /// ([`Scene::hang_model_membrane`]).
    hung: Option<Hung>,
}

impl ModelMembrane {
    pub(super) fn follow(&mut self, place: impl Fn(&Hung) -> Option<Mat4>) {
        if let Some(m) = self.hung.as_ref().and_then(place) {
            self.transform = m;
        }
    }

    pub(super) fn bound(&self) -> Option<&MembraneInst> {
        self.bound.as_ref()
    }
}

/// What an effect shader hangs over an actor.
#[derive(Debug, Clone, PartialEq)]
pub struct SkinAddons {
    /// One model per piece, normalised paths (at most
    /// [`MAX_ADDON_MODELS`] are played).
    pub models: Arc<[String]>,
    /// The pieces' scale now.
    pub scale: f32,
    /// Their opacity now, 0 to 1.
    pub fade: f32,
}

/// The addon models of one actor and slot.
pub(super) struct AddonSet {
    wanted: SkinAddons,
    /// The effects playing them, one per model.
    ids: Vec<u64>,
    fresh: bool,
}

/// The effect id of piece `index` of the addons of `key` in `slot`.
fn addon_piece_id(key: &str, slot: u32, index: usize) -> u64 {
    let h = key
        .bytes()
        .chain(slot.to_le_bytes())
        .chain((index as u32).to_le_bytes())
        .fold(0xCBF2_9CE4_8422_2325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01B3)
        });
    ADDON_TAG | (h & ((1 << 56) - 1))
}

/// `m` at opacity `fade` (0 to 1): its opacity scaled, and blended when
/// it was not, so an opaque model fades too. The shader multiplies the
/// opacity in before the alpha test, so the threshold is scaled with it:
/// what was cut stays cut, and nothing more.
pub(in crate::scene) fn faded(mut m: Material, fade: f32) -> Material {
    let fade = if fade.is_finite() {
        fade.clamp(0.0, 1.0)
    } else {
        1.0
    };
    if fade >= 0.999 {
        return m;
    }
    m.opacity *= fade;
    if let Some(test) = &mut m.alpha.test {
        test.threshold *= fade;
    }
    if m.alpha.blend.is_none() {
        m.cover = true;
        m.alpha.blend = Some(AlphaBlend {
            src: BlendFactor::SrcAlpha,
            dst: BlendFactor::OneMinusSrcAlpha,
        });
    }
    m
}

impl Scene {
    /// Draws the shapes of `model` (a weapon: its blade, not its
    /// scabbard, and no effect shapes) at `transform` with the membrane
    /// `material` over what is drawn there, as the entry `id`. Asked every
    /// frame it is shown; it ends once an update passes without it. In
    /// `view_model` it is drawn in the view model pass, with its camera.
    pub fn set_model_membrane(
        &mut self,
        id: u64,
        model: &str,
        transform: Mat4,
        view_model: bool,
        material: Material,
    ) {
        let key = sky_vfs::normalize_path(model);
        if !self.fx.model_membranes.contains_key(&id)
            && self.fx.model_membranes.len() >= MAX_MODEL_MEMBRANES
        {
            return;
        }
        self.models.request(&key);
        match self.fx.model_membranes.get_mut(&id) {
            Some(m) => {
                m.model = key;
                m.transform = transform;
                m.view_model = view_model;
                m.source = material;
                m.fresh = true;
                m.hung = None;
            }
            None => {
                self.fx.model_membranes.insert(
                    id,
                    ModelMembrane {
                        model: key,
                        transform,
                        view_model,
                        source: material,
                        bound: None,
                        fresh: true,
                        hung: None,
                    },
                );
            }
        }
    }

    /// Hangs the model membrane `id` from the node `node` of the actor
    /// `key`, as [`Scene::hang_effect`] does an effect.
    pub fn hang_model_membrane(&mut self, id: u64, key: &str, node: &str) {
        if let Some(m) = self.fx.model_membranes.get_mut(&id) {
            m.hung = Some(Hung {
                key: key.to_owned(),
                node: node.to_owned(),
            });
        }
    }

    /// Where the model membrane `id` is drawn, model → world.
    pub fn model_membrane_transform(&self, id: u64) -> Option<Mat4> {
        self.fx.model_membranes.get(&id).map(|m| m.transform)
    }

    /// Ends the model membrane `id` at the next update (its material is
    /// freed then).
    pub fn remove_model_membrane(&mut self, id: u64) {
        if let Some(m) = self.fx.model_membranes.get_mut(&id) {
            m.fresh = false;
        }
    }

    /// Model membranes shown now (the entries asked for last).
    pub fn model_membrane_count(&self) -> usize {
        self.fx.model_membranes.len()
    }

    /// Hangs the models of `addons` over the actor `key` as its `slot`,
    /// each at a fixed place on its body (they follow its pose), or
    /// (`None`) takes them off. Asked every frame they are shown; they
    /// go once an update passes without it, and with the actor.
    pub fn set_skin_addons(&mut self, key: &str, slot: u32, addons: Option<SkinAddons>) {
        let k = (key.to_owned(), slot);
        let Some(a) = addons else {
            // Not wanted: gone at the next update.
            if let Some(s) = self.fx.skin_addons.get_mut(&k) {
                s.fresh = false;
            }
            return;
        };
        let room = self.fx.skin_addons.len() < MAX_ADDON_SETS;
        match self.fx.skin_addons.get_mut(&k) {
            Some(s) => {
                s.wanted = a;
                s.fresh = true;
            }
            None if room => {
                self.fx.skin_addons.insert(
                    k,
                    AddonSet {
                        wanted: a,
                        ids: Vec::new(),
                        fresh: true,
                    },
                );
            }
            None => {}
        }
    }

    /// The effects playing the addon models of the actor `key`'s `slot`.
    pub fn skin_addon_effects(&self, key: &str, slot: u32) -> Vec<u64> {
        self.fx
            .skin_addons
            .get(&(key.to_owned(), slot))
            .map(|s| s.ids.clone())
            .unwrap_or_default()
    }

    /// Plays the addon models where their actors' bodies are now, and
    /// ends those no longer asked for.
    pub(super) fn place_skin_addons(&mut self) {
        if self.fx.skin_addons.is_empty() {
            return;
        }
        let sets = std::mem::take(&mut self.fx.skin_addons);
        let mut keep = HashMap::new();
        let mut play: Vec<(u64, String, Mat4, f32)> = Vec::new();
        let mut end: Vec<u64> = Vec::new();
        for ((key, slot), mut set) in sets {
            let posed = self
                .posed_index
                .get(&key)
                .and_then(|&i| self.posed.get(i))
                .filter(|_| set.fresh);
            let Some(a) = posed else {
                end.extend(set.ids);
                continue;
            };
            set.fresh = false;
            let scale = if set.wanted.scale.is_finite() {
                set.wanted.scale.clamp(0.01, 10.0)
            } else {
                1.0
            };
            let mut ids = Vec::new();
            for (i, model) in set.wanted.models.iter().take(MAX_ADDON_MODELS).enumerate() {
                let id = addon_piece_id(&key, slot, i);
                let mut rng = Rng::new(id);
                let at = crate::skin_particles::skin_samples(
                    &a.skeleton,
                    &a.bones,
                    &a.pose,
                    &a.transform,
                    0.0,
                    1,
                    &mut rng,
                );
                let Some(&(point, normal)) = at.first() else {
                    continue;
                };
                let turn = Quat::from_rotation_arc(Vec3::Z, normal)
                    * Quat::from_rotation_z(rng.unit() * std::f32::consts::TAU);
                let m = Mat4::from_scale_rotation_translation(Vec3::splat(scale), turn, point);
                play.push((id, model.clone(), m, set.wanted.fade));
                ids.push(id);
            }
            // Pieces the set no longer has.
            end.extend(set.ids.iter().filter(|i| !ids.contains(i)));
            set.ids = ids;
            keep.insert((key, slot), set);
        }
        self.fx.skin_addons = keep;
        for id in end {
            self.remove_effect(id, false);
        }
        for (id, model, m, fade) in play {
            self.set_effect(id, &model, m, None);
            if let Some(e) = self.fx.effects.get_mut(&id) {
                e.faded = true;
                e.fade = fade.clamp(0.0, 1.0);
            }
        }
    }

    /// Binds and draws the model membranes of the frame, and drops those
    /// not asked for since the last update.
    pub(super) fn step_model_membranes(
        &mut self,
        r: &mut Renderer,
        draws: &mut Vec<DrawItem>,
        vm_draws: &mut Vec<DrawItem>,
    ) {
        if self.fx.model_membranes.is_empty() {
            return;
        }
        let mut all = std::mem::take(&mut self.fx.model_membranes);
        all.retain(|_, m| {
            if m.fresh {
                m.fresh = false;
                return true;
            }
            if let Some(b) = m.bound.take() {
                self.forget_bound(r, b.material, &b.textures);
            }
            false
        });
        for m in all.values_mut() {
            match &mut m.bound {
                Some(b)
                    if b.source.textures == m.source.textures
                        && b.source.palette == m.source.palette =>
                {
                    r.update_material(b.material, &m.source);
                    b.source = m.source.clone();
                }
                slot => {
                    if let Some(old) = slot.take() {
                        self.forget_bound(r, old.material, &old.textures);
                    }
                    let (material, textures) = self.bind_material(r, &m.source);
                    *slot = Some(MembraneInst {
                        material,
                        textures,
                        source: m.source.clone(),
                    });
                }
            }
            let (Some(b), Some(shapes)) = (&m.bound, self.resident.get(&m.model)) else {
                continue;
            };
            let list = if m.view_model {
                &mut *vm_draws
            } else {
                &mut *draws
            };
            list.extend(membrane_draws(shapes, m.transform, b.material));
        }
        self.fx.model_membranes = all;
    }
}

/// The draws of a model's shapes under `material`: what a weapon's glow
/// covers (no scabbard, no effect shapes).
fn membrane_draws(
    shapes: &[super::ResidentShape],
    transform: Mat4,
    material: MaterialId,
) -> impl Iterator<Item = DrawItem> + '_ {
    shapes
        .iter()
        .filter(|s| !s.scabbard && !s.effect)
        .map(move |s| {
            let t = transform * s.local;
            DrawItem {
                mesh: s.mesh,
                material,
                transform: t,
                blended: true,
                center: t.transform_point3(s.local_center),
                no_sort: false,
                emittance: None,
                water: None,
            }
        })
}

impl EffectInst {
    /// Opacity of an addon model's effect (see [`Scene::set_skin_addons`]).
    pub(super) fn fade_of(&self) -> f32 {
        if self.faded { self.fade } else { 1.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fade_blends_an_opaque_material_and_scales_a_blended_ones_opacity() {
        let opaque = Material::default();
        assert!(opaque.alpha.blend.is_none());
        let half = faded(opaque.clone(), 0.5);
        assert_eq!(half.opacity, 0.5);
        assert!(half.cover, "its own alpha is no opacity");
        let mut cut = Material::default();
        cut.alpha.test = Some(crate::material::AlphaTest {
            func: crate::material::AlphaCompare::Greater,
            threshold: 0.5,
        });
        assert_eq!(faded(cut, 0.5).alpha.test.unwrap().threshold, 0.25);
        assert_eq!(
            half.alpha.blend,
            Some(AlphaBlend {
                src: BlendFactor::SrcAlpha,
                dst: BlendFactor::OneMinusSrcAlpha
            })
        );
        // Fully shown: untouched.
        assert_eq!(faded(opaque.clone(), 1.0), opaque);
        // Nonsense is shown whole, not as nothing or as a blow-up.
        assert_eq!(faded(opaque.clone(), f32::NAN), opaque);
        assert_eq!(faded(opaque.clone(), 7.0), opaque);
        assert_eq!(faded(opaque, -1.0).opacity, 0.0);
        // A blended material keeps its blend.
        let mut additive = Material::default();
        additive.alpha.blend = Some(AlphaBlend {
            src: BlendFactor::One,
            dst: BlendFactor::One,
        });
        additive.opacity = 0.8;
        let m = faded(additive, 0.5);
        assert!((m.opacity - 0.4).abs() < 1e-6);
        assert!(!m.cover);
        assert_eq!(m.alpha.blend.unwrap().src, BlendFactor::One);
    }

    fn scene() -> Scene {
        Scene::new(
            std::sync::Arc::new(sky_vfs::Vfs::builder().build().unwrap()),
            1,
        )
    }

    #[test]
    fn model_membranes_stop_at_the_cap_and_an_asked_one_keeps_moving() {
        let mut s = scene();
        for id in 0..(MAX_MODEL_MEMBRANES as u64 + 10) {
            s.set_model_membrane(
                id,
                "meshes/a.nif",
                Mat4::IDENTITY,
                false,
                Material::default(),
            );
        }
        assert_eq!(s.model_membrane_count(), MAX_MODEL_MEMBRANES);
        // One already there is still updated at the cap.
        let at = Mat4::from_translation(Vec3::X);
        s.set_model_membrane(3, "Meshes\\B.nif", at, true, Material::default());
        let m = &s.fx.model_membranes[&3];
        assert_eq!(
            (m.model.as_str(), m.transform, m.view_model),
            ("meshes/b.nif", at, true)
        );
    }

    #[test]
    fn addon_sets_are_capped_and_their_models_truncated() {
        let mut s = scene();
        let many = SkinAddons {
            models: (0..100).map(|i| format!("meshes/{i}.nif")).collect(),
            scale: 1.0,
            fade: 1.0,
        };
        for i in 0..(MAX_ADDON_SETS + 5) {
            s.set_skin_addons(&format!("actors/{i}"), 0, Some(many.clone()));
        }
        assert_eq!(s.fx.skin_addons.len(), MAX_ADDON_SETS);
        // Only so many are played, whatever is asked.
        let first = &s.fx.skin_addons[&("actors/0".to_owned(), 0)];
        assert_eq!(first.wanted.models.len(), 100);
        assert_eq!(
            first.wanted.models.iter().take(MAX_ADDON_MODELS).count(),
            MAX_ADDON_MODELS
        );
    }

    #[test]
    fn addons_of_an_actor_not_drawn_or_no_longer_asked_for_end_with_their_effects() {
        let mut s = scene();
        let key = "actors/9";
        s.set_skin_addons(
            key,
            1,
            Some(SkinAddons {
                models: vec!["meshes/chunk.nif".to_owned()].into(),
                scale: 1.0,
                fade: 1.0,
            }),
        );
        // The pieces were playing (ids as `place_skin_addons` made them).
        let id = addon_piece_id(key, 1, 0);
        s.set_effect(id, "meshes/chunk.nif", Mat4::IDENTITY, None);
        s.fx.skin_addons.get_mut(&(key.to_owned(), 1)).unwrap().ids = vec![id];
        assert_eq!(s.effect_count(), 1);
        // No such actor is posed: the set and its effects go.
        s.place_skin_addons();
        assert!(s.fx.skin_addons.is_empty());
        assert_eq!(s.effect_count(), 0);
        assert!(s.skin_addon_effects(key, 1).is_empty());
    }

    #[test]
    fn asking_for_no_addons_ends_the_set_at_the_next_update() {
        let mut s = scene();
        let a = SkinAddons {
            models: vec!["meshes/c.nif".to_owned()].into(),
            scale: 1.0,
            fade: 1.0,
        };
        s.set_skin_addons("actors/1", 0, Some(a));
        s.set_skin_addons("actors/1", 0, None);
        assert!(!s.fx.skin_addons[&("actors/1".to_owned(), 0)].fresh);
        s.place_skin_addons();
        assert!(s.fx.skin_addons.is_empty());
    }

    #[test]
    fn addon_pieces_have_their_own_stable_effect_ids_outside_the_other_tags() {
        let a = addon_piece_id("actors/1", 7, 0);
        let b = addon_piece_id("actors/1", 7, 1);
        let c = addon_piece_id("actors/2", 7, 0);
        assert_eq!(a, addon_piece_id("actors/1", 7, 0));
        assert!(a != b && a != c);
        for id in [a, b, c] {
            assert_eq!(id >> 56, 0xB5);
        }
    }
}
