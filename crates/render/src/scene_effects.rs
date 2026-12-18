//! Effects drawn by the scene: models played as effects (spell art in
//! the hands, projectiles, hit art, explosions), with their sequences,
//! billboards, animated shaders and particles, and membrane shaders
//! drawn over actors (`EFSH`). See [`crate::effect_model`].
//!
//! Each effect has its own materials (their values move with its
//! sequence) and particle simulations; they live as long as the effect
//! and go with it. The effect's clock is the scene's animation clock.

use std::collections::{HashMap, HashSet};

use glam::{Mat4, Vec3};

use super::Scene;
use crate::batch::{DrawItem, MaterialId, ParticleDraw, ParticleFrame, SkinnedItem};
use crate::gpu::Renderer;
use crate::material::Material;
use crate::effect_model::EffectGraph;
use crate::particles::ParticleSim;
use crate::skin_particles::{Bound, SkinFx, SkinHost, SkinParticles};
use super::ResidentShape;

/// Particles drawn at most each frame, over every effect.
pub const MAX_FRAME_PARTICLES: usize = 8192;
/// Effects playing at most, addon children and lingering ones included: a
/// model whose addon node names a model with the same node would spawn one
/// level a frame, and a cast every few frames (an explosion a key) would
/// add one more each.
pub const MAX_EFFECTS: usize = 512;
/// Placed references playing their effects at most at once (the nearest
/// ones): a town of torches and braziers must not cost a frame each.
pub const MAX_PLACED_EFFECTS: usize = 96;
/// Placed effects start only while fewer than this many effects play, so
/// the player's own art and the missiles always have room under
/// [`MAX_EFFECTS`].
const PLACED_EFFECT_ROOM: usize = MAX_EFFECTS / 2;
/// How far from the camera a placed reference plays its effects (scene
/// units; a cell is 4096): the animation distance, as actors have.
/// TODO(unverified): the original fades by the object's fade distance.
pub const PLACED_EFFECT_DISTANCE: f32 = super::ANIMATION_DISTANCE;
/// An effect already playing keeps on this much past the distance, and
/// the selection is made again only after the camera moved this far:
/// walking along the edge does not make effects blink.
const PLACED_EFFECT_SLACK: f32 = 512.0;
const PLACED_REFRESH_MOVE: f32 = 256.0;
/// Tag of the effect ids of placed references (the top byte; the game's
/// spell effects use 0xA4..=0xA8).
const PLACED_TAG: u64 = 0xB1 << 56;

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
    /// An effect of a placed reference: it draws only the model's effect
    /// shapes (the reference itself draws the rest) and its particles.
    placed: bool,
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

/// A placed reference whose model has effect content.
struct PlacedCandidate {
    uid: u64,
    key: String,
    transform: Mat4,
}

/// The placed references that play their effects. The candidates are
/// found when instances or models arrive or go, not per frame; each frame
/// costs nothing unless the camera moved [`PLACED_REFRESH_MOVE`].
#[derive(Default)]
pub(super) struct PlacedFx {
    next: u64,
    /// Instances or models changed: the candidates are found again.
    pub(super) dirty: bool,
    candidates: Vec<PlacedCandidate>,
    /// The instances (by uid) whose effect plays.
    active: HashSet<u64>,
    /// The camera when the selection was last made.
    eye: Option<Vec3>,
}

impl PlacedFx {
    /// A uid for a new placed instance; never reused.
    pub(super) fn next_uid(&mut self) -> u64 {
        self.next += 1;
        self.next
    }
}

/// The effect id of the placed instance `uid`.
pub(super) fn placed_effect_id(uid: u64) -> u64 {
    PLACED_TAG | (uid & ((1 << 56) - 1))
}

/// Whether a model has something to play on a placed reference: an
/// effect-shaded shape or a particle system.
pub(super) fn has_effect_content(shapes: &[ResidentShape], graph: Option<&EffectGraph>) -> bool {
    shapes.iter().any(|s| s.effect) || graph.is_some_and(|g| !g.systems.is_empty())
}

/// Seconds a placed effect's clock is ahead of the scene's, by instance:
/// a row of torches does not flicker in step.
fn placed_phase(uid: u64) -> f64 {
    let h = uid.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40;
    (h % 4096) as f64 / 4096.0 * 8.0
}

/// The effect state of a scene.
#[derive(Default)]
pub(super) struct EffectState {
    pub(super) placed: PlacedFx,
    /// Particles effect shaders birth over actors' skin.
    pub(super) skin: SkinFx,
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
        self.insert_effect(id, key, transform, sequence, now, false);
    }

    /// Starts the effect `id` of the (normalised) model `key`, replacing
    /// what played under the id.
    fn insert_effect(
        &mut self,
        id: u64,
        key: String,
        transform: Mat4,
        sequence: Option<&str>,
        started: f64,
        placed: bool,
    ) {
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
                started,
                stopping: false,
                materials: Vec::new(),
                sims: Vec::new(),
                built: false,
                seed: id,
                children: Vec::new(),
                placed,
            },
        );
    }

    /// Chooses which placed references play their effects: the
    /// [`MAX_PLACED_EFFECTS`] nearest within [`PLACED_EFFECT_DISTANCE`] of
    /// the camera that have effect content. Instances that left (a cell
    /// unloaded, a save loaded) and those too far stop at once. Does
    /// nothing unless instances, models or the camera changed.
    pub(super) fn refresh_placed_effects(&mut self) {
        // The debug switch draws the shapes still, from the instances.
        if self.draw_effects {
            return;
        }
        let eye = self.anim_eye;
        let moved = match (self.fx.placed.eye, eye) {
            (Some(a), Some(b)) => {
                a.distance_squared(b) > PLACED_REFRESH_MOVE * PLACED_REFRESH_MOVE
            }
            (None, None) => false,
            _ => true,
        };
        if !self.fx.placed.dirty && !moved {
            return;
        }
        if std::mem::take(&mut self.fx.placed.dirty) {
            let mut content: HashMap<&str, bool> = HashMap::new();
            let found: Vec<PlacedCandidate> = self
                .instances
                .iter()
                .filter(|p| {
                    *content.entry(p.key.as_str()).or_insert_with(|| {
                        self.resident.get(&p.key).is_some_and(|shapes| {
                            has_effect_content(
                                shapes,
                                self.effect_graphs.get(&p.key).and_then(|g| g.as_deref()),
                            )
                        })
                    })
                })
                .map(|p| PlacedCandidate {
                    uid: p.uid,
                    key: p.key.clone(),
                    transform: p.transform,
                })
                .collect();
            self.fx.placed.candidates = found;
        }
        self.fx.placed.eye = eye;
        let mut near: Vec<(f32, usize)> = Vec::new();
        for (i, c) in self.fx.placed.candidates.iter().enumerate() {
            let d = eye.map_or(0.0, |e| e.distance(c.transform.w_axis.truncate()));
            let reach = PLACED_EFFECT_DISTANCE
                + if self.fx.placed.active.contains(&c.uid) {
                    PLACED_EFFECT_SLACK
                } else {
                    0.0
                };
            if d <= reach {
                near.push((d, i));
            }
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        near.truncate(MAX_PLACED_EFFECTS);
        let wanted: HashSet<u64> = near
            .iter()
            .map(|&(_, i)| self.fx.placed.candidates[i].uid)
            .collect();
        let gone: Vec<u64> = self
            .fx
            .placed
            .active
            .iter()
            .filter(|u| !wanted.contains(u))
            .copied()
            .collect();
        for uid in gone {
            self.fx.placed.active.remove(&uid);
            self.remove_effect(placed_effect_id(uid), false);
        }
        let now = self.anim_time;
        for (_, i) in near {
            let c = &self.fx.placed.candidates[i];
            let (uid, key, transform) = (c.uid, c.key.clone(), c.transform);
            if self.fx.placed.active.contains(&uid) {
                continue;
            }
            if self.fx.effects.len() >= PLACED_EFFECT_ROOM {
                break;
            }
            self.fx.placed.active.insert(uid);
            self.insert_effect(
                placed_effect_id(uid),
                key,
                transform,
                None,
                now - placed_phase(uid),
                true,
            );
        }
    }

    /// Effects of placed references playing.
    pub fn placed_effect_count(&self) -> usize {
        self.fx.placed.active.len()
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

    /// Births the particles of an effect shader over the actor `key`'s
    /// skin as its slot `slot` (see [`crate::skin_particles`]), or
    /// (`None`) stops the births. Called every frame the shader is shown,
    /// with the birth rate then; the next [`Scene::update`] applies it.
    /// The system goes with its actor.
    pub fn set_skin_particles(&mut self, key: &str, slot: u32, p: Option<SkinParticles>) {
        self.fx.skin.set(key, slot, p);
    }

    /// The slots of skin particles playing on the actor `key`.
    pub fn skin_particles_on(&self, key: &str) -> Vec<u32> {
        self.fx.skin.slots_on(key)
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
        self.refresh_placed_effects();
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
                        let anim = (s.effect || !e.placed)
                            && graph.as_ref().is_some_and(|g| {
                                g.node_of(s.block).is_some()
                                    && (s.effect || !g.sequences.is_empty())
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
                    // The reference draws its own shapes.
                    if e.placed && !s.effect {
                        continue;
                    }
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
        self.step_skin_particles(r, dt, &mut frame);
        frame.sort(eye);
        self.fx.draws = draws;
        self.fx.particles = frame;
    }

    fn step_skin_particles(&mut self, r: &mut Renderer, dt: f32, frame: &mut ParticleFrame) {
        if self.fx.skin.is_empty() && !self.fx.skin.has_pending() {
            return;
        }
        let mut skin = std::mem::take(&mut self.fx.skin);
        let mut host = SceneSkinHost {
            scene: self,
            r,
            frame,
        };
        let ended = skin.step(dt, &mut host);
        self.fx.skin = skin;
        for (m, t) in ended {
            self.forget_bound(r, m, &t);
        }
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

/// The scene as [`SkinFx`] sees it for one step.
struct SceneSkinHost<'a> {
    scene: &'a mut Scene,
    r: &'a mut Renderer,
    frame: &'a mut ParticleFrame,
}

impl SkinHost for SceneSkinHost<'_> {
    fn has_actor(&self, key: &str) -> bool {
        self.scene.posed_index.contains_key(key)
    }

    fn bind(&mut self, material: &Material) -> Bound {
        self.scene.bind_material(self.r, material)
    }

    fn samples(&mut self, key: &str, offset: f32, rng: &mut crate::particles::Rng) -> Vec<(Vec3, Vec3)> {
        let Some(a) = self
            .scene
            .posed_index
            .get(key)
            .and_then(|&i| self.scene.posed.get(i))
        else {
            return Vec::new();
        };
        crate::skin_particles::skin_samples(
            &a.skeleton,
            &a.bones,
            &a.pose,
            &a.transform,
            offset,
            crate::skin_particles::SAMPLES_PER_FRAME,
            rng,
        )
    }

    fn draw(
        &mut self,
        sim: &ParticleSim,
        desc: &crate::particles::ParticleSystemDesc,
        material: MaterialId,
    ) {
        let eye = self.scene.anim_eye.unwrap_or(Vec3::ZERO);
        if self.frame.vertices.len() / 4 >= MAX_FRAME_PARTICLES {
            return;
        }
        let start = self.frame.indices.len() as u32;
        sim.quads(
            desc,
            Mat4::IDENTITY,
            eye,
            Vec3::Z,
            &mut self.frame.vertices,
            &mut self.frame.indices,
        );
        let end = self.frame.indices.len() as u32;
        if end > start {
            let center = sim
                .particles
                .iter()
                .map(|p| p.position)
                .sum::<Vec3>()
                / sim.particles.len().max(1) as f32;
            self.frame.draws.push(ParticleDraw {
                material,
                indices: start..end,
                center,
            });
        }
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

    /// A resident shape with nothing real behind it.
    fn shape(effect: bool) -> ResidentShape {
        ResidentShape {
            mesh: crate::batch::MeshId(0),
            material: MaterialId(0),
            local: Mat4::IDENTITY,
            blended: effect,
            no_sort: false,
            center: Vec3::ZERO,
            textures: Vec::new(),
            skin: None,
            index_count: 3,
            heavy: None,
            source: std::sync::Arc::new(Material::default()),
            name: None,
            index: 0,
            nodes: std::sync::Arc::from(Vec::new()),
            root: None,
            scabbard: false,
            block: 0,
            effect,
            local_center: Vec3::ZERO,
        }
    }

    /// A scene with a resident torch (an effect shape and a plain one)
    /// and a resident rock (a plain one), the camera at the origin.
    fn town() -> Scene {
        let mut s = scene();
        s.resident
            .insert("meshes/torch.nif".into(), vec![shape(false), shape(true)]);
        s.resident.insert("meshes/rock.nif".into(), vec![shape(false)]);
        s.set_animation_view(Some(Vec3::ZERO));
        s
    }

    fn at(model: &str, x: f32) -> crate::Instance {
        crate::Instance::new(model, Mat4::from_translation(Vec3::new(x, 0.0, 0.0)))
    }

    #[test]
    fn a_placed_torch_plays_its_effect_and_a_rock_does_not() {
        let mut s = town();
        s.add_instances([at("meshes/torch.nif", 100.0), at("meshes/rock.nif", 50.0)]);
        s.refresh_placed_effects();
        assert_eq!(s.placed_effect_count(), 1);
        assert_eq!(s.effect_count(), 1);
        let id = s.effect_ids()[0];
        assert!(s.fx.effects[&id].placed, "it draws only the effect shapes");
        assert_eq!(id >> 56, 0xB1, "tagged apart from the spell effects");
    }

    #[test]
    fn a_particle_system_alone_is_effect_content() {
        let graph = EffectGraph {
            systems: vec![(
                crate::particles::ParticleSystemDesc {
                    name: None,
                    frame: Mat4::IDENTITY,
                    world_space: true,
                    max: 8,
                    material: Material::default(),
                    emitters: Vec::new(),
                    forces: Vec::new(),
                    color: None,
                    scales: Vec::new(),
                    rotation: None,
                    cells: Vec::new(),
                    subtex: None,
                },
                0,
            )],
            ..Default::default()
        };
        assert!(has_effect_content(&[shape(false)], Some(&graph)));
        assert!(!has_effect_content(&[shape(false)], Some(&Default::default())));
        assert!(!has_effect_content(&[shape(false)], None));
        assert!(has_effect_content(&[shape(true)], None));
    }

    #[test]
    fn effects_of_unloaded_cells_go_with_them() {
        let mut s = town();
        s.add_instances([at("meshes/torch.nif", 100.0), at("meshes/torch.nif", 300.0)]);
        s.refresh_placed_effects();
        assert_eq!(s.effect_count(), 2);
        // A cell unloads: its torch (by position) is removed.
        s.retain_instances(|_, m| m.w_axis.x < 200.0);
        s.refresh_placed_effects();
        assert_eq!(s.placed_effect_count(), 1);
        assert_eq!(s.effect_count(), 1);
        assert_eq!(s.fx_garbage.len(), 1, "its materials are dropped next update");
    }

    #[test]
    fn a_save_loading_clears_the_placed_effects_and_ids_are_not_reused() {
        let mut s = town();
        s.add_instances([at("meshes/torch.nif", 100.0)]);
        s.refresh_placed_effects();
        let first = s.effect_ids();
        // Loading a save drops every instance, then places the new ones.
        s.retain_instances(|_, _| false);
        s.refresh_placed_effects();
        assert_eq!(s.effect_count(), 0);
        assert_eq!(s.placed_effect_count(), 0);
        s.add_instances([at("meshes/torch.nif", 100.0)]);
        s.refresh_placed_effects();
        assert_eq!(s.effect_count(), 1);
        assert_ne!(s.effect_ids(), first, "nothing of the old game is touched");
    }

    #[test]
    fn placed_effects_follow_the_camera_and_stop_at_the_cap() {
        let mut s = town();
        let n = MAX_PLACED_EFFECTS + 20;
        // Torches in a row, nearest first, and one beyond reach.
        let mut inst: Vec<_> = (0..n)
            .map(|i| at("meshes/torch.nif", 10.0 * (i + 1) as f32))
            .collect();
        inst.push(at("meshes/torch.nif", PLACED_EFFECT_DISTANCE + 1000.0));
        s.add_instances(inst);
        s.refresh_placed_effects();
        assert_eq!(s.placed_effect_count(), MAX_PLACED_EFFECTS);
        assert_eq!(s.effect_count(), MAX_PLACED_EFFECTS);
        // Nothing changed: nothing is chosen again (the cost is nil).
        s.fx.placed.candidates.clear();
        s.refresh_placed_effects();
        assert_eq!(s.placed_effect_count(), MAX_PLACED_EFFECTS);
        // The camera walks to the far torch: those it left behind stop,
        // and the far one plays.
        s.set_animation_view(Some(Vec3::new(PLACED_EFFECT_DISTANCE + 1000.0, 0.0, 0.0)));
        s.fx.placed.dirty = true;
        s.refresh_placed_effects();
        assert!(s.placed_effect_count() >= 1);
        let far = s
            .instances
            .iter()
            .find(|p| p.transform.w_axis.x > PLACED_EFFECT_DISTANCE)
            .unwrap()
            .uid;
        assert!(s.fx.effects.contains_key(&placed_effect_id(far)));
        assert!(s.fx.placed.active.contains(&far));
    }

    #[test]
    fn the_player_keeps_room_for_the_art_in_her_hands() {
        let mut s = town();
        for id in 0..PLACED_EFFECT_ROOM as u64 {
            s.set_effect(id, "meshes/fx.nif", Mat4::IDENTITY, None);
        }
        s.add_instances([at("meshes/torch.nif", 100.0)]);
        s.refresh_placed_effects();
        assert_eq!(s.placed_effect_count(), 0, "placed effects wait");
        s.set_effect(900_000, "meshes/fx.nif", Mat4::IDENTITY, None);
        assert_eq!(s.effect_count(), PLACED_EFFECT_ROOM + 1, "the art still starts");
    }

    #[test]
    fn a_debug_switch_that_draws_effect_shapes_still_leaves_them_to_the_instances() {
        let mut s = town();
        s.draw_effects = true;
        s.add_instances([at("meshes/torch.nif", 100.0)]);
        s.refresh_placed_effects();
        assert_eq!(s.effect_count(), 0);
    }

    #[test]
    fn placed_clocks_are_spread() {
        let phases: std::collections::HashSet<u64> =
            (1..40).map(|u| (placed_phase(u) * 1000.0) as u64).collect();
        assert!(phases.len() > 30);
        assert!((1..1000).all(|u| (0.0..8.0).contains(&placed_phase(u))));
    }
}
