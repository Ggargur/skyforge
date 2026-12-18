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
//! target's skin as a membrane ([`membrane_at`]); its particle shader
//! and addon models are not drawn.

use std::collections::HashMap;
use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};
use sky_loadorder::GlobalFormId;
use sky_records::shout::{AlphaCurve, EffectShaderData, efsh_blend, efsh_flags};
use sky_records::{Arto, Efsh, Expl, RecordView};
use sky_render::material::{AlphaBlend, BlendFactor, Membrane};
use sky_world::World;

/// A light's colour (0..=1) and radius (units).
pub type SpellLight = (Vec3, f32);

/// The art and lights read so far.
#[derive(Debug, Default)]
pub struct SpellArt {
    models: HashMap<GlobalFormId, Option<String>>,
    lights: HashMap<GlobalFormId, Option<SpellLight>>,
    shaders: HashMap<GlobalFormId, Option<Arc<MembraneDef>>>,
    explosions: HashMap<GlobalFormId, Option<ExplosionDef>>,
    impacts: HashMap<GlobalFormId, Option<String>>,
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
}
