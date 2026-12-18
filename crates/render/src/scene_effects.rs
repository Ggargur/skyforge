//! Effects drawn by the scene: models played as effects (spell art in
//! the hands, projectiles, hit art, explosions), with their sequences,
//! billboards, animated shaders and particles, and membrane shaders
//! drawn over actors (`EFSH`). See [`crate::effect_model`].
//!
//! Each effect has its own materials (their values move with its
//! sequence) and particle simulations; they live as long as the effect
//! and go with it. The effect's clock is the scene's animation clock.

use std::collections::HashMap;

use glam::{Mat4, Vec3};

use super::Scene;
use crate::batch::{DrawItem, MaterialId, ParticleDraw, ParticleFrame, SkinnedItem};
use crate::gpu::Renderer;
use crate::material::Material;
use crate::particles::ParticleSim;

/// Particles drawn at most each frame, over every effect.
pub const MAX_FRAME_PARTICLES: usize = 8192;
/// Effects playing at most, addon children and lingering ones included: a
/// model whose addon node names a model with the same node would spawn one
/// level a frame, and a cast every few frames (an explosion a key) would
/// add one more each.
pub const MAX_EFFECTS: usize = 512;

/// One model played as an effect.
pub(super) struct EffectInst {
    model: String,
    transform: Mat4,
    /// The sequence asked for, and when it started (scene clock).
    sequence: Option<String>,
    started: f64,
    /// The effect is going: no more particles, gone once the last dies.
    stopping: bool,
    /// Per shape of the resident model: its own material (None for a
    /// shape not drawn) and the textures bound.
    materials: Vec<Option<(MaterialId, Vec<String>)>>,
    /// Per particle system: its simulation and material.
    sims: Vec<(ParticleSim, MaterialId, Vec<String>)>,
    /// Built for the model as resident (its shapes' count).
    built: bool,
    seed: u64,
    /// The effects its addon nodes play.
    children: Vec<u64>,
}

impl EffectInst {
    pub(super) fn model(&self) -> &String {
        &self.model
    }
}

/// A membrane over an actor.
pub(super) struct MembraneInst {
    material: MaterialId,
    textures: Vec<String>,
    source: Material,
}

/// The effect state of a scene.
#[derive(Default)]
pub(super) struct EffectState {
    pub(super) effects: HashMap<u64, EffectInst>,
    pub(super) membranes: HashMap<(String, u32), MembraneInst>,
    pub(super) draws: Vec<DrawItem>,
    pub(super) particles: ParticleFrame,
    /// Membrane changes for the next update.
    pending: Vec<(String, u32, Option<Material>)>,
    /// The clock when effects were last stepped.
    clock: Option<f64>,
}

/// The effect id of the `k`th addon node of the effect `parent`.
fn addon_id(parent: u64, k: usize) -> u64 {
    (parent.rotate_left(17) ^ 0xADD0_0000_0000_0000).wrapping_add(k as u64 + 1)
}

/// Whether a shape of an effect model is drawn. A heat-warp surface (a
/// refraction shape whose texture is a normal map, `healfxhand01.nif`'s
/// `warp`) only distorts the screen behind it; drawn as geometry it is a
/// flat sheet, so without a distortion pass it stays out (as it does in
/// placed models, [`Material::is_pure_distortion`]).
fn draws_in_effect(source: &Material) -> bool {
    !source.is_pure_distortion()
}

/// Whether an addon child may be played: it already is, or there is room.
fn may_spawn(playing: usize, exists: bool) -> bool {
    exists || playing < MAX_EFFECTS
}

impl Scene {
    /// Plays `model` at `transform` as the effect `id`: its sequence
    /// `sequence` (the model's default when None; see
    /// [`crate::effect_model::EffectGraph::default_sequence`]) from now,
    /// its particles and animated shaders. Calling it again moves the
    /// effect; a new sequence starts over.
    pub fn set_effect(&mut self, id: u64, model: &str, transform: Mat4, sequence: Option<&str>) {
        let now = self.anim_time;
        if let Some(e) = self.fx.effects.get_mut(&id)
            && e.model == model
        {
            e.transform = transform;
            e.stopping = false;
            if e.sequence.as_deref() != sequence {
                e.sequence = sequence.map(str::to_owned);
                e.started = now;
            }
            return;
        }
        let key = sky_vfs::normalize_path(model);
        if let Some(e) = self.fx.effects.get_mut(&id)
            && e.model == key
        {
            e.transform = transform;
            e.stopping = false;
            return;
        }
        if !may_spawn(self.fx.effects.len(), self.fx.effects.contains_key(&id)) {
            return;
        }
        self.models.request(&key);
        if let Some(old) = self.fx.effects.remove(&id) {
            // Its addon children go with it.
            let children = old.children.clone();
            self.fx_garbage.push(old);
            for c in children {
                self.remove_effect(c, false);
            }
        }
        self.fx.effects.insert(
            id,
            EffectInst {
                model: key,
                transform,
                sequence: sequence.map(str::to_owned),
                started: now,
                stopping: false,
                materials: Vec::new(),
                sims: Vec::new(),
                built: false,
                seed: id,
                children: Vec::new(),
            },
        );
    }

    /// Ends the effect `id`: its shapes go now; its particles stop being
    /// born and go once the last has died (`linger`), or at once.
    pub fn remove_effect(&mut self, id: u64, linger: bool) {
        let children = if linger {
            match self.fx.effects.get_mut(&id) {
                Some(e) => {
                    e.stopping = true;
                    e.children.clone()
                }
                None => Vec::new(),
            }
        } else if let Some(e) = self.fx.effects.remove(&id) {
            let c = e.children.clone();
            self.fx_garbage.push(e);
            c
        } else {
            Vec::new()
        };
        for c in children {
            self.remove_effect(c, linger);
        }
    }

    /// The models the addon nodes of effect models play: the `ADDN`
    /// records' models by their node index.
    pub fn set_addon_models(&mut self, models: HashMap<i32, String>) {
        self.addon_models = models;
    }

    /// Effects playing (lingering ones included).
    pub fn effect_count(&self) -> usize {
        self.fx.effects.len()
    }

    /// The ids of the effects playing.
    pub fn effect_ids(&self) -> Vec<u64> {
        self.fx.effects.keys().copied().collect()
    }

    /// The node `node` (lowercase skeleton name) of the actor `key` as
    /// last posed, node → world.
    pub fn actor_node_world(&self, key: &str, node: &str) -> Option<Mat4> {
        let a = self.posed.get(*self.posed_index.get(key)?)?;
        let i = *a.skeleton.index.get(node)?;
        let m = a.pose.get(i)?;
        Some(a.transform * *m)
    }

    /// Draws `material` (a membrane: [`Material::membrane`]) over the
    /// skinned shapes of the actor `key` as its membrane `slot`, or
    /// (`None`) stops. Called every frame with the membrane's fade; the
    /// next [`Scene::update`] applies it.
    pub fn set_membrane(&mut self, key: &str, slot: u32, material: Option<Material>) {
        self.fx
            .pending
            .retain(|(k, s, _)| !(k == key && *s == slot));
        self.fx.pending.push((key.to_owned(), slot, material));
    }

    fn apply_membranes(&mut self, r: &mut Renderer) {
        for (key, slot, material) in std::mem::take(&mut self.fx.pending) {
            let k = (key, slot);
            match material {
                Some(m) => match self.fx.membranes.get_mut(&k) {
                    Some(inst)
                        if inst.source.textures == m.textures
                            && inst.source.palette == m.palette =>
                    {
                        r.update_material(inst.material, &m);
                        inst.source = m;
                    }
                    _ => {
                        if let Some(old) = self.fx.membranes.remove(&k) {
                            self.forget_bound(r, old.material, &old.textures);
                        }
                        let (material, textures) = self.bind_material(r, &m);
                        self.fx.membranes.insert(
                            k,
                            MembraneInst {
                                material,
                                textures,
                                source: m,
                            },
                        );
                    }
                },
                None => {
                    if let Some(old) = self.fx.membranes.remove(&k) {
                        self.forget_bound(r, old.material, &old.textures);
                    }
                }
            }
        }
    }

    /// The node an effect model asks to hang from (its `AttachT` extra
    /// data, `NamedNode&MagicEffectsNode`), lowercase, once it is
    /// resident.
    pub fn effect_attach_node(&self, model: &str) -> Option<String> {
        let key = sky_vfs::normalize_path(model);
        self.effect_graphs.get(&key)?.as_ref()?.attach.clone()
    }

    /// The membrane slots on actor `key`.
    pub fn membranes_on(&self, key: &str) -> Vec<u32> {
        self.fx
            .membranes
            .keys()
            .filter(|(k, _)| k == key)
            .map(|(_, s)| *s)
            .collect()
    }

    /// Removes a material bound by [`Scene::bind_material`].
    pub(super) fn forget_bound(
        &mut self,
        r: &mut Renderer,
        material: MaterialId,
        textures: &[String],
    ) {
        r.remove_material(material);
        self.waiters.forget_material(material);
        for t in textures {
            if let Some(u) = self.users.get_mut(t) {
                u.retain(|&m| m != material);
            }
        }
    }

    fn drop_effect(&mut self, r: &mut Renderer, e: EffectInst) {
        self.drop_parts(r, e.materials, e.sims);
    }

    #[allow(clippy::type_complexity)]
    fn drop_parts(
        &mut self,
        r: &mut Renderer,
        materials: Vec<Option<(MaterialId, Vec<String>)>>,
        sims: Vec<(ParticleSim, MaterialId, Vec<String>)>,
    ) {
        for (m, t) in materials.into_iter().flatten() {
            self.forget_bound(r, m, &t);
        }
        for (_, m, t) in sims {
            self.forget_bound(r, m, &t);
        }
    }

    /// Steps the effects to the animation clock: materials, draws and
    /// particles for the frame.
    pub(super) fn update_effects(&mut self, r: &mut Renderer) {
        for e in std::mem::take(&mut self.fx_garbage) {
            self.drop_effect(r, e);
        }
        self.apply_membranes(r);
        let now = self.anim_time;
        let dt = self.fx.clock.map_or(0.0, |c| (now - c).max(0.0)) as f32;
        self.fx.clock = Some(now);
        let eye = self.anim_eye.unwrap_or(Vec3::ZERO);
        let mut draws = Vec::new();
        let mut frame = ParticleFrame::default();
        let ids: Vec<u64> = self.fx.effects.keys().copied().collect();
        let mut finished = Vec::new();
        let mut spawn: Vec<(u64, String, Mat4)> = Vec::new();
        let mut stop: Vec<u64> = Vec::new();
        for id in ids {
            let Some(mut e) = self.fx.effects.remove(&id) else {
                continue;
            };
            let resident = self.resident.get(&e.model).cloned();
            let Some(shapes) = resident else {
                // Not loaded yet, or evicted: rebuild when it is.
                if e.built {
                    let materials = std::mem::take(&mut e.materials);
                    let sims = std::mem::take(&mut e.sims);
                    self.drop_parts(r, materials, sims);
                    e.built = false;
                }
                if e.stopping {
                    continue;
                }
                self.fx.effects.insert(id, e);
                continue;
            };
            let graph = self.effect_graphs.get(&e.model).cloned().flatten();
            if !e.built {
                e.materials = shapes
                    .iter()
                    .map(|s| {
                        let anim = graph.as_ref().is_some_and(|g| {
                            g.node_of(s.block).is_some() && (s.effect || !g.sequences.is_empty())
                        });
                        anim.then(|| self.bind_material(r, &s.source))
                    })
                    .collect();
                if let Some(g) = &graph {
                    e.sims = g
                        .systems
                        .iter()
                        .enumerate()
                        .map(|(i, (d, _))| {
                            let (m, t) = self.bind_material(r, &d.material);
                            (ParticleSim::new(d, e.seed.wrapping_add(i as u64)), m, t)
                        })
                        .collect();
                }
                e.built = true;
            }
            let t = now - e.started;
            let seq = graph.as_ref().and_then(|g| match &e.sequence {
                Some(n) => g.sequence(n).or_else(|| g.default_sequence()),
                None => g.default_sequence(),
            });
            let pose = graph.as_ref().map(|g| g.pose(seq, t, e.transform, eye));
            if let (Some(g), Some(p)) = (&graph, &pose)
                && !e.stopping
            {
                for (k, &(node, value)) in g.addons.iter().enumerate() {
                    if let Some(model) = self.addon_models.get(&value) {
                        let child = addon_id(id, k);
                        spawn.push((child, model.clone(), p.world[node]));
                        if !e.children.contains(&child) {
                            e.children.push(child);
                        }
                    }
                }
            }
            if !e.stopping {
                for (i, s) in shapes.iter().enumerate() {
                    let own = e.materials.get(i).and_then(|m| m.as_ref());
                    let node = graph.as_ref().and_then(|g| g.node_of(s.block));
                    let (transform, material) = match (&graph, &pose, node, own) {
                        (Some(g), Some(p), Some(n), Some((mat, _))) => {
                            let m = g.material(p, n, &s.source, t);
                            r.update_material(*mat, &m);
                            (p.world[n], *mat)
                        }
                        (_, Some(p), Some(n), None) => (p.world[n], s.material),
                        _ => (e.transform * s.local, s.material),
                    };
                    // A node scaled to nothing is not there.
                    if transform.x_axis.truncate().length_squared() < 1e-8 {
                        continue;
                    }
                    if !draws_in_effect(&s.source) {
                        continue;
                    }
                    draws.push(DrawItem {
                        mesh: s.mesh,
                        material,
                        transform,
                        blended: s.blended,
                        center: transform.transform_point3(s.local_center),
                        no_sort: s.no_sort,
                        emittance: None,
                        water: None,
                    });
                }
            }
            if let (Some(g), Some(p)) = (&graph, &pose) {
                for (i, (sim, mat, _)) in e.sims.iter_mut().enumerate() {
                    let Some((desc, node)) = g.systems.get(i) else {
                        continue;
                    };
                    let mut desc_now = desc.clone();
                    for (j, em) in desc_now.emitters.iter_mut().enumerate() {
                        for (param, v) in p.emitters.get(&(i, j)).into_iter().flatten() {
                            use crate::effect_model::EmitterParam as P;
                            match param {
                                P::BirthRate => em.birth_rate = crate::particles::Track::Const(*v),
                                P::Active => em.active = crate::particles::Track::Const(*v > 0.5),
                                P::LifeSpan => em.life_span = *v,
                                P::Radius => em.radius = *v,
                                P::Speed => em.speed = *v,
                            }
                        }
                    }
                    // The system's frame follows its (animated) node.
                    let root_from_node = e.transform.inverse() * p.world[*node];
                    let shift = root_from_node * desc.frame.inverse();
                    for em in &mut desc_now.emitters {
                        em.frame = shift * em.frame;
                    }
                    sim.stopping = e.stopping;
                    sim.step(&desc_now, e.transform, dt);
                    if frame.vertices.len() / 4 >= MAX_FRAME_PARTICLES {
                        continue;
                    }
                    let start = frame.indices.len() as u32;
                    sim.quads(
                        &desc_now,
                        e.transform,
                        eye,
                        Vec3::Z,
                        &mut frame.vertices,
                        &mut frame.indices,
                    );
                    let end = frame.indices.len() as u32;
                    if end > start {
                        frame.draws.push(ParticleDraw {
                            material: *mat,
                            indices: start..end,
                            center: p.world[*node].w_axis.truncate(),
                        });
                    }
                }
            }
            let done = e.stopping && e.sims.iter().all(|(s, _, _)| s.particles.is_empty());
            if e.stopping {
                stop.extend(e.children.iter().copied());
            }
            if done {
                finished.push(e);
            } else {
                self.fx.effects.insert(id, e);
            }
        }
        for e in finished {
            self.drop_effect(r, e);
        }
        for (child, model, transform) in spawn {
            if may_spawn(self.fx.effects.len(), self.fx.effects.contains_key(&child)) {
                self.set_effect(child, &model, transform, None);
            }
        }
        for child in stop {
            self.remove_effect(child, true);
        }
        frame.sort(eye);
        self.fx.draws = draws;
        self.fx.particles = frame;
    }

    /// The membrane draws over the actors' skinned shapes.
    pub(super) fn membrane_items(&self) -> Vec<SkinnedItem> {
        let mut out = Vec::new();
        if self.fx.membranes.is_empty() {
            return out;
        }
        for ((key, _), m) in &self.fx.membranes {
            let Some(a) = self.posed_index.get(key).and_then(|&i| self.posed.get(i)) else {
                continue;
            };
            for item in self
                .actor_skinned
                .get(a.skinned.clone())
                .into_iter()
                .flatten()
            {
                out.push(SkinnedItem {
                    material: m.material,
                    blended: true,
                    ..item.clone()
                });
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::material::TextureSlots;

    #[test]
    fn addon_children_stop_at_the_effect_cap() {
        assert!(may_spawn(MAX_EFFECTS - 1, false));
        assert!(!may_spawn(MAX_EFFECTS, false), "no room for a new one");
        assert!(may_spawn(MAX_EFFECTS, true), "one playing keeps moving");
    }

    fn scene() -> Scene {
        Scene::new(
            std::sync::Arc::new(sky_vfs::Vfs::builder().build().unwrap()),
            1,
        )
    }

    #[test]
    fn effects_of_any_kind_stop_at_the_cap() {
        let mut s = scene();
        for id in 0..MAX_EFFECTS as u64 + 50 {
            s.set_effect(id, "meshes/fx.nif", Mat4::IDENTITY, None);
        }
        assert_eq!(s.effect_count(), MAX_EFFECTS);
        // One playing still moves and may change its model.
        s.set_effect(3, "meshes/fx.nif", Mat4::from_translation(Vec3::X), None);
        s.set_effect(4, "meshes/other.nif", Mat4::IDENTITY, None);
        assert_eq!(s.effect_count(), MAX_EFFECTS);
        // A lingering one still counts; a removed one makes room.
        s.remove_effect(5, true);
        s.set_effect(10_000, "meshes/fx.nif", Mat4::IDENTITY, None);
        assert_eq!(s.effect_count(), MAX_EFFECTS);
        s.remove_effect(5, false);
        s.set_effect(10_000, "meshes/fx.nif", Mat4::IDENTITY, None);
        assert_eq!(s.effect_count(), MAX_EFFECTS);
        assert!(s.fx.effects.contains_key(&10_000));
    }

    #[test]
    fn a_new_model_under_a_live_id_takes_its_addon_children_with_it() {
        let mut s = scene();
        s.set_effect(1, "meshes/a.nif", Mat4::IDENTITY, None);
        s.set_effect(2, "meshes/child.nif", Mat4::IDENTITY, None);
        s.fx.effects.get_mut(&1).unwrap().children.push(2);
        s.set_effect(1, "meshes/b.nif", Mat4::IDENTITY, None);
        assert_eq!(s.effect_ids(), [1]);
        assert_eq!(s.fx.effects[&1].model(), "meshes/b.nif");
    }

    #[test]
    fn a_heat_warp_shape_is_not_drawn_in_an_effect() {
        let warp = Material {
            refraction: true,
            textures: TextureSlots {
                diffuse: Some("textures/effects/vaportilenormal_n.dds".to_owned()),
                ..Default::default()
            },
            ..Material::default()
        };
        assert!(!draws_in_effect(&warp));
        // The same texture without the refraction flag, and a refraction
        // shape with a colour map, are drawn.
        let plain = Material {
            refraction: false,
            ..warp.clone()
        };
        assert!(draws_in_effect(&plain));
        assert!(draws_in_effect(&Material::default()));
    }
}
