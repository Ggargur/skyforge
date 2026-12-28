//! Effects drawn by the scene: models played as effects (spell art in
//! the hands, projectiles, hit art, explosions), with their sequences,
//! billboards, animated shaders and particles, and membrane shaders
//! drawn over actors (`EFSH`). See [`crate::effect_model`].
//!
//! Each effect has its own materials (their values move with its
//! sequence) and particle simulations; they live as long as the effect
//! and go with it. The effect's clock is the scene's animation clock.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use glam::{Mat4, Vec3};

use super::ResidentShape;
use super::Scene;
use crate::actor::ActorPart;

#[path = "scene_shaded.rs"]
pub(super) mod shaded;
use crate::batch::{DrawItem, MaterialId, ParticleDraw, ParticleFrame, SkinnedItem};
use crate::effect_model::EffectGraph;
use crate::gpu::Renderer;
use crate::material::Material;
use crate::particles::ParticleSim;
use crate::skin_particles::{Bound, SkinFx, SkinHost, SkinParticles};
pub use shaded::{MAX_ADDON_MODELS, MAX_ADDON_SETS, MAX_MODEL_MEMBRANES, SkinAddons};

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
/// spell effects use 0xA4..=0xA8). Those of actors' parts also have the
/// bit below it set; instance uids never reach it.
const PLACED_TAG: u64 = 0xB1 << 56;
const ACTOR_BIT: u64 = 1 << 55;
/// Marks the ids of models attached to placed instances.
const ATTACH_BIT: u64 = 1 << 54;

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
    /// Drawn in the view model pass, with its camera
    /// ([`Scene::set_view_model_effect`]).
    view_model: bool,
    /// An addon model of an effect shader ([`Scene::set_skin_addons`]):
    /// its shapes each have a material of their own that [`fade`] moves.
    ///
    /// [`fade`]: Self::fade
    faded: bool,
    /// Its opacity, 0 to 1 (when `faded`).
    fade: f32,
    /// The actor and node it hangs from ([`Scene::hang_effect`]).
    hung: Option<Hung>,
    /// A weapon's or ammunition's model on an actor: drawn whole, so its
    /// skinned shapes too, but not its scabbard or single arrow.
    whole: bool,
    /// Where it hangs now shows nothing (a left hand's weapon sheathed, a
    /// shield beside a bow).
    unseen: bool,
    /// Shapes not drawn, by node name ([`Scene::set_effect_hidden`]).
    hidden: Vec<String>,
}

impl EffectInst {
    pub(super) fn model(&self) -> &String {
        &self.model
    }
}

/// The node `node` (lowercase) of the actor `key`, where something drawn
/// is hung: its place is read after the frame's poses.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Hung {
    key: String,
    /// Empty: not drawn.
    node: String,
    /// The node instead while one of these weapons is in hand (bit `n`:
    /// [`crate::WeaponAttach::slot`] `n`).
    swap: Option<(u8, String)>,
}

impl Hung {
    fn to(key: &str, node: &str) -> Hung {
        Hung {
            key: key.to_owned(),
            node: node.to_owned(),
            swap: None,
        }
    }
}

/// The part of an actor an effect belongs to.
struct PartOf {
    key: String,
    hung: Option<Hung>,
    whole: bool,
    view_model: bool,
}

/// A membrane over an actor.
pub(super) struct MembraneInst {
    pub(super) material: MaterialId,
    pub(super) textures: Vec<String>,
    pub(super) source: Material,
}

/// A placed reference, or a part of an actor, whose model has effect
/// content.
struct PlacedCandidate {
    /// The effect's id.
    id: u64,
    key: String,
    transform: Mat4,
    /// The actor's part it is (the effect follows it).
    part: Option<std::sync::Arc<PartOf>>,
}

/// The placed references and actors' parts that play their effects. The
/// candidates are found when instances or models arrive or go, not per
/// frame; a frame costs nothing unless the camera moved
/// [`PLACED_REFRESH_MOVE`], but for moving the effects of actors.
#[derive(Default)]
pub(super) struct PlacedFx {
    next: u64,
    /// Instances or models changed: the candidates are found again.
    pub(super) dirty: bool,
    /// Actors or their models changed: the actors' candidates are.
    pub(super) actors_dirty: bool,
    candidates: Vec<PlacedCandidate>,
    actor_candidates: Vec<PlacedCandidate>,
    /// The effects playing (by id) and the actor each follows.
    active: HashMap<u64, Option<String>>,
    /// The camera when the selection was last made.
    eye: Option<Vec3>,
    /// The last selection left wanted effects unstarted for lack of room
    /// ([`PLACED_EFFECT_ROOM`]): it is made again once room frees up.
    starved: bool,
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
    PLACED_TAG | (uid & (ACTOR_BIT - 1))
}

/// The effect id of the model attached to the placed instance `uid`
/// ([`crate::AlternateTextures::attach`]).
pub(super) fn attached_effect_id(uid: u64) -> u64 {
    PLACED_TAG | ATTACH_BIT | (uid & (ATTACH_BIT - 1))
}

/// The effect id of the part `model` of the actor `key` hung as `how`
/// says: one weapon in each hand is two effects.
fn actor_effect_id(key: &str, model: &str, how: Option<&Hung>) -> u64 {
    let how = how.map_or(String::new(), |h| format!("{}{:?}", h.node, h.swap));
    let h = key
        .bytes()
        .chain([0])
        .chain(model.bytes())
        .chain(how.bytes())
        .fold(0xCBF2_9CE4_8422_2325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01B3)
        });
    PLACED_TAG | ACTOR_BIT | (h & (ACTOR_BIT - 1))
}

/// Whether a model has something to play on a placed reference: an
/// effect-shaded shape drawn whole (not skinned to an actor's bones) or a
/// particle system.
pub(super) fn has_effect_content(shapes: &[ResidentShape], graph: Option<&EffectGraph>) -> bool {
    shapes.iter().any(|s| s.effect && s.skin.is_none())
        || graph.is_some_and(|g| !g.systems.is_empty())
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
    /// What the benches play, by their effect's id, and since when
    /// ([`Scene::set_playing`]).
    pub(super) playing: HashMap<u64, (Arc<super::Playing>, f64)>,
    /// Particles effect shaders birth over actors' skin.
    pub(super) skin: SkinFx,
    pub(super) effects: HashMap<u64, EffectInst>,
    pub(super) membranes: HashMap<(String, u32), MembraneInst>,
    /// Models drawn with a membrane (weapon glows) by id.
    model_membranes: HashMap<u64, shaded::ModelMembrane>,
    /// Addon models over actors by actor key and slot.
    skin_addons: HashMap<(String, u32), shaded::AddonSet>,
    pub(super) draws: Vec<DrawItem>,
    /// Draws of the effects made for the view model pass.
    pub(super) vm_draws: Vec<DrawItem>,
    pub(super) particles: ParticleFrame,
    /// Membrane changes for the next update.
    pending: Vec<(String, u32, Option<Material>)>,
    /// The clock when effects were last stepped.
    clock: Option<f64>,
}

impl EffectState {
    /// The materials effects bound for themselves (particle systems,
    /// animated shapes, membranes) and their textures. No model shape
    /// stands for them in the residency pass.
    pub(super) fn own_materials(&self) -> impl Iterator<Item = (MaterialId, &[String])> {
        let effects = self.effects.values().flat_map(|e| {
            let shapes = e.materials.iter().flatten();
            shapes
                .map(|(m, t)| (*m, t.as_slice()))
                .chain(e.sims.iter().map(|(_, m, t)| (*m, t.as_slice())))
        });
        let membranes = self
            .membranes
            .values()
            .chain(self.model_membranes.values().filter_map(|m| m.bound()))
            .map(|m| (m.material, m.textures.as_slice()));
        effects.chain(membranes).chain(self.skin.materials())
    }
}

/// The bit of the weapon slot `slot` in a mask of them.
pub(super) fn slot_bit(slot: u8) -> u8 {
    1u8.checked_shl(slot.into()).unwrap_or(0)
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
        self.play_effect(id, model, transform, sequence, false);
    }

    /// [`set_effect`](Self::set_effect) for first person: the effect is
    /// drawn in the view model pass (its projection, over a cleared depth
    /// buffer), so art hung from the view model's hand nodes sits on the
    /// hands where they are drawn, not where the world projection would
    /// put them. `transform` is in world space, as the view model's
    /// nodes are ([`Scene::actor_node_world`]). Without a view model drawn
    /// it is drawn in the world pass.
    pub fn set_view_model_effect(
        &mut self,
        id: u64,
        model: &str,
        transform: Mat4,
        sequence: Option<&str>,
    ) {
        self.play_effect(id, model, transform, sequence, true);
    }

    fn play_effect(
        &mut self,
        id: u64,
        model: &str,
        transform: Mat4,
        sequence: Option<&str>,
        view_model: bool,
    ) {
        let now = self.anim_time;
        if let Some(e) = self.fx.effects.get_mut(&id)
            && e.model == model
        {
            e.transform = transform;
            e.stopping = false;
            e.view_model = view_model;
            e.hung = None;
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
            e.view_model = view_model;
            e.hung = None;
            return;
        }
        if !may_spawn(self.fx.effects.len(), self.fx.effects.contains_key(&id)) {
            return;
        }
        self.insert_effect(id, key, transform, sequence, now, false);
        if let Some(e) = self.fx.effects.get_mut(&id) {
            e.view_model = view_model;
        }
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
        self.residency_due = true;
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
                view_model: false,
                faded: false,
                hung: None,
                whole: false,
                unseen: false,
                fade: 1.0,
                hidden: Vec::new(),
            },
        );
    }

    /// Leaves out the shapes of the effect `id` named in `names` (nodes of
    /// its model, case as written); an empty list draws all again.
    pub fn set_effect_hidden(&mut self, id: u64, names: &[String]) {
        if let Some(e) = self.fx.effects.get_mut(&id)
            && e.hidden != names
        {
            e.hidden = names.to_vec();
        }
    }

    /// Chooses which placed references and actors' parts play their
    /// effects: the [`MAX_PLACED_EFFECTS`] nearest within
    /// [`PLACED_EFFECT_DISTANCE`] of the camera that have effect content.
    /// Those that left (a cell unloaded, a save loaded) and those too far
    /// stop at once. Nothing is chosen again unless instances, models or
    /// the camera changed; each frame the effects of actors follow them.
    pub(super) fn refresh_placed_effects(&mut self) {
        // The debug switch draws the shapes still, from the instances.
        if self.draw_effects {
            return;
        }
        self.follow_actor_effects();
        let eye = self.anim_eye;
        let moved = match (self.fx.placed.eye, eye) {
            (Some(a), Some(b)) => a.distance_squared(b) > PLACED_REFRESH_MOVE * PLACED_REFRESH_MOVE,
            (None, None) => false,
            _ => true,
        };
        let (dirty, actors_dirty) = (self.fx.placed.dirty, self.fx.placed.actors_dirty);
        let room_freed = self.fx.placed.starved && self.fx.effects.len() < PLACED_EFFECT_ROOM;
        if !dirty && !actors_dirty && !moved && !room_freed {
            return;
        }
        self.fx.placed.starved = false;
        if std::mem::take(&mut self.fx.placed.dirty) {
            self.fx.placed.candidates = self.find_instance_candidates();
            // Those of instances that are gone go with them.
            self.fx.playing = (self.instances.iter())
                .filter_map(|p| Some((placed_effect_id(p.uid), p.playing.clone()?)))
                .collect();
        }
        if std::mem::take(&mut self.fx.placed.actors_dirty) {
            self.fx.placed.actor_candidates = self.find_actor_candidates();
        }
        self.fx.placed.eye = eye;
        let mut near: Vec<(f32, usize)> = Vec::new();
        for (i, c) in self
            .fx
            .placed
            .candidates
            .iter()
            .chain(&self.fx.placed.actor_candidates)
            .enumerate()
        {
            let d = eye.map_or(0.0, |e| e.distance(self.stands(c).w_axis.truncate()));
            let reach = PLACED_EFFECT_DISTANCE
                + if self.fx.placed.active.contains_key(&c.id) {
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
        let wanted: HashSet<u64> = near.iter().map(|&(_, i)| self.candidate(i).id).collect();
        let gone: Vec<u64> = self
            .fx
            .placed
            .active
            .keys()
            .filter(|id| !wanted.contains(id))
            .copied()
            .collect();
        for id in gone {
            self.fx.placed.active.remove(&id);
            self.remove_effect(id, false);
        }
        let now = self.anim_time;
        for (_, i) in near {
            let c = self.candidate(i);
            let (id, key, transform, part) = (c.id, c.key.clone(), self.stands(c), c.part.clone());
            if self.fx.placed.active.contains_key(&id) {
                continue;
            }
            if self.fx.effects.len() >= PLACED_EFFECT_ROOM {
                self.fx.placed.starved = true;
                break;
            }
            let actor = part.as_ref().map(|p| p.key.clone());
            self.fx.placed.active.insert(id, actor);
            self.insert_effect(id, key, transform, None, now - placed_phase(id), true);
            if let (Some(p), Some(e)) = (part, self.fx.effects.get_mut(&id)) {
                e.hung = p.hung.clone();
                e.view_model = p.view_model;
                e.whole = p.whole;
                // Its own materials: an actor drawn see-through fades it.
                e.faded = true;
            }
        }
    }

    /// Where the candidate is now: a part is where its actor was last
    /// posed, however far it has walked since the candidates were found.
    fn stands(&self, c: &PlacedCandidate) -> Mat4 {
        let posed = c.part.as_ref().and_then(|p| {
            let i = *self.posed_index.get(&p.key)?;
            self.posed.get(i)
        });
        posed.map_or(c.transform, |a| a.transform)
    }

    /// Moves the effects of actors' parts with their actors; one whose
    /// actor is no longer drawn is let go at once.
    fn follow_actor_effects(&mut self) {
        let mut gone = Vec::new();
        for (&id, actor) in &self.fx.placed.active {
            let Some(key) = actor else {
                continue;
            };
            let at = self
                .posed_index
                .get(key)
                .and_then(|&i| self.posed.get(i))
                .map(|a| a.transform);
            match (at, self.fx.effects.get_mut(&id)) {
                (Some(t), Some(e)) => e.transform = t,
                _ => gone.push(id),
            }
        }
        for id in gone {
            self.fx.placed.active.remove(&id);
            self.remove_effect(id, false);
            self.fx.placed.actors_dirty = true;
        }
    }

    /// The `i`th candidate (instances first, then actors' parts).
    fn candidate(&self, i: usize) -> &PlacedCandidate {
        let p = &self.fx.placed;
        match p.candidates.get(i) {
            Some(c) => c,
            None => &p.actor_candidates[i - p.candidates.len()],
        }
    }

    /// Whether the resident model `key` has effect content.
    fn has_content(&self, key: &str) -> bool {
        self.resident.get(key).is_some_and(|shapes| {
            has_effect_content(
                shapes,
                self.effect_graphs.get(key).and_then(|g| g.as_deref()),
            )
        })
    }

    /// The placed instances whose resident models have effect content, and
    /// the models attached to instances that have some.
    fn find_instance_candidates(&self) -> Vec<PlacedCandidate> {
        // Many instances share a model: ask once of each.
        let mut content: HashMap<&str, bool> = HashMap::new();
        let mut found = Vec::new();
        for p in &self.instances {
            if *content
                .entry(p.key.as_str())
                .or_insert_with(|| self.has_content(&p.key))
            {
                found.push(PlacedCandidate {
                    id: placed_effect_id(p.uid),
                    key: p.key.clone(),
                    transform: p.transform,
                    part: None,
                });
            }
            // What is attached to an instance (enchantment art on a weapon
            // on the ground) plays at it.
            if let Some(key) = p.attach.as_deref()
                && *content.entry(key).or_insert_with(|| self.has_content(key))
            {
                found.push(PlacedCandidate {
                    id: attached_effect_id(p.uid),
                    key: key.to_owned(),
                    transform: p.transform,
                    part: None,
                });
            }
        }
        found
    }

    /// The parts of the drawn actors whose resident models have effect
    /// content, at their actors: what each wears, holds and carries.
    fn find_actor_candidates(&self) -> Vec<PlacedCandidate> {
        let mut found = Vec::new();
        for (key, _, recipe) in &self.actors {
            // Not yet drawn: it is looked at again when it is.
            let Some(at) = self
                .posed_index
                .get(key)
                .and_then(|&i| self.posed.get(i))
                .map(|a| a.transform)
            else {
                continue;
            };
            for part in &recipe.parts {
                let whole = part.attach.is_some() || part.ammo.is_some();
                let content = if whole {
                    self.has_own_content(&part.model)
                } else {
                    self.has_content(&part.model)
                };
                if !content {
                    continue;
                }
                let hung = self.part_hung(key, part, recipe.view_model);
                found.push(PlacedCandidate {
                    id: actor_effect_id(key, &part.model, hung.as_ref()),
                    key: part.model.clone(),
                    transform: at,
                    part: Some(std::sync::Arc::new(PartOf {
                        key: key.clone(),
                        hung,
                        whole,
                        view_model: recipe.view_model,
                    })),
                });
            }
        }
        found
    }

    /// [`has_content`](Self::has_content) of a model drawn whole: its
    /// skinned shapes count, its scabbard and single arrow do not.
    fn has_own_content(&self, key: &str) -> bool {
        let shapes = self.resident.get(key);
        let graph = self.effect_graphs.get(key).and_then(|g| g.as_deref());
        shapes.is_some_and(|s| s.iter().any(|s| s.effect && !s.scabbard && !s.arrow))
            || graph.is_some_and(|g| !g.systems.is_empty())
    }

    /// Where the effect of `part` of the actor `key` hangs, as the model's
    /// other shapes do (`rebuild_actors`); None stays at the actor.
    fn part_hung(&self, key: &str, part: &ActorPart, view_model: bool) -> Option<Hung> {
        if let Some(a) = &part.attach {
            let mut hung = Hung::to(key, &a.sheathed);
            hung.swap = Some((slot_bit(a.slot), a.drawn.clone()));
            return Some(hung);
        }
        if part.ammo.is_some() {
            // The first person's back is behind its eye.
            return Some(Hung::to(key, if view_model { "" } else { "quiver" }));
        }
        let shape = self.resident.get(&part.model).and_then(|s| s.first());
        let mut hung = Hung::to(key, shape.and_then(|s| s.hangs_from.as_deref())?);
        hung.swap = (part.stowed_for != 0).then(|| (part.stowed_for, String::new()));
        Some(hung)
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
                    // What dies out stays where it was, as its
                    // particles do.
                    e.stopping = true;
                    e.hung = None;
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

    /// Hangs the effect `id` from the node `node` of the actor `key`:
    /// every [`Scene::update`] from now on places it there, as that
    /// update poses the actor, so it is never a frame behind. Asked after
    /// each [`Scene::set_effect`], which lets go.
    pub fn hang_effect(&mut self, id: u64, key: &str, node: &str) {
        if let Some(e) = self.fx.effects.get_mut(&id) {
            e.hung = Some(Hung::to(key, node));
        }
    }

    /// Places what hangs from actors' nodes where they are now. Without
    /// the actor or the node it stays where it was put.
    fn place_hung(&mut self) {
        let mut effects = std::mem::take(&mut self.fx.effects);
        for e in effects.values_mut() {
            let Some(h) = &e.hung else {
                e.unseen = false;
                continue;
            };
            if e.placed {
                e.fade = self.alphas.of.get(&h.key).copied().unwrap_or(1.0);
            }
            let held = self.weapons_drawn.get(&h.key);
            let node = match &h.swap {
                Some((slots, to)) if held.is_some_and(|&s| slots & slot_bit(s) != 0) => to,
                _ => &h.node,
            };
            e.unseen = node.is_empty() || e.fade <= 0.0;
            if let Some(m) = self.actor_node_world(&h.key, node) {
                e.transform = m;
            }
        }
        self.fx.effects = effects;
        let mut membranes = std::mem::take(&mut self.fx.model_membranes);
        for m in membranes.values_mut() {
            m.follow(|h| self.actor_node_world(&h.key, &h.node));
        }
        self.fx.model_membranes = membranes;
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
        self.place_hung();
        self.place_skin_addons();
        let now = self.anim_time;
        let dt = self.fx.clock.map_or(0.0, |c| (now - c).max(0.0)) as f32;
        self.fx.clock = Some(now);
        let eye = self.anim_eye.unwrap_or(Vec3::ZERO);
        let mut draws = Vec::new();
        let mut vm_draws = Vec::new();
        let mut frame = ParticleFrame::default();
        let ids: Vec<u64> = self.fx.effects.keys().copied().collect();
        let mut finished = Vec::new();
        let mut spawn: Vec<(u64, String, Mat4)> = Vec::new();
        let mut stop: Vec<u64> = Vec::new();
        for id in ids {
            let Some(mut e) = self.fx.effects.remove(&id) else {
                continue;
            };
            // Taken out for the step and put back, not copied: a copy of
            // the shapes each frame for each effect cost the frame.
            let resident = self.resident.remove_entry(&e.model);
            let Some((model, shapes)) = resident else {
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
                        // An addon model's shapes all take their own, to fade.
                        let anim = (s.effect || !e.placed)
                            && (e.faded
                                || graph.as_ref().is_some_and(|g| {
                                    g.node_of(s.block).is_some()
                                        && (s.effect || !g.sequences.is_empty())
                                }));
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
            // A placed reference rests as its behavior graph starts; what
            // hangs from one, or from an actor, is art with no graph of
            // the reference's.
            let rests = e.placed && id & (ACTOR_BIT | ATTACH_BIT) == 0;
            let pose = graph.as_ref().map(|g| {
                if let Some((playing, since)) = self.fx.playing.get(&id) {
                    let named = playing.sequences.iter().enumerate();
                    let named: Vec<(usize, f64)> = named
                        .filter_map(|(i, n)| {
                            Some((g.sequence(n)?, playing.seconds(i, now - since)))
                        })
                        .collect();
                    return g.pose_each(&named, e.transform, eye);
                }
                if rests && let Some((seqs, at)) = g.at_rest(t) {
                    return g.pose_all(seqs, at, e.transform, eye);
                }
                let asked = e.sequence.as_ref().and_then(|n| g.sequence(n));
                g.pose(asked.or_else(|| g.default_sequence()), t, e.transform, eye)
            });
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
            if !e.stopping && !e.unseen {
                for (i, s) in shapes.iter().enumerate() {
                    // The reference draws its own shapes.
                    let skinned = s.skin.is_some();
                    if e.placed && (!s.effect || (skinned && !e.whole)) {
                        continue;
                    }
                    if e.whole && (s.scabbard || s.arrow) {
                        continue;
                    }
                    let own = e.materials.get(i).and_then(|m| m.as_ref());
                    // A skinned weapon is at rest, as its other shapes are.
                    let node = graph.as_ref().and_then(|g| g.node_of(s.block));
                    let node = node.filter(|_| !(e.whole && skinned));
                    if let (Some(g), Some(n)) = (&graph, node)
                        && g.nodes[n]
                            .name
                            .as_ref()
                            .is_some_and(|n| e.hidden.contains(n))
                    {
                        continue;
                    }
                    let fade = e.fade_of();
                    let (transform, material) = match (&graph, &pose, node, own) {
                        (Some(g), Some(p), Some(n), Some((mat, _))) => {
                            let m = g.material(p, n, &s.source, t);
                            r.update_material(*mat, &shaded::faded(m, fade));
                            (p.world[n], *mat)
                        }
                        (_, Some(p), Some(n), None) => (p.world[n], s.material),
                        // A faded model without animation: its own material
                        // at the model's transform.
                        (_, _, _, Some((mat, _))) => {
                            r.update_material(*mat, &shaded::faded((*s.source).clone(), fade));
                            (e.transform * s.local, *mat)
                        }
                        _ => (e.transform * s.local, s.material),
                    };
                    // A node scaled to nothing is not there.
                    if transform.x_axis.truncate().length_squared() < 1e-8 {
                        continue;
                    }
                    if !draws_in_effect(&s.source) {
                        continue;
                    }
                    let list = if e.view_model {
                        &mut vm_draws
                    } else {
                        &mut draws
                    };
                    list.push(DrawItem {
                        mesh: s.mesh,
                        material,
                        transform,
                        blended: s.blended || fade < 0.999,
                        center: transform.transform_point3(s.local_center),
                        no_sort: s.no_sort,
                        emittance: None,
                        water: None,
                    });
                }
            }
            if let (Some(g), Some(p)) = (&graph, &pose) {
                for (i, (sim, mat, textures)) in e.sims.iter_mut().enumerate() {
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
                    if e.unseen
                        || frame.vertices.len() / 4 >= MAX_FRAME_PARTICLES
                        || self.textures_to_come(r, *mat, textures)
                    {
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
                        let draw = ParticleDraw {
                            material: *mat,
                            indices: start..end,
                            center: p.world[*node].w_axis.truncate(),
                        };
                        if e.view_model {
                            frame.view_model_draws.push(draw);
                        } else {
                            frame.draws.push(draw);
                        }
                    }
                }
            }
            let done = e.stopping && e.sims.iter().all(|(s, _, _)| s.particles.is_empty());
            if e.stopping {
                stop.extend(e.children.iter().copied());
            }
            self.resident.insert(model, shapes);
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
        self.step_model_membranes(r, &mut draws, &mut vm_draws);
        frame.sort(eye);
        self.fx.draws = draws;
        self.fx.vm_draws = vm_draws;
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

    fn samples(
        &mut self,
        key: &str,
        offset: f32,
        rng: &mut crate::particles::Rng,
    ) -> Vec<(Vec3, Vec3)> {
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
        textures: &[String],
    ) {
        let eye = self.scene.anim_eye.unwrap_or(Vec3::ZERO);
        if self.frame.vertices.len() / 4 >= MAX_FRAME_PARTICLES
            || self.scene.textures_to_come(self.r, material, textures)
        {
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
            let center = sim.particles.iter().map(|p| p.position).sum::<Vec3>()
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
            body: None,
            index_count: 3,
            heavy: None,
            source: std::sync::Arc::new(Material::default()),
            name: None,
            index: 0,
            nodes: std::sync::Arc::from(Vec::new()),
            hangs_from: None,
            scabbard: false,
            arrow: false,
            block: 0,
            effect,
            local_center: Vec3::ZERO,
            bounds: None,
            bone_boxes: None,
        }
    }

    /// A scene with a resident torch (an effect shape and a plain one)
    /// and a resident rock (a plain one), the camera at the origin.
    fn town() -> Scene {
        let mut s = scene();
        s.resident
            .insert("meshes/torch.nif".into(), vec![shape(false), shape(true)]);
        s.resident
            .insert("meshes/rock.nif".into(), vec![shape(false)]);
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

    fn with_art(model: &str, x: f32, art: &str) -> crate::Instance {
        let mut i = at(model, x);
        i.alternate = Some(std::sync::Arc::new(crate::AlternateTextures {
            attach: Some(std::sync::Arc::from(art)),
            ..Default::default()
        }));
        i
    }

    #[test]
    fn a_weapon_on_the_ground_plays_the_art_attached_to_it_until_it_goes() {
        let mut s = town();
        s.resident
            .insert("meshes/sword.nif".into(), vec![shape(false)]);
        // The art object's model is effect content.
        s.resident
            .insert("meshes/effects/enchantart.nif".into(), vec![shape(true)]);
        s.add_instances([
            with_art("meshes/sword.nif", 100.0, "Meshes\\Effects\\EnchantArt.nif"),
            at("meshes/sword.nif", 200.0),
        ]);
        s.refresh_placed_effects();
        assert_eq!(s.placed_effect_count(), 1, "only the enchanted sword");
        let id = s.effect_ids()[0];
        assert_eq!(s.fx.effects[&id].model, "meshes/effects/enchantart.nif");
        assert_eq!(s.fx.effects[&id].transform.w_axis.x, 100.0);
        // The weapon is picked up: its art goes with it.
        s.retain_instances(|_, m| m.w_axis.x > 150.0);
        s.refresh_placed_effects();
        assert_eq!(s.placed_effect_count(), 0);
        assert_eq!(s.effect_count(), 0);
    }

    #[test]
    fn attached_art_without_effect_content_plays_nothing() {
        let mut s = town();
        s.resident
            .insert("meshes/sword.nif".into(), vec![shape(false)]);
        s.resident
            .insert("meshes/plain.nif".into(), vec![shape(false)]);
        s.add_instances([with_art("meshes/sword.nif", 100.0, "meshes/plain.nif")]);
        s.refresh_placed_effects();
        assert_eq!(s.effect_count(), 0);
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
        assert!(!has_effect_content(
            &[shape(false)],
            Some(&Default::default())
        ));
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
        assert_eq!(
            s.fx_garbage.len(),
            1,
            "its materials are dropped next update"
        );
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
        assert!(s.fx.placed.active.contains_key(&placed_effect_id(far)));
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
        assert_eq!(
            s.effect_count(),
            PLACED_EFFECT_ROOM + 1,
            "the art still starts"
        );
    }

    #[test]
    fn placed_effects_that_waited_for_room_start_once_there_is_some() {
        let mut s = town();
        for id in 0..PLACED_EFFECT_ROOM as u64 {
            s.set_effect(id, "meshes/fx.nif", Mat4::IDENTITY, None);
        }
        s.add_instances([at("meshes/torch.nif", 100.0)]);
        s.refresh_placed_effects();
        assert_eq!(s.placed_effect_count(), 0);
        // Nothing moved and nothing is dirty, but the art ended.
        s.remove_effect(0, false);
        s.refresh_placed_effects();
        assert_eq!(s.placed_effect_count(), 1, "the torch starts in the room");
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

    /// Draws an actor `key` at x = `x` with the part model `model`.
    /// The one effect of the parts of the actor `key`.
    fn effect_of<'a>(s: &'a Scene, key: &str) -> &'a EffectInst {
        let mut of = s.fx.placed.active.iter();
        let (id, _) = of.find(|(_, a)| a.as_deref() == Some(key)).unwrap();
        &s.fx.effects[id]
    }

    fn actor_at(s: &mut Scene, key: &str, model: &str, x: f32) {
        use crate::actor::{ActorPart, ActorRecipe};
        let at = Mat4::from_translation(Vec3::new(x, 0.0, 0.0));
        s.actors.push((
            key.to_owned(),
            at,
            std::sync::Arc::new(ActorRecipe {
                parts: vec![ActorPart {
                    model: model.to_owned(),
                    ..Default::default()
                }],
                ..Default::default()
            }),
        ));
        s.posed_index.insert(key.to_owned(), s.posed.len());
        s.posed.push(super::super::PosedActor {
            key: key.to_owned(),
            skinned: 0..0,
            statics: 0..0,
            transform: at,
            skeleton: std::sync::Arc::new(Default::default()),
            rig: None,
            project: None,
            clips: HashMap::new(),
            bones: Vec::new(),
            position: Vec3::new(x, 0.0, 0.0),
            range: 0..0,
            head_bones: Vec::new(),
            dead: false,
            pose: Vec::new(),
        });
        s.fx.placed.actors_dirty = true;
    }

    /// What hangs from an actor's node is where the actor was last posed,
    /// not where it was when asked.
    #[test]
    fn hung_effects_and_membranes_are_placed_where_the_node_is_now() {
        let at = |x: f32| Mat4::from_translation(Vec3::new(x, 0.0, 0.0));
        let mut s = town();
        actor_at(&mut s, "actors/a", "meshes/a.nif", 100.0);
        let mut skeleton = crate::skin::Skeleton::default();
        skeleton.index.insert("weapon".into(), 0);
        s.posed[0].skeleton = std::sync::Arc::new(skeleton);
        s.posed[0].pose = vec![at(5.0)];
        let ask = |s: &mut Scene| {
            s.set_effect(1, "meshes/fx.nif", at(105.0), None);
            s.set_model_membrane(2, "meshes/w.nif", at(105.0), false, Default::default());
        };
        let places = |s: &Scene| {
            let m = s.model_membrane_transform(2).expect("membrane");
            [s.fx.effects[&1].transform.w_axis.x, m.w_axis.x]
        };
        ask(&mut s);
        s.hang_effect(1, "actors/a", "weapon");
        s.hang_model_membrane(2, "actors/a", "weapon");
        // The actor is posed elsewhere after the ask.
        s.posed[0].transform = at(160.0);
        s.place_hung();
        assert_eq!(places(&s), [165.0; 2]);
        // Asked again without hanging: where it is put.
        ask(&mut s);
        s.place_hung();
        assert_eq!(places(&s), [105.0; 2]);
        // An actor or a node that is not there leaves it where it was put.
        s.hang_effect(1, "actors/gone", "weapon");
        s.hang_model_membrane(2, "actors/a", "nowhere");
        s.place_hung();
        assert_eq!(places(&s), [105.0; 2]);
        // Dying out, it no longer follows.
        s.hang_effect(1, "actors/a", "weapon");
        s.remove_effect(1, true);
        s.place_hung();
        assert_eq!(s.fx.effects[&1].transform.w_axis.x, 105.0);
    }

    /// A shield's glow is on the arm with the shield, and the first person
    /// one's in the view model's pass.
    #[test]
    fn a_worn_glow_hangs_from_the_node_its_model_names() {
        let at = |x: f32| Mat4::from_translation(Vec3::new(x, 0.0, 0.0));
        let mut s = town();
        let mut glow = shape(true);
        glow.hangs_from = Some("shield".into());
        s.resident.insert("meshes/shield.nif".into(), vec![glow]);
        // The last one's skeleton has no such node.
        let keys = ["actors/a", "actors/view", "actors/armless"];
        for key in keys {
            actor_at(&mut s, key, "meshes/shield.nif", 100.0);
        }
        std::sync::Arc::make_mut(&mut s.actors[1].2).view_model = true;
        let mut skeleton = crate::skin::Skeleton::default();
        skeleton.index.insert("shield".into(), 0);
        let skeleton = std::sync::Arc::new(skeleton);
        for a in &mut s.posed[..2] {
            (a.skeleton, a.pose) = (skeleton.clone(), vec![at(5.0)]);
        }
        for x in [100.0, 160.0] {
            s.posed.iter_mut().for_each(|a| a.transform = at(x));
            s.refresh_placed_effects();
            s.place_hung();
            let glows = keys.map(|key| {
                let e = effect_of(&s, key);
                (e.transform.w_axis.x - x, e.view_model)
            });
            assert_eq!(glows, [(5.0, false), (5.0, true), (0.0, false)]);
        }
    }

    #[test]
    fn a_creature_glow_follows_its_actor_and_goes_with_it() {
        let mut s = town();
        s.resident
            .insert("meshes/glow.nif".into(), vec![shape(true)]);
        actor_at(&mut s, "actors/wisp", "meshes/glow.nif", 100.0);
        s.refresh_placed_effects();
        assert_eq!(s.effect_count(), 1);
        let id = s.effect_ids()[0];
        assert_eq!(s.fx.effects[&id].transform.w_axis.x, 100.0);
        // The actor moves: the glow with it, with no new selection.
        s.posed[0].transform = Mat4::from_translation(Vec3::new(160.0, 0.0, 0.0));
        s.refresh_placed_effects();
        assert_eq!(s.fx.effects[&id].transform.w_axis.x, 160.0);
        assert_eq!(s.effect_count(), 1);
        // The actor leaves (killed and removed, its cell unloaded).
        s.retain_instances(|_, _| false);
        s.posed.clear();
        s.posed_index.clear();
        s.refresh_placed_effects();
        assert_eq!(s.effect_count(), 0);
        assert_eq!(s.placed_effect_count(), 0);
    }

    #[test]
    fn a_glow_skinned_to_the_bones_is_not_effect_content_and_actor_parts_without_one_play_nothing()
    {
        let mut skinned = shape(true);
        skinned.skin = Some(std::sync::Arc::new(Default::default()));
        assert!(!has_effect_content(&[skinned], None));
        let mut s = town();
        actor_at(&mut s, "actors/bandit", "meshes/rock.nif", 100.0);
        s.refresh_placed_effects();
        assert_eq!(s.effect_count(), 0);
        // Two actors with one model get one effect each.
        s.resident
            .insert("meshes/glow.nif".into(), vec![shape(true)]);
        actor_at(&mut s, "actors/a", "meshes/glow.nif", 10.0);
        actor_at(&mut s, "actors/b", "meshes/glow.nif", 20.0);
        s.refresh_placed_effects();
        assert_eq!(s.effect_count(), 2);
        assert_ne!(
            actor_effect_id("actors/a", "meshes/glow.nif", None),
            actor_effect_id("actors/b", "meshes/glow.nif", None)
        );
        assert_ne!(actor_effect_id("a", "b", None) & ACTOR_BIT, 0);
        assert_eq!(placed_effect_id(u64::MAX) & ACTOR_BIT, 0);
    }

    /// An actor `key` with the nodes of a weapon's two places and an arm,
    /// wearing `parts`, posed with them at 1, 2 and 3.
    fn armed(s: &mut Scene, key: &str, parts: Vec<ActorPart>) {
        actor_at(s, key, "meshes/rock.nif", 100.0);
        rearm(s, key, parts);
        let nodes = ["weaponsword", "weapon", "shield"];
        let mut skeleton = crate::skin::Skeleton::default();
        let mut pose = Vec::new();
        for (i, n) in nodes.iter().enumerate() {
            skeleton.index.insert((*n).into(), i);
            pose.push(Mat4::from_translation(Vec3::X * (i + 1) as f32));
        }
        let a = s.posed.last_mut().unwrap();
        (a.skeleton, a.pose) = (std::sync::Arc::new(skeleton), pose);
    }

    fn rearm(s: &mut Scene, key: &str, parts: Vec<ActorPart>) {
        let a = s.actors.iter_mut().find(|a| a.0 == key).unwrap();
        std::sync::Arc::make_mut(&mut a.2).parts = parts;
        s.fx.placed.actors_dirty = true;
    }

    fn sword(attach: Option<crate::WeaponAttach>) -> ActorPart {
        ActorPart {
            model: "meshes/sword.nif".into(),
            attach,
            ..Default::default()
        }
    }

    /// Where each effect of actors' parts is drawn, from the actor; None
    /// for one not drawn.
    fn worn_at(s: &mut Scene) -> Vec<Option<f32>> {
        s.refresh_placed_effects();
        s.place_hung();
        let at = |e: &EffectInst| (!e.unseen).then(|| e.transform.w_axis.x - 100.0);
        let mut found: Vec<_> = s.fx.effects.values().map(at).collect();
        found.sort_by_key(|x| x.map(|x| x as i32));
        found
    }

    /// A blade whose only shape is an effect (skinned, as the draugr bow's)
    /// glows where the weapon is: sheathed, in either hand, and not once
    /// it is taken off.
    #[test]
    fn a_weapons_glow_is_where_the_weapon_is() {
        use crate::WeaponAttach;
        let mut s = town();
        let mut blade = shape(true);
        blade.skin = Some(std::sync::Arc::new(Default::default()));
        s.resident.insert("meshes/sword.nif".into(), vec![blade]);
        let right = sword(WeaponAttach::for_animation_type(1));
        let left = sword(WeaponAttach::left_hand(1));
        armed(&mut s, "actors/a", vec![right.clone(), left]);
        // The left hand's is not shown sheathed.
        assert_eq!(worn_at(&mut s), [None, Some(1.0)]);
        s.set_actor_weapon_drawn("actors/a", Some(0));
        assert_eq!(worn_at(&mut s), [Some(2.0), Some(3.0)]);
        s.set_actor_weapon_drawn("actors/a", None);
        assert_eq!(worn_at(&mut s), [None, Some(1.0)]);
        rearm(&mut s, "actors/a", vec![right]);
        assert_eq!(worn_at(&mut s), [Some(1.0)]);
        rearm(&mut s, "actors/a", Vec::new());
        assert_eq!(worn_at(&mut s), []);
        // Put on again.
        rearm(
            &mut s,
            "actors/a",
            vec![sword(WeaponAttach::for_animation_type(1))],
        );
        assert_eq!(worn_at(&mut s), [Some(1.0)]);
    }

    /// A shield makes way for a weapon of both hands, its glow with it.
    #[test]
    fn a_stowed_shields_glow_goes_with_the_shield() {
        let mut s = town();
        let mut glow = shape(true);
        glow.hangs_from = Some("shield".into());
        s.resident.insert("meshes/sword.nif".into(), vec![glow]);
        let mut shield = sword(None);
        shield.stowed_for = 0b10;
        armed(&mut s, "actors/a", vec![shield]);
        for (held, at) in [(None, Some(3.0)), (Some(0), Some(3.0)), (Some(1), None)] {
            s.set_actor_weapon_drawn("actors/a", held);
            assert_eq!(worn_at(&mut s), [at], "{held:?}");
        }
    }

    /// An actor drawn see-through fades what glows on it.
    #[test]
    fn a_glow_fades_with_its_actor() {
        let mut s = town();
        s.resident
            .insert("meshes/sword.nif".into(), vec![shape(true)]);
        armed(&mut s, "actors/a", vec![sword(None)]);
        s.resident.get_mut("meshes/sword.nif").unwrap()[0].hangs_from = Some("shield".into());
        for (alpha, seen) in [(0.25, true), (0.0, false), (1.0, true)] {
            s.set_actor_alphas(&[("actors/a".into(), alpha)]);
            assert_eq!(worn_at(&mut s).iter().flatten().count(), usize::from(seen));
            assert_eq!(effect_of(&s, "actors/a").fade_of(), alpha);
        }
    }

    /// A quiver's glow is on the back; the first person's is behind its
    /// eye.
    #[test]
    fn a_quivers_glow_is_on_the_back_and_not_in_first_person() {
        let mut s = town();
        let arrows = ActorPart {
            ammo: Some(crate::Ammunition::QuiverOnly),
            ..sword(None)
        };
        s.resident
            .insert("meshes/sword.nif".into(), vec![shape(true)]);
        armed(&mut s, "actors/a", vec![arrows.clone()]);
        armed(&mut s, "actors/view", vec![arrows]);
        std::sync::Arc::make_mut(&mut s.actors[1].2).view_model = true;
        for a in &mut s.posed {
            let skeleton = std::sync::Arc::make_mut(&mut a.skeleton);
            skeleton.index.insert("quiver".into(), 1);
        }
        assert_eq!(worn_at(&mut s), [None, Some(2.0)]);
    }

    /// A worn glow goes on however far its wearer and the camera walk.
    #[test]
    fn a_worn_glow_goes_on_when_its_wearer_walks_far() {
        let mut s = town();
        s.resident
            .insert("meshes/glow.nif".into(), vec![shape(true)]);
        actor_at(&mut s, "actors/a", "meshes/glow.nif", 0.0);
        for step in 0..=10 {
            let at = Vec3::X * 500.0 * step as f32;
            s.posed[0].transform = Mat4::from_translation(at);
            s.anim_eye = Some(at);
            s.refresh_placed_effects();
            assert_eq!(s.effect_count(), 1, "at {at}");
        }
    }
}
