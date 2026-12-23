//! What a spell shows: the model of its casting art (`ARTO`, put on the
//! caster's hands while it charges or is held) and the colour and reach
//! of its lights (`LIGH`: the casting light of its effect, the light of
//! its projectile in flight). Read from the records once each.
//!
//! The art goes on the hands' magic nodes of the caster's skeleton
//! (`NPC R MagicNode [RMag]`, `NPC L MagicNode [LMag]`, else the hand
//! nodes) and follows their animation ([`hand_node`]). Without a posed
//! skeleton (the player in first person, whose arms are not drawn) it
//! falls back to a spot in front of the chest or the camera.
//!
//! A hit art hangs from the node its model names (`AttachT`, vanilla's
//! `MagicEffectsNode`). An effect shader (`EFSH`) is drawn over the
//! target's skin as a membrane ([`membrane_at`]) and its particle shader
//! is born over the skin ([`particle_def`], [`birth_rate`]); its addon
//! models (the models of its `DEBR`) hang over the skin as pieces that
//! scale and fade with it ([`AddonDef`]).
//!
//! An enchanted weapon shows its enchantment's shader as a membrane over
//! its blade and its art object hung from it ([`EnchantLook`]).

use std::collections::HashMap;
use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};
use sky_loadorder::GlobalFormId;
use sky_records::shout::{
    AlphaCurve, EffectShaderData, ParticleShaderData, efsh_blend, efsh_flags,
};
use sky_records::{Arto, Debr, Efsh, Ench, Expl, Mgef, RecordView, Rfct};
use sky_render::material::{AlphaBlend, AlphaState, BlendFactor, Membrane, Shading, TextureSlots};
use sky_render::particles::{
    EmitterDesc, Force, ParticleSystemDesc, SimpleColor, SubTex, Track, Volume,
};
use sky_world::World;

/// A light's colour (0..=1) and radius (units).
pub type SpellLight = (Vec3, f32);

/// The art and lights read so far.
#[derive(Debug, Default)]
pub struct SpellArt {
    models: HashMap<GlobalFormId, Option<String>>,
    lights: HashMap<GlobalFormId, Option<SpellLight>>,
    shaders: HashMap<GlobalFormId, Option<Arc<MembraneDef>>>,
    particles: HashMap<GlobalFormId, Option<Arc<ParticleDef>>>,
    explosions: HashMap<GlobalFormId, Option<ExplosionDef>>,
    impacts: HashMap<GlobalFormId, Option<String>>,
    addons: HashMap<GlobalFormId, Option<Arc<AddonDef>>>,
    /// What the `ENCH` records show, by enchantment.
    enchants: HashMap<GlobalFormId, (Option<GlobalFormId>, Option<GlobalFormId>)>,
    /// The art model of each weapon base on the ground.
    ground: HashMap<GlobalFormId, Option<Arc<str>>>,
    visuals: HashMap<GlobalFormId, Option<VisualDef>>,
}

/// What an `RFCT` shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VisualDef {
    pub art: Option<GlobalFormId>,
    pub shader: Option<GlobalFormId>,
    /// See [`rfct_flags`](sky_records::shout::rfct_flags).
    pub flags: u32,
}

/// An `EFSH` reduced to its membrane: textures (normalised) and data.
#[derive(Debug, Clone, PartialEq)]
pub struct MembraneDef {
    pub edid: String,
    pub fill: Option<String>,
    pub palette: Option<String>,
    pub holes: Option<String>,
    pub data: EffectShaderData,
}

/// An `EFSH` reduced to its particle shader: the system born over the
/// skin and the birth rate's curve.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleDef {
    pub desc: Arc<ParticleSystemDesc>,
    pub birth: AlphaCurve,
    /// How far from the body particles are born.
    pub offset: f32,
}

/// The addon models of an `EFSH`: the models of its `DEBR` and how they
/// come and go. Times are seconds; scales multiply the model's own.
#[derive(Debug, Clone, PartialEq)]
pub struct AddonDef {
    /// Normalised model paths and the chance (0 to 100) of each to be
    /// used.
    pub models: Vec<(String, u8)>,
    pub fade_in: f32,
    pub fade_out: f32,
    pub scale_start: f32,
    pub scale_end: f32,
    pub scale_in: f32,
    pub scale_out: f32,
}

/// What an enchantment shows on an item: its shader over the item and
/// its art object hung from it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct EnchantLook {
    pub shader: Option<Arc<MembraneDef>>,
    /// The art's model, normalised.
    pub art: Option<String>,
}

/// An `EXPL`: its model and light.
#[derive(Debug, Clone, PartialEq)]
pub struct ExplosionDef {
    pub model: Option<String>,
    pub light: Option<GlobalFormId>,
}

/// A texture path of a record (`Effects\x.dds`), as the scene keys it.
fn texture_key(p: Option<&str>) -> Option<String> {
    sky_render::material::texture_path(p?)
}

/// Entries kept at most of each; past it nothing more is kept.
const MAX_ENTRIES: usize = 4096;

impl SpellArt {
    /// The model of the `ARTO` `id`, normalised.
    pub fn model(&mut self, world: &World<'_>, id: GlobalFormId) -> Option<&str> {
        if !self.models.contains_key(&id) {
            let m = world
                .with_record(id, |info, body| {
                    if info.signature.0 != *b"ARTO" {
                        return None;
                    }
                    let a = Arto::decode(body, info.localized).ok()?;
                    a.model
                        .filter(|m| !m.is_empty())
                        .map(|m| sky_world::normalize_model_path(&m))
                })
                .and_then(Result::ok)
                .flatten();
            if self.models.len() >= MAX_ENTRIES {
                return None;
            }
            self.models.insert(id, m);
        }
        self.models.get(&id).and_then(|m| m.as_deref())
    }

    /// The membrane of the `EFSH` `id`; None for a shader without one.
    pub fn membrane(&mut self, world: &World<'_>, id: GlobalFormId) -> Option<Arc<MembraneDef>> {
        if let Some(m) = self.shaders.get(&id) {
            return m.clone();
        }
        let m = world
            .with_record(id, |info, body| {
                if info.signature.0 != *b"EFSH" {
                    return None;
                }
                let e = Efsh::decode(body, info.localized).ok()?;
                let data = e.data?;
                Some(Arc::new(MembraneDef {
                    edid: e.edid.to_string(),
                    fill: texture_key(e.fill_texture.as_deref()),
                    palette: texture_key(e.membrane_palette.as_deref()),
                    holes: texture_key(e.holes_texture.as_deref()),
                    data,
                }))
            })
            .and_then(Result::ok)
            .flatten()
            .filter(|m| m.data.flags & efsh_flags::NO_MEMBRANE_SHADER == 0);
        if self.shaders.len() < MAX_ENTRIES {
            self.shaders.insert(id, m.clone());
        }
        m
    }

    /// Test: has the addon models of `id` read already.
    #[cfg(test)]
    pub fn with_addons(&mut self, id: GlobalFormId, def: AddonDef) {
        self.addons.insert(id, Some(Arc::new(def)));
    }

    /// Test: has the particle shader of `id` read already.
    #[cfg(test)]
    pub fn with_particles(&mut self, id: GlobalFormId, def: ParticleDef) {
        self.particles.insert(id, Some(Arc::new(def)));
    }

    /// The particle shader of the `EFSH` `id`; None for a shader without
    /// one.
    pub fn particles(&mut self, world: &World<'_>, id: GlobalFormId) -> Option<Arc<ParticleDef>> {
        if let Some(p) = self.particles.get(&id) {
            return p.clone();
        }
        // A full cache does not draw more: each ask would make a new
        // system.
        if self.particles.len() >= MAX_ENTRIES {
            return None;
        }
        let p = world
            .with_record(id, |info, body| {
                if info.signature.0 != *b"EFSH" {
                    return None;
                }
                let e = Efsh::decode(body, info.localized).ok()?;
                particle_def(
                    texture_key(e.particle_texture.as_deref()),
                    texture_key(e.particle_palette.as_deref()),
                    &e.data?,
                )
                .map(Arc::new)
            })
            .and_then(Result::ok)
            .flatten();
        self.particles.insert(id, p.clone());
        p
    }

    /// The addon models of the `EFSH` `id`; None for a shader without.
    pub fn addons(&mut self, world: &World<'_>, id: GlobalFormId) -> Option<Arc<AddonDef>> {
        if let Some(a) = self.addons.get(&id) {
            return a.clone();
        }
        let head = world
            .with_record(id, |info, body| {
                if info.signature.0 != *b"EFSH" {
                    return None;
                }
                let d = Efsh::decode(body, info.localized).ok()?.data?;
                let debris = world
                    .load_order()
                    .resolve(info.plugin, d.addon_models.raw())
                    .ok();
                (!d.addon_models.is_null()).then_some(())?;
                Some((debris.filter(|g| *g != GlobalFormId::NULL)?, d))
            })
            .and_then(Result::ok)
            .flatten();
        let def = head.and_then(|(debris, d)| {
            let models: Vec<(String, u8)> = world
                .with_record(debris, |info, body| {
                    if info.signature.0 != *b"DEBR" {
                        return Vec::new();
                    }
                    Debr::decode(body, info.localized)
                        .map(|r| {
                            r.models
                                .iter()
                                .map(|m| (sky_world::normalize_model_path(&m.model), m.percentage))
                                .collect()
                        })
                        .unwrap_or_default()
                })
                .and_then(Result::ok)
                .unwrap_or_default();
            (!models.is_empty()).then(|| {
                Arc::new(AddonDef {
                    models,
                    fade_in: d.addon_fade_in,
                    fade_out: d.addon_fade_out,
                    scale_start: d.addon_scale_start,
                    scale_end: d.addon_scale_end,
                    scale_in: d.addon_scale_in,
                    scale_out: d.addon_scale_out,
                })
            })
        });
        if self.addons.len() < MAX_ENTRIES {
            self.addons.insert(id, def.clone());
        }
        def
    }

    /// What the items carrying the enchantment `shader` and `art` (the
    /// forms its effects name, see [`sky_runtime::magic::MagicItem::enchant_look`])
    /// show: the shader's membrane and the art's model.
    pub fn enchant_look(
        &mut self,
        world: &World<'_>,
        shader: Option<GlobalFormId>,
        art: Option<GlobalFormId>,
    ) -> EnchantLook {
        EnchantLook {
            shader: shader.and_then(|id| self.membrane(world, id)),
            art: art.and_then(|id| self.model(world, id).map(str::to_owned)),
        }
    }

    /// The shader and art forms the `ENCH` record `ench` names through
    /// its effects' `MGEF`s ("Enchant Shader", "Enchant Art"): those of
    /// its first effects that have one. TODO(unverified): which effect
    /// when an enchantment has several.
    pub fn enchant_forms(
        &mut self,
        world: &World<'_>,
        ench: GlobalFormId,
    ) -> (Option<GlobalFormId>, Option<GlobalFormId>) {
        if let Some(f) = self.enchants.get(&ench) {
            return *f;
        }
        let effects: Vec<GlobalFormId> = world
            .with_record(ench, |info, body| {
                if info.signature.0 != *b"ENCH" {
                    return Vec::new();
                }
                Ench::decode(body, info.localized)
                    .map(|e| {
                        e.effects
                            .iter()
                            .filter_map(|f| {
                                world.load_order().resolve(info.plugin, f.effect.raw()).ok()
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .and_then(Result::ok)
            .unwrap_or_default();
        let (mut shader, mut art) = (None, None);
        for mgef in effects {
            let found = world
                .with_record(mgef, |info, body| {
                    if info.signature.0 != *b"MGEF" {
                        return (None, None);
                    }
                    let Some(d) = Mgef::decode(body, info.localized).ok().and_then(|m| m.data)
                    else {
                        return (None, None);
                    };
                    let res = |f: sky_records::FormRef| {
                        f.resolve(world.load_order(), info.plugin)
                            .ok()
                            .filter(|g| *g != GlobalFormId::NULL && !f.is_null())
                    };
                    (res(d.enchant_shader), res(d.enchant_art))
                })
                .and_then(Result::ok)
                .unwrap_or((None, None));
            shader = shader.or(found.0);
            art = art.or(found.1);
        }
        if self.enchants.len() < MAX_ENTRIES {
            self.enchants.insert(ench, (shader, art));
        }
        (shader, art)
    }

    /// The model of the art an enchanted weapon (a `WEAP` base) on the
    /// ground plays: its `EITM` enchantment's art, normalised.
    pub fn ground_art(&mut self, world: &World<'_>, weapon: GlobalFormId) -> Option<Arc<str>> {
        if let Some(a) = self.ground.get(&weapon) {
            return a.clone();
        }
        let art = world
            .item_info(weapon)
            .and_then(|i| i.enchantment)
            .and_then(|ench| self.enchant_forms(world, ench).1)
            .and_then(|art| self.model(world, art).map(Arc::from));
        if self.ground.len() < MAX_ENTRIES {
            self.ground.insert(weapon, art.clone());
        }
        art
    }

    /// The art, shader and flags of the `RFCT` `id` (a script's
    /// visual effect); None for another record (an effect shader).
    pub fn visual(&mut self, world: &World<'_>, id: GlobalFormId) -> Option<VisualDef> {
        if let Some(v) = self.visuals.get(&id) {
            return *v;
        }
        let v = world
            .with_record(id, |info, body| {
                if info.signature.0 != *b"RFCT" {
                    return None;
                }
                let r = Rfct::decode(body, info.localized).ok()?;
                let form = |raw: u32| {
                    (raw != 0)
                        .then(|| world.load_order().resolve(info.plugin, raw).ok())
                        .flatten()
                        .filter(|g| *g != GlobalFormId::NULL)
                };
                Some(VisualDef {
                    art: form(r.art),
                    shader: form(r.shader),
                    flags: r.flags,
                })
            })
            .and_then(Result::ok)
            .flatten();
        if self.visuals.len() < MAX_ENTRIES {
            self.visuals.insert(id, v);
        }
        v
    }

    /// The `EXPL` `id`.
    pub fn explosion(&mut self, world: &World<'_>, id: GlobalFormId) -> Option<ExplosionDef> {
        if let Some(e) = self.explosions.get(&id) {
            return e.clone();
        }
        let e = world
            .with_record(id, |info, body| {
                if info.signature.0 != *b"EXPL" {
                    return None;
                }
                let e = Expl::decode(body, info.localized).ok()?;
                let light = (!e.light.is_null())
                    .then(|| world.load_order().resolve(info.plugin, e.light.raw()).ok())
                    .flatten();
                Some(ExplosionDef {
                    model: e
                        .model
                        .filter(|m| !m.is_empty())
                        .map(|m| sky_world::normalize_model_path(&m)),
                    light: light.filter(|l| *l != GlobalFormId::NULL),
                })
            })
            .and_then(Result::ok)
            .flatten();
        if self.explosions.len() < MAX_ENTRIES {
            self.explosions.insert(id, e.clone());
        }
        e
    }

    /// The model an impact data set (`IPDS`) plays where a spell lands:
    /// that of the impact (`IPCT`) with a model it names for the most
    /// materials (the material hit is not known here), normalised.
    pub fn impact(&mut self, world: &World<'_>, id: GlobalFormId) -> Option<String> {
        if let Some(m) = self.impacts.get(&id) {
            return m.clone();
        }
        let impacts: Vec<GlobalFormId> = world
            .with_record(id, |info, body| {
                if info.signature.0 != *b"IPDS" {
                    return Vec::new();
                }
                let Ok(d) = sky_records::Ipds::decode(body, false) else {
                    return Vec::new();
                };
                by_count(d.impacts.iter().map(|(_, i)| i.raw()).filter(|r| *r != 0))
                    .into_iter()
                    .filter_map(|raw| world.load_order().resolve(info.plugin, raw).ok())
                    .collect()
            })
            .and_then(Result::ok)
            .unwrap_or_default();
        let m = impacts.into_iter().find_map(|i| {
            world
                .with_record(i, |info, body| {
                    if info.signature.0 != *b"IPCT" {
                        return None;
                    }
                    let c = sky_records::Ipct::decode(body, false).ok()?;
                    c.model
                        .filter(|m| !m.is_empty())
                        .map(|m| sky_world::normalize_model_path(&m))
                })
                .and_then(Result::ok)
                .flatten()
        });
        if self.impacts.len() < MAX_ENTRIES {
            self.impacts.insert(id, m.clone());
        }
        m
    }

    /// The colour and radius of the `LIGH` `id`.
    pub fn light(&mut self, world: &World<'_>, id: GlobalFormId) -> Option<SpellLight> {
        if let Some(l) = self.lights.get(&id) {
            return *l;
        }
        let l = world
            .with_record(id, |info, body| {
                if info.signature.0 != *b"LIGH" {
                    return None;
                }
                let d = sky_records::Ligh::decode(body, false).ok()?.data?;
                let [r, g, b, _] = d.color.to_le_bytes();
                let color = Vec3::new(f32::from(r), f32::from(g), f32::from(b)) / 255.0;
                Some((color, d.radius as f32))
            })
            .and_then(Result::ok)
            .flatten()
            .filter(|(_, r)| r.is_finite() && *r > 0.0);
        if self.lights.len() < MAX_ENTRIES {
            self.lights.insert(id, l);
        }
        l
    }
}

/// The models of the addon nodes (`ADDN`) of the load order by node
/// index, normalised; a later record of an index wins.
pub fn addon_models(world: &World<'_>) -> HashMap<i32, String> {
    let mut out = HashMap::new();
    for id in world.ids_with_signature(*b"ADDN") {
        let a = world
            .with_record(id, |info, body| {
                let a = sky_records::Addn::decode(body, info.localized).ok()?;
                Some((a.node_index?, a.model?.to_string()))
            })
            .and_then(Result::ok)
            .flatten();
        if let Some((index, model)) = a {
            out.insert(index, sky_world::normalize_model_path(&model));
        }
    }
    out
}

/// What a placed enchanted weapon plays where it lies: its enchantment's
/// art model, for [`crate::adapt::instances_with`]. `art` keeps what was
/// read.
pub fn ground_art_of<'a>(
    world: &'a World<'_>,
    art: &'a mut SpellArt,
) -> impl Fn(&sky_world::Instance) -> Option<Arc<str>> + 'a {
    let art = std::cell::RefCell::new(art);
    move |i| {
        if i.base_type.0 != *b"WEAP" {
            return None;
        }
        art.borrow_mut().ground_art(world, i.base)
    }
}

/// The scale an addon model has `t` seconds into its shader, `left`
/// seconds before it ends (None: it lasts): from `scale_start` up to its
/// own size over `scale_in`, and, in the last `scale_out`, down to
/// `scale_end`. TODO(unverified): the original's reading of the four
/// scale fields (vanilla's ice chunks start at 0.5 and end at 0.25 over
/// the 1.55 s the shader fades out in).
pub fn addon_scale(d: &AddonDef, t: f32, left: Option<f32>) -> f32 {
    let num = |x: f32, or: f32| {
        if x.is_finite() {
            x.clamp(0.0, 10.0)
        } else {
            or
        }
    };
    let (start, end) = (num(d.scale_start, 1.0), num(d.scale_end, 1.0));
    let rise = if d.scale_in > 0.0 {
        (t / d.scale_in).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let mut scale = start + (1.0 - start) * rise;
    if let Some(left) = left
        && d.scale_out > 0.0
        && left < d.scale_out
    {
        let u = (1.0 - left / d.scale_out).clamp(0.0, 1.0);
        scale += (end - scale) * u;
    }
    if scale.is_finite() { scale } else { 1.0 }
}

/// The opacity (0 to 1) of an addon model `t` seconds into its shader,
/// `left` seconds before it ends (None: it lasts): up over `fade_in`,
/// down over the last `fade_out`. TODO(unverified): that the fade out
/// runs at the end of the shader's life.
pub fn addon_fade(d: &AddonDef, t: f32, left: Option<f32>) -> f32 {
    let up = if d.fade_in > 0.0 {
        (t / d.fade_in).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let down = match left {
        Some(left) if d.fade_out > 0.0 => (left / d.fade_out).clamp(0.0, 1.0),
        Some(left) if left <= 0.0 => 0.0,
        _ => 1.0,
    };
    let f = up.min(down);
    if f.is_finite() { f } else { 0.0 }
}

/// The models of an addon the actor `seed` carries: every one whose
/// chance is 100, and the others by a draw of the seed, the same each
/// time. TODO(unverified): that the debris percentage is a chance of use.
pub fn addon_pieces(d: &AddonDef, seed: u64) -> Arc<[String]> {
    d.models
        .iter()
        .enumerate()
        .filter(|(i, (_, pct))| {
            let h = seed
                .wrapping_add(*i as u64 + 1)
                .wrapping_mul(0x9E37_79B9_7F4A_7C15);
            *pct >= 100 || (h >> 33) % 100 < u64::from(*pct)
        })
        .map(|(_, (m, _))| m.clone())
        .collect()
}

/// The values given, most often given first (ties in order of first
/// appearance).
pub fn by_count(values: impl IntoIterator<Item = u32>) -> Vec<u32> {
    let mut counts: Vec<(u32, usize)> = Vec::new();
    for v in values {
        match counts.iter_mut().find(|(x, _)| *x == v) {
            Some((_, n)) => *n += 1,
            None => counts.push((v, 1)),
        }
    }
    counts.sort_by_key(|c| std::cmp::Reverse(c.1));
    counts.into_iter().map(|c| c.0).collect()
}

/// The skeleton nodes a hand's art hangs from, first found first: the
/// magic node, then the hand (lowercase, as scenes key them).
pub fn hand_nodes(right: bool) -> [&'static str; 2] {
    if right {
        ["npc r magicnode [rmag]", "npc r hand [rhnd]"]
    } else {
        ["npc l magicnode [lmag]", "npc l hand [lhnd]"]
    }
}

/// Where a hand's art goes on a posed skeleton: the first of
/// [`hand_nodes`] that `node` (an actor's node lookup) knows.
pub fn hand_node(node: impl Fn(&str) -> Option<Mat4>, right: bool) -> Option<Mat4> {
    hand_nodes(right).into_iter().find_map(node)
}

/// The node a hit art hangs from when its model names none.
pub const HIT_ART_NODE: &str = "magiceffectsnode";

/// The alpha of an `EFSH` curve `t` seconds into the effect: ramping to
/// the full ratio over the fade in, held for the full time, falling to
/// the persistent ratio over the fade out and held there, with the
/// pulse (amplitude × sin(2π f t)) on top; clamped to 0..=1. A full
/// ratio of 0 counts as 1 (vanilla leaves it unset on some shaders).
/// Unverified: that the pulse adds rather than scales.
pub fn curve_alpha(c: &AlphaCurve, t: f32) -> f32 {
    let full = if c.full_ratio > 0.0 {
        c.full_ratio
    } else {
        1.0
    };
    let t = t.max(0.0);
    let mut a = if t < c.fade_in {
        full * t / c.fade_in
    } else if t < c.fade_in + c.full {
        full
    } else if t < c.fade_in + c.full + c.fade_out {
        let u = (t - c.fade_in - c.full) / c.fade_out;
        full + (c.persistent_ratio - full) * u
    } else {
        c.persistent_ratio
    };
    if c.pulse_amplitude != 0.0 && c.pulse_frequency > 0.0 {
        a += c.pulse_amplitude * (std::f32::consts::TAU * c.pulse_frequency * t).sin();
    }
    if a.is_finite() {
        a.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Seconds an `EFSH` curve takes to reach its persistent ratio.
pub fn curve_length(c: &AlphaCurve) -> f32 {
    (c.fade_in + c.full + c.fade_out).max(0.0)
}

/// [`blend_factor`] for a particle shader's blend. The destination's
/// alpha is taken as 0, as the original's particle pass has it: the
/// frame here is opaque (alpha 1), where the vanilla fire shaders'
/// source alpha / destination inverted alpha would blank what is behind
/// each quad (black squares over the burning actor) instead of adding the
/// flames to it. TODO(unverified): that the original's destination alpha
/// is 0 there.
pub fn particle_blend_factor(mode: u32) -> Option<BlendFactor> {
    match mode {
        efsh_blend::DEST_ALPHA => Some(BlendFactor::Zero),
        efsh_blend::DEST_INVERTED_ALPHA => Some(BlendFactor::One),
        m => blend_factor(m),
    }
}

/// The births per second of a particle shader `t` seconds into the
/// effect: ramping up to the full birth ratio over the ramp-up time,
/// held for the full birth time, falling to the persistent count over
/// the ramp-down and held there. TODO(unverified): that the ratios are
/// births per second over the whole body (vanilla: 15 to 250).
pub fn birth_rate(c: &AlphaCurve, t: f32) -> f32 {
    let t = t.max(0.0);
    let full = c.full_ratio;
    let r = if t < c.fade_in {
        full * t / c.fade_in
    } else if t < c.fade_in + c.full {
        full
    } else if t < c.fade_in + c.full + c.fade_out {
        let u = (t - c.fade_in - c.full) / c.fade_out;
        full + (c.persistent_ratio - full) * u
    } else {
        c.persistent_ratio
    };
    if r.is_finite() { r.max(0.0) } else { 0.0 }
}

/// A scale over the life (0..=1) from the two keys of a shader: the
/// first key's size until its time, the second's from its time, linear
/// between. TODO(unverified): the original's start (it may grow from
/// nothing).
fn scale_over_life(keys: [f32; 2], times: [f32; 2], age: f32) -> f32 {
    let (t0, t1) = (times[0], times[1].max(times[0]));
    if age <= t0 {
        keys[0]
    } else if age >= t1 {
        keys[1]
    } else {
        keys[0] + (keys[1] - keys[0]) * (age - t0) / (t1 - t0)
    }
}

/// Atlas cells (left, top, right, bottom), row by row; at most 64.
fn atlas_cells(across: u32, down: u32) -> Vec<[f32; 4]> {
    let (across, down) = (across.clamp(1, 8), down.clamp(1, 8));
    (0..down)
        .flat_map(|j| {
            (0..across).map(move |i| {
                [
                    i as f32 / across as f32,
                    j as f32 / down as f32,
                    (i + 1) as f32 / across as f32,
                    (j + 1) as f32 / down as f32,
                ]
            })
        })
        .collect()
}

/// The particle system an effect shader births over the skin: its
/// texture (and palette, when its flags say the texture is greyscale),
/// blend, life, speed along the normal, velocity and acceleration, size
/// and colour over the life, rotation and atlas. `None` without a
/// particle texture or with the "no particle shader" flag. Variations are
/// full ranges centred on the value (as for NIF emitters).
pub fn particle_def(
    texture: Option<String>,
    palette: Option<String>,
    d: &EffectShaderData,
) -> Option<ParticleDef> {
    if d.flags & efsh_flags::NO_PARTICLE_SHADER != 0 {
        return None;
    }
    let texture = texture?;
    let p: &ParticleShaderData = &d.particle;
    let to_palette_color = d.flags & efsh_flags::PARTICLE_GREYSCALE_COLOR != 0;
    let to_palette_alpha = d.flags & efsh_flags::PARTICLE_GREYSCALE_ALPHA != 0;
    let palette = palette.filter(|_| to_palette_color || to_palette_alpha);
    let blend = AlphaBlend {
        src: particle_blend_factor(p.source_blend).unwrap_or(BlendFactor::SrcAlpha),
        dst: particle_blend_factor(p.dest_blend).unwrap_or(BlendFactor::One),
    };
    let material = sky_render::Material {
        shading: Shading::Effect,
        textures: TextureSlots {
            diffuse: Some(texture),
            ..TextureSlots::default()
        },
        alpha: AlphaState {
            blend: Some(blend),
            test: None,
            no_sort: false,
        },
        two_sided: true,
        z_write: false,
        vertex_colors: true,
        vertex_alpha: true,
        palette_color: palette.is_some() && to_palette_color,
        palette_alpha: palette.is_some() && to_palette_alpha,
        palette,
        ..sky_render::Material::default()
    };
    let key = |i: usize| {
        let [r, g, b] = p.color_keys[i].map(|c| f32::from(c) / 255.0);
        [r, g, b, p.color_alphas[i].clamp(0.0, 1.0)]
    };
    let times = p.color_times.map(|t| t.clamp(0.0, 1.0));
    let t1 = times[1].max(times[0]);
    let t2 = times[2].max(t1);
    let cells = if p.texture_count[0].saturating_mul(p.texture_count[1]) > 1 {
        atlas_cells(p.texture_count[0], p.texture_count[1])
    } else {
        Vec::new()
    };
    let subtex = if d.flags & efsh_flags::PARTICLE_ANIMATED != 0 && !cells.is_empty() {
        let a = p.animation.map(|f| f as f32);
        Some(SubTex {
            start: a[0],
            start_fudge: a[1],
            end: a[2],
            loop_start: a[3],
            frame_count: a[5],
        })
    } else if cells.len() > 1 {
        // Not animated: each particle shows one cell, chosen at random.
        Some(SubTex {
            start: 0.0,
            start_fudge: cells.len() as f32,
            end: (cells.len() - 1) as f32,
            loop_start: 0.0,
            frame_count: 0.5,
        })
    } else {
        None
    };
    let acceleration = Vec3::from(p.acceleration);
    let mut forces = Vec::new();
    if acceleration.length() > 0.0 {
        forces.push(Force::Planar {
            axis: acceleration,
            strength: acceleration.length(),
        });
    }
    let rotates = p.rotation != 0.0
        || p.rotation_variation != 0.0
        || p.rotation_speed != 0.0
        || p.rotation_speed_variation != 0.0;
    let desc = ParticleSystemDesc {
        name: None,
        frame: Mat4::IDENTITY,
        world_space: true,
        max: 256,
        material,
        emitters: vec![EmitterDesc {
            name: None,
            volume: Volume::Surface(Vec::new()),
            frame: Mat4::IDENTITY,
            speed: p.speed_along_normal,
            speed_variation: p.speed_along_normal_variation,
            declination: 0.0,
            declination_variation: 0.0,
            planar_angle: 0.0,
            planar_angle_variation: 0.0,
            color: [1.0; 4],
            radius: 1.0,
            radius_variation: 0.0,
            life_span: p.lifetime,
            life_span_variation: p.lifetime_variation,
            birth_rate: Track::Const(0.0),
            active: Track::Const(true),
            velocity: Vec3::from(p.velocity),
            direction_accel: p.acceleration_along_normal,
        }],
        forces,
        color: Some(SimpleColor {
            fade_in: 0.0,
            fade_out: 1.0,
            color1_end: times[0],
            color2_start: t1,
            color2_end: t1,
            colors: [key(0), key(1), key(2)],
            color3_at: t2,
        }),
        scales: (0..=8)
            .map(|i| scale_over_life(p.scale_keys, p.scale_times, i as f32 / 8.0))
            .collect(),
        rotation: rotates.then_some((
            [
                p.rotation.to_radians(),
                p.rotation_variation.to_radians(),
                p.rotation_speed.to_radians(),
                p.rotation_speed_variation.to_radians(),
            ],
            true,
        )),
        cells,
        subtex,
    };
    Some(ParticleDef {
        desc: Arc::new(desc),
        birth: p.birth,
        offset: p.birth_offset,
    })
}

/// The fill colour `t` seconds in: the keys at their times (seconds),
/// each scaled by its scale, blended between, held past the ends; times
/// all 0 hold key 1. 0..=1 per channel, before the colour scale.
pub fn fill_color(d: &EffectShaderData, t: f32) -> [f32; 3] {
    let key = |i: usize| {
        let s = if d.fill_color_scales[i] > 0.0 {
            d.fill_color_scales[i]
        } else {
            1.0
        };
        d.fill_colors[i].map(|c| f32::from(c) / 255.0 * s)
    };
    let times = d.fill_color_times;
    if times.iter().all(|x| *x <= 0.0) || t <= times[0] {
        return key(0);
    }
    for i in 0..2 {
        if t <= times[i + 1] {
            let span = times[i + 1] - times[i];
            let u = if span > 0.0 {
                (t - times[i]) / span
            } else {
                1.0
            };
            let (a, b) = (key(i), key(i + 1));
            return [0, 1, 2].map(|c| a[c] + (b[c] - a[c]) * u);
        }
    }
    key(2)
}

/// The membrane of `def` `t` seconds after it started, `left` seconds
/// before its effect ends (None: it lasts): the fill and edge alphas by
/// their curves, faded to nothing over the fill's fade-out time as the
/// effect ends (unverified: the original's end fade), the fill colour
/// keys and the edge colour times the colour scale. The texture scroll
/// is the fill's speed × `t`. None once it shows nothing.
pub fn membrane_at(def: &MembraneDef, t: f32, left: Option<f32>) -> Option<(Membrane, [f32; 2])> {
    let d = &def.data;
    let mut end = 1.0;
    if let Some(left) = left {
        let fade = d.fill_alpha.fade_out.max(0.1);
        end = (left / fade).clamp(0.0, 1.0);
    }
    let fill_alpha = curve_alpha(&d.fill_alpha, t) * end;
    let edge_alpha = curve_alpha(&d.edge_alpha, t) * end;
    if fill_alpha <= 0.0 && edge_alpha <= 0.0 {
        return None;
    }
    let scale = if d.color_scale > 0.0 {
        d.color_scale
    } else {
        1.0
    };
    let fill = fill_color(d, t).map(|c| c * scale);
    let edge = d.edge_color.map(|c| f32::from(c) / 255.0 * scale);
    let scroll = [d.fill_scroll[0] * t, d.fill_scroll[1] * t].map(|x| x.rem_euclid(1.0));
    let holes = if def.holes.is_some() && d.holes_times[1] > d.holes_times[0] {
        let u = ((t - d.holes_times[0]) / (d.holes_times[1] - d.holes_times[0])).clamp(0.0, 1.0);
        d.holes_values[0] + (d.holes_values[1] - d.holes_values[0]) * u
    } else {
        0.0
    };
    Some((
        Membrane {
            fill_color: fill,
            fill_alpha,
            edge_color: edge,
            edge_alpha,
            edge_falloff: if d.edge_falloff > 0.0 {
                d.edge_falloff
            } else {
                1.0
            },
            holes,
            edge_inverse: d.flags & efsh_flags::EDGE_EFFECT_INVERSE != 0,
        },
        scroll,
    ))
}

/// A D3D blend mode of an `EFSH` as a blend factor.
pub fn blend_factor(mode: u32) -> Option<BlendFactor> {
    Some(match mode {
        efsh_blend::ZERO => BlendFactor::Zero,
        efsh_blend::ONE => BlendFactor::One,
        efsh_blend::SOURCE_COLOR => BlendFactor::SrcColor,
        efsh_blend::SOURCE_INVERSE_COLOR => BlendFactor::OneMinusSrcColor,
        efsh_blend::SOURCE_ALPHA => BlendFactor::SrcAlpha,
        efsh_blend::SOURCE_INVERTED_ALPHA => BlendFactor::OneMinusSrcAlpha,
        efsh_blend::DEST_ALPHA => BlendFactor::DstAlpha,
        efsh_blend::DEST_INVERTED_ALPHA => BlendFactor::OneMinusDstAlpha,
        efsh_blend::DEST_COLOR => BlendFactor::DstColor,
        efsh_blend::DEST_INVERSE_COLOR => BlendFactor::OneMinusDstColor,
        efsh_blend::SOURCE_ALPHA_SAT => BlendFactor::SrcAlphaSaturated,
        _ => return None,
    })
}

/// The material drawing `def` over an actor `t` seconds in (see
/// [`membrane_at`]). The blend is the record's source and destination
/// modes (source alpha / one when unset: additive).
pub fn membrane_material(
    def: &MembraneDef,
    t: f32,
    left: Option<f32>,
) -> Option<sky_render::Material> {
    let (m, scroll) = membrane_at(def, t, left)?;
    let d = &def.data;
    let blend = AlphaBlend {
        src: blend_factor(d.source_blend).unwrap_or(BlendFactor::SrcAlpha),
        dst: blend_factor(d.dest_blend).unwrap_or(BlendFactor::One),
    };
    let palette = def
        .palette
        .clone()
        .filter(|_| d.flags & efsh_flags::MEMBRANE_GREYSCALE_COLOR != 0);
    let mut mat =
        sky_render::Material::membrane(def.fill.clone(), palette, def.holes.clone(), blend, m);
    mat.uv_offset = scroll;
    mat.uv_scale = d.fill_scale.map(|s| if s > 0.0 { s } else { 1.0 });
    Some(mat)
}

/// Where an actor's hand art goes: in front of its chest, to its right
/// (`right`) or left, facing where it faces.
pub fn hand_transform(feet: Vec3, yaw: f32, height: f32, right: bool) -> Mat4 {
    let forward = Vec3::new(yaw.cos(), yaw.sin(), 0.0);
    let side = Vec3::new(yaw.sin(), -yaw.cos(), 0.0) * if right { 1.0 } else { -1.0 };
    let at = feet + Vec3::Z * height * 0.6 + forward * 30.0 + side * 22.0;
    Mat4::from_rotation_translation(Quat::from_rotation_z(yaw), at)
}

/// Where the player's hand art goes in front of the camera at `eye`
/// looking along `forward`.
pub fn first_person_hand(eye: Vec3, forward: Vec3, right: bool) -> Mat4 {
    let f = forward.normalize_or(Vec3::X);
    let flat = Vec3::new(f.x, f.y, 0.0).normalize_or(Vec3::X);
    let side = Vec3::new(flat.y, -flat.x, 0.0) * if right { 1.0 } else { -1.0 };
    let at = eye + f * 45.0 + side * 20.0 - Vec3::Z * 22.0;
    Mat4::from_rotation_translation(Quat::from_rotation_z(flat.y.atan2(flat.x)), at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ice() -> AddonDef {
        // Vanilla's FrostIceFormFXShader02: 0.5 to 0.25 over 0.15 s in and
        // 1.55 s out, fading out over 1.55 s.
        AddonDef {
            models: vec![("meshes/a.nif".into(), 100), ("meshes/b.nif".into(), 25)],
            fade_in: 0.0,
            fade_out: 1.55,
            scale_start: 0.5,
            scale_end: 0.25,
            scale_in: 0.15,
            scale_out: 1.55,
        }
    }

    #[test]
    fn an_addon_grows_to_its_size_then_shrinks_to_its_end_scale_as_the_shader_ends() {
        let d = ice();
        assert_eq!(addon_scale(&d, 0.0, None), 0.5);
        assert!((addon_scale(&d, 0.075, None) - 0.75).abs() < 1e-6);
        assert_eq!(addon_scale(&d, 0.15, None), 1.0);
        assert_eq!(addon_scale(&d, 9.0, None), 1.0, "it lasts");
        // More time left than the scale out: still whole.
        assert_eq!(addon_scale(&d, 5.0, Some(3.0)), 1.0);
        // Half way through the scale out: half way to the end scale.
        assert!((addon_scale(&d, 5.0, Some(0.775)) - 0.625).abs() < 1e-6);
        assert!((addon_scale(&d, 5.0, Some(0.0)) - 0.25).abs() < 1e-6);
        // No scale in: whole at once; nonsense: whole.
        let flat = AddonDef {
            scale_in: 0.0,
            scale_out: 0.0,
            ..ice()
        };
        assert_eq!(addon_scale(&flat, 0.0, Some(0.0)), 1.0);
        let bad = AddonDef {
            scale_start: f32::NAN,
            scale_end: f32::INFINITY,
            ..ice()
        };
        assert!(addon_scale(&bad, 0.0, Some(0.0)).is_finite());
    }

    #[test]
    fn an_addon_fades_in_and_out_with_its_shader() {
        let d = AddonDef {
            fade_in: 0.2,
            fade_out: 0.5,
            ..ice()
        };
        assert_eq!(addon_fade(&d, 0.0, None), 0.0);
        assert!((addon_fade(&d, 0.1, None) - 0.5).abs() < 1e-6);
        assert_eq!(addon_fade(&d, 3.0, None), 1.0);
        assert!((addon_fade(&d, 3.0, Some(0.25)) - 0.5).abs() < 1e-6);
        assert_eq!(addon_fade(&d, 3.0, Some(0.0)), 0.0);
        // A shader without a fade out ends at once; without a fade in
        // starts whole.
        let hard = AddonDef {
            fade_in: 0.0,
            fade_out: 0.0,
            ..ice()
        };
        assert_eq!(addon_fade(&hard, 0.0, Some(0.1)), 1.0);
        assert_eq!(addon_fade(&hard, 0.0, Some(0.0)), 0.0);
    }

    #[test]
    fn addon_pieces_follow_their_chances_and_the_same_actor_gets_the_same() {
        let d = AddonDef {
            models: (0..200)
                .map(|i| (format!("m{i}.nif"), if i < 100 { 100 } else { 10 }))
                .collect(),
            ..ice()
        };
        let p = addon_pieces(&d, 0x1234);
        assert_eq!(p, addon_pieces(&d, 0x1234), "stable per actor");
        // Every sure one, and about a tenth of the rest.
        assert!((0..100).all(|i| p.contains(&format!("m{i}.nif"))));
        let extra = p.len() - 100;
        assert!((2..=40).contains(&extra), "{extra} of 100 at 10 %");
        assert_ne!(p, addon_pieces(&d, 0x9999), "another actor, another draw");
        // None at 0 %.
        let none = AddonDef {
            models: vec![("a.nif".into(), 0)],
            ..ice()
        };
        assert!(addon_pieces(&none, 1).is_empty());
    }

    #[test]
    fn impacts_are_tried_most_named_first() {
        assert_eq!(by_count([5, 7, 7, 5, 7, 9]), vec![7, 5, 9]);
        assert_eq!(by_count([5, 7]), vec![5, 7]);
        assert!(by_count([]).is_empty());
    }

    fn curve() -> AlphaCurve {
        AlphaCurve {
            fade_in: 1.0,
            full: 2.0,
            fade_out: 1.0,
            persistent_ratio: 0.25,
            pulse_amplitude: 0.0,
            pulse_frequency: 0.0,
            full_ratio: 0.8,
        }
    }

    #[test]
    fn an_efsh_curve_fades_in_holds_and_settles() {
        let c = curve();
        assert_eq!(curve_alpha(&c, 0.0), 0.0);
        assert!((curve_alpha(&c, 0.5) - 0.4).abs() < 1e-6);
        assert!((curve_alpha(&c, 2.0) - 0.8).abs() < 1e-6);
        assert!((curve_alpha(&c, 3.5) - 0.525).abs() < 1e-6);
        assert!((curve_alpha(&c, 100.0) - 0.25).abs() < 1e-6);
        assert_eq!(curve_length(&c), 4.0);
        // An unset full ratio is full; a pulse rides on it, clamped.
        let p = AlphaCurve {
            full_ratio: 0.0,
            pulse_amplitude: 0.5,
            pulse_frequency: 1.0,
            ..c
        };
        assert!((curve_alpha(&p, 1.25) - 1.0).abs() < 1e-6, "clamped high");
        assert!((curve_alpha(&p, 1.75) - 0.5).abs() < 1e-5);
        // No fade in: full at once.
        let instant = AlphaCurve { fade_in: 0.0, ..c };
        assert!((curve_alpha(&instant, 0.0) - 0.8).abs() < 1e-6);
    }

    fn def() -> MembraneDef {
        let mut data = EffectShaderData {
            fill_alpha: curve(),
            edge_alpha: curve(),
            fill_scroll: [0.5, 0.0],
            edge_color: [255, 128, 0],
            edge_falloff: 2.0,
            color_scale: 1.0,
            source_blend: efsh_blend::SOURCE_ALPHA,
            dest_blend: efsh_blend::ONE,
            ..EffectShaderData::default()
        };
        data.fill_colors = [[255, 0, 0], [0, 255, 0], [0, 0, 255]];
        data.fill_color_times = [0.0, 1.0, 2.0];
        data.fill_color_scales = [1.0, 1.0, 0.5];
        MembraneDef {
            edid: "Test".into(),
            fill: Some("textures/effects/fill.dds".into()),
            palette: None,
            holes: None,
            data,
        }
    }

    #[test]
    fn fill_colours_blend_between_their_keys() {
        let d = def();
        assert_eq!(fill_color(&d.data, 0.0), [1.0, 0.0, 0.0]);
        let mid = fill_color(&d.data, 0.5);
        assert!((mid[0] - 0.5).abs() < 1e-6 && (mid[1] - 0.5).abs() < 1e-6);
        assert_eq!(fill_color(&d.data, 5.0), [0.0, 0.0, 0.5], "key 3, scaled");
    }

    #[test]
    fn a_membrane_fades_with_its_effect_and_scrolls() {
        let d = def();
        let (m, scroll) = membrane_at(&d, 2.0, None).unwrap();
        assert!((m.fill_alpha - 0.8).abs() < 1e-6);
        assert_eq!(m.edge_color, [1.0, 128.0 / 255.0, 0.0]);
        assert_eq!(m.edge_falloff, 2.0);
        assert_eq!(scroll, [0.0, 0.0], "0.5 a second, wrapped");
        let (_, scroll) = membrane_at(&d, 2.5, None).unwrap();
        assert!((scroll[0] - 0.25).abs() < 1e-6);
        // Half the fade-out time left: half the alpha.
        let (end, _) = membrane_at(&d, 2.0, Some(0.5)).unwrap();
        assert!((end.fill_alpha - 0.4).abs() < 1e-6);
        assert!(membrane_at(&d, 2.0, Some(0.0)).is_none(), "gone at the end");
        assert!(membrane_at(&d, 0.0, None).is_none(), "nothing yet");
        let mat = membrane_material(&d, 2.0, None).unwrap();
        let blend = mat.alpha.blend.unwrap();
        assert_eq!(
            (blend.src, blend.dst),
            (BlendFactor::SrcAlpha, BlendFactor::One)
        );
        assert!(!mat.z_write);
        assert_eq!(
            mat.textures.diffuse.as_deref(),
            Some("textures/effects/fill.dds")
        );
    }

    #[test]
    fn hand_art_hangs_from_the_magic_node_else_the_hand() {
        let at = |x: f32| Mat4::from_translation(Vec3::X * x);
        let both = |n: &str| match n {
            "npc r magicnode [rmag]" => Some(at(1.0)),
            "npc r hand [rhnd]" => Some(at(2.0)),
            _ => None,
        };
        assert_eq!(hand_node(both, true), Some(at(1.0)));
        let hand_only = |n: &str| (n == "npc l hand [lhnd]").then(|| at(3.0));
        assert_eq!(hand_node(hand_only, false), Some(at(3.0)));
        assert_eq!(hand_node(|_| None, true), None);
        assert_eq!(blend_factor(99), None);
        assert_eq!(blend_factor(efsh_blend::ONE), Some(BlendFactor::One));
    }

    #[test]
    fn hands_are_in_front_and_to_their_side() {
        let m = hand_transform(Vec3::ZERO, 0.0, 128.0, true);
        let at = m.w_axis.truncate();
        assert!(at.x > 0.0, "in front: {at}");
        assert!(at.y < 0.0, "the right of one facing +x is -y: {at}");
        let left = hand_transform(Vec3::ZERO, 0.0, 128.0, false).w_axis;
        assert!(left.y > 0.0);
        let fp = first_person_hand(Vec3::new(0.0, 0.0, 120.0), Vec3::X, false).w_axis;
        assert!(fp.x > 0.0 && fp.y > 0.0 && fp.z < 120.0, "{fp}");
    }

    /// Flames' shader as the masters have it (`FireFXShader`).
    fn flames() -> EffectShaderData {
        let mut d = EffectShaderData {
            flags: efsh_flags::PARTICLE_GREYSCALE_COLOR | efsh_flags::PARTICLE_GREYSCALE_ALPHA | 6,
            ..EffectShaderData::default()
        };
        let p = &mut d.particle;
        p.source_blend = efsh_blend::SOURCE_ALPHA;
        p.dest_blend = efsh_blend::DEST_INVERTED_ALPHA;
        p.birth = AlphaCurve {
            fade_in: 0.25,
            full: 0.1,
            fade_out: 0.5,
            persistent_ratio: 70.0,
            full_ratio: 90.0,
            ..AlphaCurve::default()
        };
        p.lifetime = 0.4;
        p.lifetime_variation = 0.1;
        p.speed_along_normal = 10.0;
        p.acceleration_along_normal = -10.0;
        p.velocity = [0.0, 0.0, 122.0];
        p.acceleration = [0.0, 0.0, 200.0];
        p.scale_keys = [12.0, 26.0];
        p.scale_times = [0.1, 1.0];
        p.color_keys = [[0, 0, 0], [40, 40, 40], [0, 0, 0]];
        p.color_alphas = [0.0, 1.0, 0.8];
        p.color_times = [0.0, 0.15, 0.5];
        p.rotation_variation = 5.0;
        p.rotation_speed = 80.0;
        p.texture_count = [4, 2];
        d
    }

    #[test]
    fn a_particle_shader_becomes_a_system_born_over_the_skin() {
        let tex = || Some("textures/effects/fxfireatlas02.dds".to_owned());
        let pal = || Some("textures/effects/gradients/gradfireexplosion.dds".to_owned());
        let def = particle_def(tex(), pal(), &flames()).unwrap();
        let d = &def.desc;
        assert!(d.world_space && d.material.palette_color && d.material.palette_alpha);
        assert!(d.material.palette.is_some());
        assert!(!d.material.z_write && d.material.two_sided);
        let b = d.material.alpha.blend.unwrap();
        // Over an opaque frame, destination inverted alpha is "add".
        assert_eq!((b.src, b.dst), (BlendFactor::SrcAlpha, BlendFactor::One));
        assert_eq!(
            particle_blend_factor(efsh_blend::DEST_ALPHA),
            Some(BlendFactor::Zero)
        );
        assert_eq!(
            particle_blend_factor(efsh_blend::DEST_COLOR),
            Some(BlendFactor::DstColor)
        );
        let e = &d.emitters[0];
        assert!(matches!(&e.volume, Volume::Surface(_)));
        assert_eq!(
            (e.speed, e.direction_accel, e.life_span),
            (10.0, -10.0, 0.4)
        );
        assert_eq!(e.velocity, Vec3::new(0.0, 0.0, 122.0));
        assert_eq!(
            d.forces,
            [Force::Planar {
                axis: Vec3::new(0.0, 0.0, 200.0),
                strength: 200.0
            }]
        );
        // 4 x 2 atlas, each particle on one cell.
        assert_eq!(d.cells.len(), 8);
        assert_eq!(d.cells[5], [0.25, 0.5, 0.5, 1.0]);
        assert_eq!(d.subtex.map(|s| s.start_fudge), Some(8.0));
        // Size: the first key to its time, then up to the second.
        assert_eq!(d.scale_at(0.0), 12.0);
        assert_eq!(d.scale_at(1.0), 26.0);
        assert!(d.scale_at(0.55) > 18.0 && d.scale_at(0.55) < 20.0);
        // Colour: black and clear, then grey and full by 0.15, held at
        // black 0.8 from 0.5 on.
        let c = d.color.unwrap();
        assert_eq!(c.at(0.0)[3], 0.0);
        assert!((c.at(0.15)[3] - 1.0).abs() < 1e-5);
        assert!((c.at(0.5)[3] - 0.8).abs() < 1e-5);
        assert!((c.at(0.9)[3] - 0.8).abs() < 1e-5);
        assert_eq!(def.birth.full_ratio, 90.0);
    }

    #[test]
    fn a_shader_without_a_particle_texture_or_with_the_flag_births_none() {
        let d = flames();
        assert!(particle_def(None, None, &d).is_none());
        let off = EffectShaderData {
            flags: efsh_flags::NO_PARTICLE_SHADER,
            ..d
        };
        assert!(particle_def(Some("textures/a.dds".into()), None, &off).is_none());
        // A palette only counts when a greyscale flag asks for it.
        let plain = EffectShaderData { flags: 0, ..d };
        let def = particle_def(
            Some("textures/a.dds".into()),
            Some("textures/p.dds".into()),
            &plain,
        )
        .unwrap();
        assert!(def.desc.material.palette.is_none());
    }

    #[test]
    fn the_birth_rate_ramps_holds_and_settles() {
        let c = flames().particle.birth;
        assert_eq!(birth_rate(&c, 0.0), 0.0);
        assert!((birth_rate(&c, 0.125) - 45.0).abs() < 1e-4);
        assert_eq!(birth_rate(&c, 0.3), 90.0);
        assert!((birth_rate(&c, 0.6) - 80.0).abs() < 1e-3);
        assert_eq!(birth_rate(&c, 10.0), 70.0);
        // Hostile values are no births.
        let bad = AlphaCurve {
            full_ratio: f32::NAN,
            fade_in: 0.0,
            ..c
        };
        assert_eq!(birth_rate(&bad, 0.0), 0.0);
        let neg = AlphaCurve {
            persistent_ratio: -5.0,
            ..c
        };
        assert_eq!(birth_rate(&neg, 100.0), 0.0);
    }

    #[test]
    fn hostile_atlas_counts_neither_overflow_nor_drop_the_atlas() {
        let tex = || Some("textures/effects/fxfireatlas02.dds".to_owned());
        let mut d = flames();
        for (counts, cells) in [
            ([0x10000, 0x10000], 64),
            ([u32::MAX, u32::MAX], 64),
            ([u32::MAX, 1], 8),
            ([0, u32::MAX], 0),
            ([1, 1], 0),
        ] {
            d.particle.texture_count = counts;
            let def = particle_def(tex(), None, &d).unwrap();
            assert_eq!(def.desc.cells.len(), cells, "{counts:?}");
        }
    }

    #[test]
    fn the_atlas_is_cut_row_by_row_and_capped() {
        assert_eq!(atlas_cells(2, 2)[1], [0.5, 0.0, 1.0, 0.5]);
        assert_eq!(atlas_cells(2, 2)[2], [0.0, 0.5, 0.5, 1.0]);
        assert_eq!(atlas_cells(u32::MAX, u32::MAX).len(), 64);
    }
}
