//! The spell effects drawn in play: the casting art on the hands of
//! those charging or holding a spell (and the stream of a flame or beam
//! held), the missiles of spells in flight, the explosions where they go
//! off, and on whom a spell reaches its hit art and the membrane of its
//! hit shader ([`crate::spell_art`]). The scene plays the models
//! ([`SceneSink::set_effect`]): their sequences, billboards and
//! particles.
//!
//! The casting art is drawn while a spell is charged (its `mCharge`
//! sequence), charged (`mReady`) or kept up (`mCastCon`), not while it
//! is only equipped (vanilla's `mIdle`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};
use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_runtime::magic::{HAND_LEFT, HAND_RIGHT, MagicItem};
use sky_world::World;

use crate::adapt::actor_key;
use crate::combat::Combat;
use crate::player_body::{PLAYER_KEY, VIEW_MODEL_KEY};
use crate::hit_effects::decal_transform;
use crate::impacts::texture_decal;
use crate::sink::SceneSink;
use crate::spell_art::{self, SpellArt};
use sky_records::shout::rfct_flags;

/// Effect keys: a tag in the top byte, the rest hashed from what it is.
const TAG_HAND: u64 = 0xA4;
const TAG_STREAM: u64 = 0xA6;
const TAG_HIT: u64 = 0xA7;
const TAG_EXPLOSION: u64 = 0xA8;
const TAG_SCRIPT: u64 = 0xAB;
const TAG_HAZARD: u64 = 0xAC;
const TAG_RUNE: u64 = 0xAD;
const TAG_CIRCLE: u64 = 0xAE;

/// The effect key of `tag` for `a` and `b`.
pub(crate) fn fx_key(tag: u64, a: u64, b: u64) -> u64 {
    let h = a.wrapping_mul(0x9E37_79B9_7F4A_7C15).rotate_left(29)
        ^ b.wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    (tag << 56) | (h & ((1 << 56) - 1))
}

/// Seconds an explosion's model plays before it is let go (its
/// particles die out after). TODO(unverified): the original ends an
/// explosion when its model's sequence does.
pub const EXPLOSION_SECONDS: f32 = 3.0;
/// Seconds a hit shown keeps on after its spell last reached: a stream
/// reaches every frame.
pub const STREAM_HIT_LINGER: f32 = 0.5;
/// Seconds at least a hit of a spell without a duration shows.
pub const HIT_SECONDS: f32 = 2.0;
/// Hits shown at most at once.
const MAX_SHOWN: usize = 64;
/// Explosions at most at once.
const MAX_EXPLOSIONS: usize = 32;

/// `PROJ` types drawn from the hand while held: beam, flame, barrier
/// (a ward's disc).
const PROJ_STREAM: u16 = 0x04 | 0x08 | 0x20;

/// A hit art and shader shown on an actor.
#[derive(Debug, Clone, PartialEq)]
struct Shown {
    started: f32,
    until: f32,
    shader: Option<GlobalFormId>,
    art: Option<GlobalFormId>,
    /// The scale the art is drawn at (a dual cast's).
    art_scale: f32,
    /// The effect has a duration: it shows while the runtime keeps it on
    /// the target, and ends with it (dispelled, expired, dead).
    timed: bool,
    /// The runtime has had it on the target.
    seen: bool,
    /// The addon models of the shader this target carries, once chosen
    /// (None before; empty when the shader has none).
    pieces: Option<std::sync::Arc<[String]>>,
}

/// An explosion going off.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Explosion {
    key: u64,
    pub at: Vec3,
    pub light: Option<GlobalFormId>,
    pub until: f32,
}

/// What [`SpellFx::update`] reads.
pub struct FxFrame<'a, 'w> {
    pub world: &'a World<'w>,
    pub rt: Option<&'a Runtime>,
    pub combat: &'a mut Combat,
    pub art: &'a mut SpellArt,
    /// An actor's feet, yaw and height, for those whose skeleton is not
    /// posed.
    pub place: &'a dyn Fn(GlobalFormId) -> Option<(Vec3, f32, f32)>,
    /// The model and transform of a shown reference that is no actor.
    pub thing: &'a dyn Fn(GlobalFormId) -> Option<(String, Mat4)>,
    /// Seconds of play.
    pub clock: f32,
}

/// The spell effects drawn.
#[derive(Debug, Default)]
pub struct SpellFx {
    /// Hand art and streams drawn last frame.
    hands: HashSet<u64>,
    /// Hits shown, by target and `MGEF`.
    shown: HashMap<(GlobalFormId, GlobalFormId), Shown>,
    /// Membranes drawn: actor key and slot.
    membranes: HashSet<(String, u32)>,
    /// Skin particles born: actor key and slot.
    particles: HashSet<(String, u32)>,
    /// Addon models hung over actors: actor key and slot.
    addons: HashSet<(String, u32)>,
    /// The enchanted weapons' glow and art.
    enchant: crate::enchant_fx::EnchantFx,
    /// Hit art drawn.
    hit_art: HashSet<u64>,
    /// The addon pieces of the shaders scripts play, by target and `EFSH`.
    script_pieces: HashMap<(GlobalFormId, GlobalFormId), Arc<[String]>>,
    explosions: Vec<Explosion>,
    /// The effects of the hazards drawn now.
    hazards: HashSet<u64>,
    /// The circles of the runes drawn now.
    runes: HashSet<u64>,
    /// Spell missiles drawn as effects.
    missiles: HashSet<u64>,
    count: u64,
    /// The addon models were handed to the scene.
    addons_sent: bool,
    /// Where the player's hand art was last put, per hand.
    pub player_hands: [Option<Vec3>; 2],
    /// Everything shown belongs to a game or a space left behind: the next
    /// update stops it.
    forgotten: bool,
}

/// A hand casting: the caster, its draw key, the hand, the item, seconds
/// held, the hand's transform when not posed, the way it faces or aims
/// and the point its stream is aimed at.
type Hand<'a> = (
    GlobalFormId,
    String,
    usize,
    &'a MagicItem,
    f32,
    Option<Mat4>,
    (Vec3, Option<Vec3>),
);

/// The hands an NPC's cast shows its casting art in: the right, and for a
/// dual cast both.
fn npc_hands(dual: bool) -> &'static [usize] {
    if dual {
        &[HAND_RIGHT, HAND_LEFT]
    } else {
        &[HAND_RIGHT]
    }
}

/// Hit art placed at `m`, drawn at `scale` (a dual cast's, 1 else).
fn scaled_art(m: Mat4, scale: f32) -> Mat4 {
    if scale.is_finite() && scale > 0.0 && scale != 1.0 {
        m * Mat4::from_scale(Vec3::splat(scale))
    } else {
        m
    }
}

/// The sequence of a hand's casting art: charging, charged, kept up.
pub fn hand_sequence(item: &MagicItem, held: f32) -> &'static str {
    if held < item.charge_time {
        "mCharge"
    } else if item.concentration() {
        "mCastCon"
    } else {
        "mReady"
    }
}

/// The membrane slot of an `MGEF` on an actor.
fn slot_of(effect: GlobalFormId) -> u32 {
    (effect.0 as u32) ^ ((effect.0 >> 32) as u32).rotate_left(24)
}

/// Where a caster's hand art hangs and whether it is drawn in the view
/// model pass: the hand's magic node (else its hand node) of the actor
/// `key` as drawn; for the player (`first_person_ok`) else the same of
/// the first person view model, whose hands are drawn with their own
/// projection; else `fallback`, a spot before the caster.
/// `node(actor key, node name)` gives a node's world transform.
fn hand_art_place(
    node: impl Fn(&str, &str) -> Option<Mat4>,
    key: &str,
    first_person_ok: bool,
    right: bool,
    fallback: Option<Mat4>,
) -> Option<(Mat4, bool)> {
    spell_art::hand_node(|n| node(key, n), right)
        .map(|m| (m, false))
        .or_else(|| {
            first_person_ok
                .then(|| spell_art::hand_node(|n| node(VIEW_MODEL_KEY, n), right))
                .flatten()
                .map(|m| (m, true))
        })
        .or(fallback.map(|m| (m, false)))
}

/// The way a stream leaves `from`: at the point `at` when it is aimed at
/// one, `ahead` otherwise (and at a point that is no point).
fn towards(from: Vec3, at: Option<Vec3>, ahead: Vec3) -> Vec3 {
    at.map(|a| a - from)
        .filter(|d| d.is_finite() && d.length_squared() > 1.0)
        .unwrap_or(ahead)
}

/// A transform at `at` turning +Y along `dir` by a heading and a pitch
/// alone, so that the model's +Z stays on top. A stream has a top: the
/// dragon's fire rises along its +Z and the poison spray falls against
/// it. The shortest turn from +Y would lay it over, onto its back near
/// due south. TODO(unverified): that the original never tilts one.
fn along(at: Vec3, dir: Vec3) -> Mat4 {
    let d = dir.normalize_or(Vec3::Y);
    let turn = Quat::from_rotation_z((-d.x).atan2(d.y))
        * Quat::from_rotation_x(d.z.atan2(d.truncate().length()));
    Mat4::from_rotation_translation(turn, at)
}

impl SpellFx {
    /// The explosions going off.
    pub fn explosions(&self) -> &[Explosion] {
        &self.explosions
    }

    /// Hits shown now.
    pub fn shown_count(&self) -> usize {
        self.shown.len()
    }

    /// A save was loaded or the player changed space: what is shown
    /// belongs to the game or space left behind, and goes on the next
    /// [`SpellFx::update`].
    pub fn forget(&mut self) {
        self.forgotten = true;
    }

    /// Ends the drawing of the spell missile `id` when it was one
    /// (its particles die out); false for an arrow.
    pub fn missile_gone(&mut self, id: u64, scene: &mut dyn SceneSink) -> bool {
        if self.missiles.remove(&id) {
            scene.remove_effect(id, true);
            true
        } else {
            false
        }
    }

    /// Draws the frame's spell effects.
    pub fn update(&mut self, mut f: FxFrame<'_, '_>, scene: &mut dyn SceneSink) {
        let Some(rt) = f.rt else {
            self.clear(scene);
            return;
        };
        if std::mem::take(&mut self.forgotten) {
            self.clear(scene);
        }
        if !self.addons_sent {
            scene.set_addon_models(spell_art::addon_models(f.world));
            self.addons_sent = true;
        }
        self.draw_hands(&mut f, rt, scene);
        self.draw_missiles(&f, scene);
        self.draw_hazards(f.combat, scene);
        self.draw_runes(f.world, f.combat, scene);
        let impacts = f.combat.take_impacts();
        let hits = f.combat.take_spell_hits();
        for imp in impacts {
            self.explode(&mut f, rt, imp.at, &imp.item, scene);
        }
        let clock = f.clock;
        self.explosions.retain(|e| {
            let keep = e.until > clock;
            if !keep {
                scene.remove_effect(e.key, true);
            }
            keep
        });
        for h in hits {
            for e in &h.item.effects {
                let (shader, art) = (e.def.hit_shader, e.def.hit_art);
                if shader.is_none() && art.is_none() {
                    continue;
                }
                // A timed effect shows while the runtime keeps it on the
                // target (see `draw_hits`); the rest for a fixed time.
                let timed = !h.concentration && e.duration > 0;
                let last = if h.concentration {
                    STREAM_HIT_LINGER
                } else {
                    HIT_SECONDS
                };
                let k = (h.target, e.def.id);
                let room = self.shown.len() < MAX_SHOWN;
                match self.shown.get_mut(&k) {
                    Some(s) => s.until = s.until.max(clock + last),
                    None if room => {
                        self.shown.insert(
                            k,
                            Shown {
                                started: clock,
                                until: clock + last,
                                shader,
                                art,
                                art_scale: e.def.hit_art_scale,
                                timed,
                                seen: false,
                                pieces: None,
                            },
                        );
                    }
                    None => {}
                }
            }
        }
        self.draw_hits(&mut f, rt, scene);
        self.enchant.update(&mut f, rt, scene);
    }

    /// Stops drawing everything.
    pub fn clear(&mut self, scene: &mut dyn SceneSink) {
        for k in self.hands.drain().chain(self.hit_art.drain()) {
            scene.remove_effect(k, false);
        }
        for k in self.missiles.drain() {
            scene.remove_effect(k, false);
        }
        for e in self.explosions.drain(..) {
            scene.remove_effect(e.key, false);
        }
        for k in self.hazards.drain().chain(self.runes.drain()) {
            scene.remove_effect(k, false);
        }
        for (key, slot) in self.membranes.drain() {
            scene.set_membrane(&key, slot, None);
        }
        for (key, slot) in self.particles.drain() {
            scene.set_skin_particles(&key, slot, None);
        }
        for (key, slot) in self.addons.drain() {
            scene.set_skin_addons(&key, slot, None);
        }
        self.enchant.clear(scene);
        self.shown.clear();
        self.script_pieces.clear();
        self.player_hands = [None; 2];
    }

    /// The casting art on the hands, and the streams held.
    fn draw_hands(&mut self, f: &mut FxFrame<'_, '_>, rt: &Runtime, scene: &mut dyn SceneSink) {
        let mut hands: Vec<Hand<'_>> = Vec::new();
        for (id, item, dual, at) in f.combat.npc_casts() {
            let placed = (f.place)(id);
            let ahead = placed.map_or(Vec3::Y, |(_, yaw, _)| Vec3::new(yaw.cos(), yaw.sin(), 0.0));
            // An NPC's cast is shown charged, in the right hand and, for a
            // dual cast, the left too.
            for &hand in npc_hands(dual) {
                let fallback = placed.map(|(feet, yaw, h)| {
                    spell_art::hand_transform(feet, yaw, h, hand == HAND_RIGHT)
                });
                hands.push((
                    id,
                    actor_key(id),
                    hand,
                    item,
                    item.charge_time,
                    fallback,
                    (ahead, at),
                ));
            }
        }
        let p = &f.combat.player;
        let me = rt.player();
        for hand in [HAND_LEFT, HAND_RIGHT] {
            if let Some((item, held)) = f.combat.player_charge(hand) {
                let fallback = p
                    .eye
                    .zip(p.aim)
                    .map(|(eye, aim)| spell_art::first_person_hand(eye, aim, hand == HAND_RIGHT));
                let aim = p.aim.unwrap_or(Vec3::Y);
                hands.push((
                    me,
                    PLAYER_KEY.to_owned(),
                    hand,
                    &**item,
                    held,
                    fallback,
                    (aim, None),
                ));
            }
        }
        let mut drawn = HashSet::new();
        let mut player_hands = [None; 2];
        for (id, key, hand, item, held, fallback, (ahead, at)) in hands {
            let right = hand == HAND_RIGHT;
            let Some((m, in_view)) = hand_art_place(
                |k, n| scene.actor_node_world(k, n),
                &key,
                id == me,
                right,
                fallback,
            ) else {
                continue;
            };
            if id == me {
                player_hands[hand.min(1)] = Some(m.w_axis.truncate());
            }
            if let Some(art) = item.casting_art()
                && let Some(model) = f.art.model(f.world, art)
            {
                let k = fx_key(TAG_HAND, id.0, hand as u64);
                let seq = Some(hand_sequence(item, held));
                if in_view {
                    scene.set_view_model_effect(k, model, m, seq);
                } else {
                    scene.set_effect(k, model, m, seq);
                }
                drawn.insert(k);
            }
            // A flame or beam held streams from the hand along the aim; a
            // ward's barrier stands before it.
            if item.concentration()
                && held >= item.charge_time
                && let Some(proj) = item.projectile().and_then(|p| rt.spell_projectile(p))
                && proj.kind & PROJ_STREAM != 0
                && let Some(model) = proj.model.as_deref()
            {
                let k = fx_key(TAG_STREAM, id.0, hand as u64);
                let from = m.w_axis.truncate();
                scene.set_effect(k, model, along(from, towards(from, at, ahead)), None);
                drawn.insert(k);
            }
        }
        // The streams of objects, from where they cast.
        for (id, item, from, dir) in f.combat.object_streams() {
            if let Some(proj) = item.projectile().and_then(|p| rt.spell_projectile(p))
                && proj.kind & PROJ_STREAM != 0
                && let Some(model) = proj.model.as_deref()
            {
                let k = fx_key(TAG_STREAM, id.0, 2);
                scene.set_effect(k, model, along(from, dir), None);
                drawn.insert(k);
            }
        }
        for k in self.hands.difference(&drawn) {
            scene.remove_effect(*k, true);
        }
        self.hands = drawn;
        self.player_hands = player_hands;
    }

    /// The spells in flight, as their projectiles' models.
    fn draw_missiles(&mut self, f: &FxFrame<'_, '_>, scene: &mut dyn SceneSink) {
        for a in f.combat.arrows() {
            if a.spell.is_some() && a.stuck.is_none() && !a.model.is_empty() {
                // A dual cast's projectile is drawn at the dual casting
                // scale where its data says so.
                let scale = a
                    .spell
                    .as_ref()
                    .and_then(|i| i.main_effect())
                    .map_or(1.0, |e| e.def.projectile_scale);
                let m = crate::live::arrow_transform(a) * Mat4::from_scale(Vec3::splat(scale));
                scene.set_effect(a.id, &a.model, m, None);
                self.missiles.insert(a.id);
            }
        }
    }

    /// `item` went off at `at`: its explosion (its effects' own, else
    /// its projectile's).
    fn explode(
        &mut self,
        f: &mut FxFrame<'_, '_>,
        rt: &Runtime,
        at: Vec3,
        item: &MagicItem,
        scene: &mut dyn SceneSink,
    ) {
        let id = item
            .effects
            .iter()
            .find_map(|e| e.def.explosion)
            .or_else(|| {
                item.projectile()
                    .and_then(|p| rt.spell_projectile(p))
                    .and_then(|p| p.explosion)
            });
        let def = id.and_then(|id| f.art.explosion(f.world, id));
        // Without an explosion, the impact data set's model.
        let (model, light) = match def {
            Some(d) => (d.model, d.light),
            None => (
                item.effects
                    .iter()
                    .find_map(|e| e.def.impact_data)
                    .and_then(|i| f.art.impact(f.world, i)),
                None,
            ),
        };
        let scale = item.main_effect().map_or(1.0, |e| e.def.explosion_scale);
        self.go_off(at, (model, light), scale, f.clock, scene);
    }

    /// The `EXPL` `id` going off at `at`, placed by a script.
    pub fn blast(
        &mut self,
        world: &World<'_>,
        art: &mut SpellArt,
        (id, at): (GlobalFormId, Vec3),
        clock: f32,
        scene: &mut dyn SceneSink,
    ) {
        if let Some(d) = art.explosion(world, id) {
            self.go_off(at, (d.model, d.light), 1.0, clock, scene);
        }
    }

    /// Draws an explosion of `model` and `light` at `at` for a while.
    fn go_off(
        &mut self,
        at: Vec3,
        (model, light): (Option<String>, Option<GlobalFormId>),
        scale: f32,
        clock: f32,
        scene: &mut dyn SceneSink,
    ) {
        if (model.is_none() && light.is_none()) || !at.is_finite() {
            return;
        }
        if self.explosions.len() >= MAX_EXPLOSIONS {
            let old = self.explosions.remove(0);
            scene.remove_effect(old.key, false);
        }
        self.count += 1;
        let key = fx_key(TAG_EXPLOSION, self.count, 0);
        if let Some(model) = &model {
            let m = Mat4::from_scale_rotation_translation(Vec3::splat(scale), Quat::IDENTITY, at);
            scene.set_effect(key, model, m, None);
        }
        self.explosions.push(Explosion {
            key,
            at,
            light,
            until: clock + EXPLOSION_SECONDS,
        });
    }

    /// The models of the hazards standing, gone with them.
    fn draw_hazards(&mut self, combat: &Combat, scene: &mut dyn SceneSink) {
        let mut standing = HashSet::new();
        for h in combat.hazards() {
            let Some(model) = &h.model else {
                continue;
            };
            let key = fx_key(TAG_HAZARD, h.key, 0);
            standing.insert(key);
            if !self.hazards.contains(&key) {
                let model = sky_world::normalize_model_path(model);
                scene.set_effect(key, &model, Mat4::from_translation(h.at), None);
            }
        }
        for k in self.hazards.difference(&standing) {
            scene.remove_effect(*k, true);
        }
        self.hazards = standing;
    }

    /// The runes lying, gone with them: the `PROJ`'s model and, under it,
    /// the circle its texture set draws on the surface.
    fn draw_runes(&mut self, world: &World<'_>, combat: &Combat, scene: &mut dyn SceneSink) {
        let mut lying = HashSet::new();
        for r in combat.runes() {
            let key = fx_key(TAG_RUNE, r.key, 0);
            let circle = fx_key(TAG_CIRCLE, r.key, 0);
            lying.extend([key, circle]);
            if self.runes.contains(&key) {
                continue;
            }
            if let Some(model) = &r.model {
                let model = sky_world::normalize_model_path(model);
                let m = Mat4::from_rotation_translation(r.turn, r.at);
                scene.set_effect(key, &model, m, None);
            }
            if let Some(d) = r.circle.and_then(|t| texture_decal(world, t)) {
                let model = sky_render::decal::decal_key(&d.diffuse, d.normal.as_deref());
                let size = (d.data.max_width, d.data.max_height);
                let m = decal_transform(r.at, r.normal, size, 0.0);
                scene.set_effect(circle, &model, m, None);
            }
        }
        for k in self.runes.difference(&lying) {
            scene.remove_effect(*k, false);
        }
        self.runes = lying;
    }

    /// The hit art and membranes on those spells reached.
    fn draw_hits(&mut self, f: &mut FxFrame<'_, '_>, rt: &Runtime, scene: &mut dyn SceneSink) {
        let me = rt.player();
        let clock = f.clock;
        let mut drawn = Drawn::default();
        let mut gone = Vec::new();
        for (&(target, effect), s) in &mut self.shown {
            // An effect kept on its target keeps showing, and one the
            // runtime took off it (dispelled, ended, dead) stops.
            let active = rt
                .active_effects(target)
                .iter()
                .find(|a| a.effect == effect)
                .map(|a| {
                    a.duration
                        .map_or(STREAM_HIT_LINGER, |d| (d - a.elapsed).max(0.0))
                });
            if let Some(left) = active {
                s.until = s.until.max(clock + left);
                s.seen = true;
            }
            let left = s.until - clock;
            if left <= 0.0 || (s.timed && s.seen && active.is_none()) {
                gone.push((target, effect));
                continue;
            }
            let key = if target == me {
                PLAYER_KEY.to_owned()
            } else {
                actor_key(target)
            };
            let t = clock - s.started;
            if let Some(shader) = s.shader {
                let seed = target.0 ^ effect.0.rotate_left(32);
                let at = (&*key, slot_of(effect), shader);
                drawn.shader(f, scene, at, (t, Some(left)), (seed, &mut s.pieces));
            }
            if let Some(model) = s.art.and_then(|id| f.art.model(f.world, id)) {
                let node = scene
                    .effect_attach_node(model)
                    .unwrap_or_else(|| spell_art::HIT_ART_NODE.to_owned());
                let m = actor_spot(f.place, &*scene, target, &key, &node);
                if let Some(m) = m {
                    let k = fx_key(TAG_HIT, target.0, effect.0);
                    scene.set_effect(k, model, scaled_art(m, s.art_scale), None);
                    drawn.arts.insert(k);
                }
            }
        }
        for k in gone {
            self.shown.remove(&k);
        }
        self.draw_scripted(f, rt, scene, &mut drawn);
        let Drawn {
            membranes,
            particles,
            addons,
            arts,
        } = drawn;
        for (key, slot) in self.membranes.difference(&membranes) {
            scene.set_membrane(key, *slot, None);
        }
        self.membranes = membranes;
        for (key, slot) in self.particles.difference(&particles) {
            scene.set_skin_particles(key, *slot, None);
        }
        self.particles = particles;
        for (key, slot) in self.addons.difference(&addons) {
            scene.set_skin_addons(key, *slot, None);
        }
        self.addons = addons;
        for k in self.hit_art.difference(&arts) {
            scene.remove_effect(*k, true);
        }
        self.hit_art = arts;
    }

    /// The effect shaders and visual effects scripts play: on an actor as
    /// a spell's on whom it hits; on a thing, its art where it stands and
    /// its shader over its model.
    fn draw_scripted(
        &mut self,
        f: &mut FxFrame<'_, '_>,
        rt: &Runtime,
        scene: &mut dyn SceneSink,
        drawn: &mut Drawn,
    ) {
        let me = rt.player();
        let mut pieces = std::mem::take(&mut self.script_pieces);
        let mut kept = HashMap::new();
        for e in rt.script_effects() {
            let visual = f.art.visual(f.world, e.form);
            let shader = visual.map_or(Some(e.form), |v| v.shader);
            let art = visual.and_then(|v| v.art);
            let flags = visual.map_or(0, |v| v.flags);
            let left = e.duration.map(|d| d - e.elapsed);
            let thing = (f.thing)(e.target);
            let key = if e.target == me {
                PLAYER_KEY.to_owned()
            } else {
                actor_key(e.target)
            };
            // Only on what is shown: not on an actor away in another
            // space, nor on a disabled thing.
            if e.target != me && thing.is_none() && !scene.has_actor(&key) {
                continue;
            }
            if let Some(shader) = shader {
                if let Some((model, m)) = &thing {
                    if let Some(def) = f.art.membrane(f.world, shader)
                        && let Some(mat) = spell_art::membrane_material(&def, e.elapsed, left)
                    {
                        let id = fx_key(TAG_SCRIPT, e.target.0, shader.0);
                        scene.set_model_membrane(id, model, *m, false, mat);
                    }
                } else {
                    let k = (e.target, shader);
                    let mut p = pieces.remove(&k);
                    let at = (&*key, slot_of(shader), shader);
                    let seed = e.target.0 ^ shader.0.rotate_left(32);
                    drawn.shader(f, scene, at, (e.elapsed, left), (seed, &mut p));
                    if let Some(p) = p {
                        kept.insert(k, p);
                    }
                }
            }
            if let Some(model) = art.and_then(|id| f.art.model(f.world, id)) {
                let eye = f
                    .combat
                    .player
                    .eye
                    .filter(|_| flags & rfct_flags::ATTACH_TO_CAMERA != 0);
                let at = if let Some(eye) = eye {
                    // At the camera; it turns with the view when asked.
                    let aim = f
                        .combat
                        .player
                        .aim
                        .filter(|_| flags & rfct_flags::INHERIT_ROTATION != 0);
                    Some(aim.map_or(Mat4::from_translation(eye), |a| along(eye, a)))
                } else if let Some((_, m)) = &thing {
                    Some(*m)
                } else {
                    let node = scene
                        .effect_attach_node(model)
                        .unwrap_or_else(|| spell_art::HIT_ART_NODE.to_owned());
                    actor_spot(f.place, &*scene, e.target, &key, &node)
                };
                // Turned to face what the script named. TODO(unverified):
                // that the art's front is +Y.
                let toward = e
                    .facing
                    .filter(|_| flags & rfct_flags::ROTATE_TO_FACE_TARGET != 0)
                    .and_then(|t| rt.position(t));
                let at = at.map(|m| match toward {
                    Some(to) => along(m.w_axis.truncate(), Vec3::from(to) - m.w_axis.truncate()),
                    None => m,
                });
                if let Some(m) = at.filter(|m| m.is_finite()) {
                    let k = fx_key(TAG_SCRIPT, e.target.0, e.form.0);
                    scene.set_effect(k, model, m, None);
                    drawn.arts.insert(k);
                }
            }
        }
        self.script_pieces = kept;
    }
}

/// Where hit art hangs on an actor: its node `node` as drawn, else a spot
/// before its chest.
fn actor_spot(
    place: &dyn Fn(GlobalFormId) -> Option<(Vec3, f32, f32)>,
    scene: &dyn SceneSink,
    actor: GlobalFormId,
    key: &str,
    node: &str,
) -> Option<Mat4> {
    scene.actor_node_world(key, node).or_else(|| {
        place(actor).map(|(feet, yaw, h)| {
            Mat4::from_rotation_translation(Quat::from_rotation_z(yaw), feet + Vec3::Z * h * 0.6)
        })
    })
}

/// What a frame draws over actors and hangs on them.
#[derive(Default)]
struct Drawn {
    membranes: HashSet<(String, u32)>,
    particles: HashSet<(String, u32)>,
    addons: HashSet<(String, u32)>,
    arts: HashSet<u64>,
}

impl Drawn {
    /// The `EFSH` `shader` over the actor `key` in `slot`, `t` seconds in
    /// with `left` to go (None: without end): membrane, skin particles and
    /// addon models, the latter drawn by `seed` once into `pieces`.
    fn shader(
        &mut self,
        f: &mut FxFrame<'_, '_>,
        scene: &mut dyn SceneSink,
        (key, slot, shader): (&str, u32, GlobalFormId),
        (t, left): (f32, Option<f32>),
        (seed, pieces): (u64, &mut Option<Arc<[String]>>),
    ) {
        if let Some(def) = f.art.membrane(f.world, shader) {
            let m = spell_art::membrane_material(&def, t, left);
            let shows = m.is_some();
            scene.set_membrane(key, slot, m);
            if shows {
                self.membranes.insert((key.to_owned(), slot));
            }
        }
        if let Some(def) = f.art.particles(f.world, shader) {
            let rate = spell_art::birth_rate(&def.birth, t);
            if rate > 0.0 {
                scene.set_skin_particles(
                    key,
                    slot,
                    Some(sky_render::SkinParticles {
                        desc: Arc::clone(&def.desc),
                        rate,
                        offset: def.offset,
                    }),
                );
                self.particles.insert((key.to_owned(), slot));
            }
        }
        if let Some(def) = f.art.addons(f.world, shader) {
            let pieces = pieces.get_or_insert_with(|| spell_art::addon_pieces(&def, seed));
            let fade = spell_art::addon_fade(&def, t, left);
            if !pieces.is_empty() && fade > 0.0 {
                scene.set_skin_addons(
                    key,
                    slot,
                    Some(sky_render::SkinAddons {
                        models: Arc::clone(pieces),
                        scale: spell_art::addon_scale(&def, t, left),
                        fade,
                    }),
                );
                self.addons.insert((key.to_owned(), slot));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effect_keys_keep_their_tag_and_differ() {
        let a = fx_key(TAG_HAND, 0x0000_0001_0001_2EB7, 0);
        let b = fx_key(TAG_HAND, 0x0000_0001_0001_2EB7, 1);
        let c = fx_key(TAG_HIT, 0x0000_0001_0001_2EB7, 0);
        assert_eq!(a >> 56, TAG_HAND);
        assert_eq!(c >> 56, TAG_HIT);
        assert_ne!(a, b);
        assert_ne!(a & ((1 << 56) - 1), 0);
        // Never an arrow's key (bit 62 alone).
        assert_ne!(a >> 62, 1);
    }

    #[test]
    fn a_stream_pitches_to_the_point_it_is_aimed_at() {
        let from = Vec3::new(0.0, 0.0, 100.0);
        let at = Vec3::new(0.0, 300.0, -200.0);
        assert_eq!(towards(from, Some(at), Vec3::X), at - from);
        assert_eq!(towards(from, None, Vec3::X), Vec3::X);
        for bad in [from, Vec3::NAN, Vec3::splat(f32::INFINITY)] {
            assert_eq!(towards(from, Some(bad), Vec3::X), Vec3::X);
        }
    }

    #[test]
    fn a_stream_points_its_y_axis_along_the_aim() {
        let m = along(Vec3::new(1.0, 2.0, 3.0), Vec3::X * 5.0);
        assert!((m.transform_vector3(Vec3::Y) - Vec3::X).length() < 1e-5);
        assert_eq!(m.w_axis.truncate(), Vec3::new(1.0, 2.0, 3.0));
    }

    #[test]
    fn a_stream_keeps_its_top_up_whichever_way_it_goes() {
        for heading in 0..24 {
            for pitch in [-80.0f32, -20.0, 0.0, 5.0, 45.0] {
                let (h, p) = ((heading as f32 * 15.0).to_radians(), pitch.to_radians());
                let d = Vec3::new(h.sin() * p.cos(), h.cos() * p.cos(), p.sin());
                let m = along(Vec3::ZERO, d * 300.0);
                assert!((m.y_axis.truncate() - d).length() < 1e-5, "{d}: {m}");
                assert!(m.x_axis.z.abs() < 1e-5 && m.z_axis.z > 0.1, "{d}: {m}");
            }
        }
        for d in [Vec3::Z, -Vec3::Z] {
            assert!((along(Vec3::ZERO, d).y_axis.truncate() - d).length() < 1e-5);
        }
        for d in [Vec3::ZERO, Vec3::NAN, Vec3::INFINITY, Vec3::splat(1e30)] {
            assert!(along(Vec3::ZERO, d).is_finite());
        }
    }

    #[test]
    fn membrane_slots_differ_by_effect() {
        assert_ne!(
            slot_of(GlobalFormId(0x0001_2FCC)),
            slot_of(GlobalFormId(0x0001_2FCD))
        );
        assert_ne!(
            slot_of(GlobalFormId(0x0001_2FCC)),
            slot_of(GlobalFormId((1 << 32) | 0x0001_2FCC))
        );
    }
    fn frame<'a, 'w>(
        world: &'a World<'w>,
        rt: &'a Runtime,
        combat: &'a mut Combat,
        art: &'a mut SpellArt,
        clock: f32,
    ) -> FxFrame<'a, 'w> {
        FxFrame {
            world,
            rt: Some(rt),
            combat,
            art,
            place: &|_| None,
            thing: &|_| None,
            clock,
        }
    }

    #[test]
    fn a_dual_cast_shows_its_art_in_both_hands() {
        assert_eq!(npc_hands(false), &[HAND_RIGHT]);
        assert_eq!(npc_hands(true), &[HAND_RIGHT, HAND_LEFT]);
    }

    #[test]
    fn hit_art_is_drawn_at_the_dual_casting_scale() {
        let at = Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(scaled_art(at, 1.0), at);
        let big = scaled_art(at, 1.5);
        assert_eq!(big.w_axis, at.w_axis, "scaled where it stands");
        assert!((big.x_axis.x - 1.5).abs() < 1e-6);
        assert_eq!(scaled_art(at, f32::NAN), at);
        assert_eq!(scaled_art(at, 0.0), at);
    }

    fn timed_hit(clock: f32, timed: bool) -> Shown {
        Shown {
            started: clock,
            until: clock + HIT_SECONDS,
            shader: None,
            art: None,
            art_scale: 1.0,
            timed,
            seen: false,
            pieces: None,
        }
    }

    /// A shader's addon models hang over the target while its hit shows,
    /// scaled and faded by the moment, and come off with it (and with a
    /// save loading).
    #[test]
    fn a_hit_shader_hangs_its_addon_models_over_the_target() {
        use sky_papyrus::{MemoryLog, MemorySource};
        let world: std::sync::Arc<World<'static>> =
            sky_world::item_fixture::items_world().expect("world");
        let rt = Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default());
        let mut combat = Combat::new(Default::default());
        let mut art = SpellArt::default();
        let shader = GlobalFormId(0x0001_0009);
        art.with_addons(
            shader,
            spell_art::AddonDef {
                models: vec![
                    ("meshes/chunk.nif".into(), 100),
                    ("meshes/b.nif".into(), 100),
                ],
                fade_in: 1.0,
                fade_out: 0.0,
                scale_start: 0.5,
                scale_end: 1.0,
                scale_in: 1.0,
                scale_out: 0.0,
            },
        );
        let mut scene = crate::sink::RecordingScene::default();
        let mut fx = SpellFx::default();
        let a = GlobalFormId(0x0001_0001);
        let e = GlobalFormId(0x0001_0002);
        let mut hit = timed_hit(0.0, false);
        hit.shader = Some(shader);
        fx.shown.insert((a, e), hit);
        let k = (actor_key(a), slot_of(e));
        // Not yet faded in: nothing hangs.
        fx.update(frame(&world, &rt, &mut combat, &mut art, 0.0), &mut scene);
        assert!(scene.skin_addons.is_empty());
        fx.update(frame(&world, &rt, &mut combat, &mut art, 0.5), &mut scene);
        let on = &scene.skin_addons[&k];
        assert_eq!(on.models.len(), 2);
        assert!((on.fade - 0.5).abs() < 1e-6 && (on.scale - 0.75).abs() < 1e-6);
        let pieces = std::sync::Arc::clone(&on.models);
        fx.update(frame(&world, &rt, &mut combat, &mut art, 1.5), &mut scene);
        let on = &scene.skin_addons[&k];
        assert_eq!((on.fade, on.scale), (1.0, 1.0));
        assert!(
            std::sync::Arc::ptr_eq(&on.models, &pieces),
            "the pieces are chosen once, not each frame"
        );
        // The hit's time ends: they come off.
        fx.update(
            frame(&world, &rt, &mut combat, &mut art, HIT_SECONDS + 0.1),
            &mut scene,
        );
        assert!(scene.skin_addons.is_empty());
        assert!(fx.addons.is_empty());
        // Shown again, then a save loads.
        let mut hit = timed_hit(10.0, false);
        hit.shader = Some(shader);
        fx.shown.insert((a, e), hit);
        fx.update(frame(&world, &rt, &mut combat, &mut art, 11.5), &mut scene);
        assert_eq!(scene.skin_addons.len(), 1);
        fx.forget();
        fx.update(frame(&world, &rt, &mut combat, &mut art, 11.6), &mut scene);
        assert!(scene.skin_addons.is_empty());
        assert!(fx.addons.is_empty());
    }

    /// A hit shown belongs to the game or space left behind once a save
    /// loads or the player changes space: it goes, whatever time is left.
    #[test]
    fn forgetting_stops_what_is_shown() {
        use sky_papyrus::{MemoryLog, MemorySource};
        let world: std::sync::Arc<World<'static>> =
            sky_world::item_fixture::items_world().expect("world");
        let rt = Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default());
        let mut combat = Combat::new(Default::default());
        let mut art = SpellArt::default();
        let mut scene = crate::sink::RecordingScene::default();
        let mut fx = SpellFx::default();
        let a = GlobalFormId(0x0001_0001);
        let e = GlobalFormId(0x0001_0002);
        fx.shown.insert((a, e), timed_hit(0.0, false));
        fx.hit_art.insert(7);
        fx.update(frame(&world, &rt, &mut combat, &mut art, 0.1), &mut scene);
        assert_eq!(fx.shown_count(), 1, "kept while its time lasts");
        fx.forget();
        fx.update(frame(&world, &rt, &mut combat, &mut art, 0.2), &mut scene);
        assert_eq!(fx.shown_count(), 0);
        assert!(fx.hit_art.is_empty() && fx.membranes.is_empty());
    }

    /// A hit shown for a timed effect the runtime no longer holds (it was
    /// dispelled or the target died) stops; an untimed one lasts its time.
    #[test]
    fn a_hit_ends_with_its_effect() {
        use sky_papyrus::{MemoryLog, MemorySource};
        let world: std::sync::Arc<World<'static>> =
            sky_world::item_fixture::items_world().expect("world");
        let rt = Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default());
        let mut combat = Combat::new(Default::default());
        let mut art = SpellArt::default();
        let mut scene = crate::sink::RecordingScene::default();
        let mut fx = SpellFx::default();
        let a = GlobalFormId(0x0001_0001);
        let (timed, instant) = (GlobalFormId(0x0001_0002), GlobalFormId(0x0001_0003));
        fx.shown.insert((a, timed), timed_hit(0.0, true));
        fx.shown.insert((a, instant), timed_hit(0.0, false));
        // The runtime held the timed effect once, and no longer does.
        fx.shown.get_mut(&(a, timed)).unwrap().seen = true;
        fx.update(frame(&world, &rt, &mut combat, &mut art, 0.5), &mut scene);
        assert_eq!(fx.shown_count(), 1);
        assert!(fx.shown.contains_key(&(a, instant)));
        fx.update(
            frame(&world, &rt, &mut combat, &mut art, HIT_SECONDS + 0.1),
            &mut scene,
        );
        assert_eq!(fx.shown_count(), 0, "the rest ends with its time");
    }

    /// A shader's particles are asked for while its hit shows, with the
    /// birth rate of the moment, and stop with it (and with a save
    /// loading).
    #[test]
    fn a_hit_shader_births_particles_while_it_shows() {
        use sky_papyrus::{MemoryLog, MemorySource};
        let world: std::sync::Arc<World<'static>> =
            sky_world::item_fixture::items_world().expect("world");
        let rt = Runtime::new(world.clone(), MemorySource::default(), MemoryLog::default());
        let mut combat = Combat::new(Default::default());
        let mut art = SpellArt::default();
        let shader = GlobalFormId(0x0001_0009);
        let mut data = sky_records::shout::EffectShaderData::default();
        data.particle.birth.fade_in = 1.0;
        data.particle.birth.full_ratio = 40.0;
        data.particle.birth.persistent_ratio = 40.0;
        data.particle.lifetime = 1.0;
        art.with_particles(
            shader,
            spell_art::particle_def(Some("textures/effects/a.dds".into()), None, &data)
                .expect("a particle shader"),
        );
        let mut scene = crate::sink::RecordingScene::default();
        let mut fx = SpellFx::default();
        let a = GlobalFormId(0x0001_0001);
        let e = GlobalFormId(0x0001_0002);
        let mut hit = timed_hit(0.0, false);
        hit.shader = Some(shader);
        fx.shown.insert((a, e), hit);
        let key = actor_key(a);
        // At the start the ramp is at nothing: no births asked for yet.
        fx.update(frame(&world, &rt, &mut combat, &mut art, 0.0), &mut scene);
        assert!(scene.skin_particles.is_empty());
        fx.update(frame(&world, &rt, &mut combat, &mut art, 0.5), &mut scene);
        let p = scene.skin_particles[&(key.clone(), slot_of(e))].clone();
        assert!(
            (p.rate - 20.0).abs() < 1e-3,
            "half way up the ramp: {}",
            p.rate
        );
        fx.update(frame(&world, &rt, &mut combat, &mut art, 1.5), &mut scene);
        let same = &scene.skin_particles[&(key.clone(), slot_of(e))];
        assert_eq!(same.rate, 40.0);
        assert!(
            std::sync::Arc::ptr_eq(&same.desc, &p.desc),
            "the same system goes on"
        );
        // A save loads: the births stop at once.
        fx.forget();
        fx.update(frame(&world, &rt, &mut combat, &mut art, 1.6), &mut scene);
        assert!(scene.skin_particles.is_empty());
        assert!(fx.particles.is_empty());
    }

    /// The player's hand art hangs from the first person view model's
    /// magic node (drawn in its pass) when no body of hers is drawn, and
    /// from her body's when there is one.
    #[test]
    fn hand_art_goes_on_the_view_model_s_hands_in_first_person() {
        let at = |x: f32| Mat4::from_translation(Vec3::X * x);
        let spot = at(9.0);
        let nodes = |keys: &'static [(&'static str, f32)]| {
            move |k: &str, n: &str| {
                keys.iter()
                    .find(|(key, _)| *key == k)
                    .filter(|_| n == "npc r magicnode [rmag]")
                    .map(|(_, x)| at(*x))
            }
        };
        let first = nodes(&[(VIEW_MODEL_KEY, 1.0)]);
        assert_eq!(
            hand_art_place(first, PLAYER_KEY, true, true, Some(spot)),
            Some((at(1.0), true))
        );
        // Not hers (an NPC never takes the view model's hands).
        assert_eq!(
            hand_art_place(first, "actors/x", false, true, Some(spot)),
            Some((spot, false))
        );
        let third = nodes(&[(PLAYER_KEY, 2.0), (VIEW_MODEL_KEY, 1.0)]);
        assert_eq!(
            hand_art_place(third, PLAYER_KEY, true, true, None),
            Some((at(2.0), false)),
            "her body's hands first"
        );
        // Neither drawn: the spot; and nothing at all without one.
        let none = nodes(&[]);
        assert_eq!(
            hand_art_place(none, PLAYER_KEY, true, true, Some(spot)),
            Some((spot, false))
        );
        assert_eq!(hand_art_place(none, PLAYER_KEY, true, true, None), None);
        // The left hand uses its own node: the right one's is not found.
        assert_eq!(hand_art_place(first, PLAYER_KEY, true, false, None), None);
    }
}
