//! The tint layers of a head: skin tone, war paint, dirt and make-up.
//!
//! A race lists them per sex, each a mask texture with the colours offered
//! for it (`RACE` `TINI`, `TINT`, `TINP`, `TIND`, `TINC`, `TINV`, `TIRS`);
//! an `NPC_` holds the ones it wears (`TINI`, `TINC`, `TINV`), by xEdit's
//! definitions. The face tint map is painted over mid grey, layer by layer
//! in the race's order, each mask's red channel times the value over the
//! colour, and `QNAM` is the skin tone layer painted so over mid grey.
//!
//! Measured on the game's data: every `NPC_` of `Skyrim.esm` with its own
//! traits and a skin tone layer (1851) has that `QNAM` to one level of 255, and the paint so
//! comes out like the exported FaceGen tint textures of the ten playable
//! races (`crates/game/tests/it/face_tint_real.rs`). A skin tone layer the
//! record does not list is its `QNAM` at full.
//!
//! TODO(unverified): that the layers without a mask type (tattoos,
//! freckles) are offered with the war paint, and that the menu offers one
//! paint, one dirt and one colour per other layer.

use sky_loadorder::GlobalFormId;

use crate::actors::{ActorRecords, Form};

/// `TINP` mask types (xEdit) the menu tells apart.
pub const NO_KIND: u16 = 0;
pub const SKIN_TONE: u16 = 6;
pub const WAR_PAINT: u16 = 7;
pub const DIRT: u16 = 14;
/// The mid grey the layers are painted over.
pub const BASE: f32 = 127.5;
/// Layers of a sex, and colours of a layer, taken at most (modded lists).
pub const MAX_LAYERS: usize = 128;
pub const MAX_PRESETS: usize = 256;

/// A colour offered for a layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TintPreset {
    /// The `CLFM` it is.
    pub color: GlobalFormId,
    pub rgb: [u8; 3],
    /// Percent.
    pub value: u8,
}

/// A race's tint layer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TintLayer {
    pub index: u16,
    pub kind: u16,
    /// Normalised path of the mask.
    pub mask: String,
    /// `TIND`: the default colour.
    pub default: Option<GlobalFormId>,
    pub presets: Vec<TintPreset>,
}

/// A layer an `NPC_` wears.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NpcTint {
    pub index: u16,
    pub rgb: [u8; 3],
    /// Percent.
    pub value: u8,
}

/// What the player chose for one layer: a preset of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TintChoice {
    pub layer: u16,
    pub color: GlobalFormId,
    /// Percent; 0 is the layer chosen off.
    pub value: u8,
}

/// One mask painted with one colour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paint {
    pub mask: String,
    pub rgb: [u8; 3],
    pub value: u8,
}

/// A slider of character creation over the layers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TintSlot {
    /// The colour of the layer of this mask type.
    Color(u16),
    /// Which war paint, the first place none.
    Paint,
    PaintColor,
    Dirt,
    DirtColor,
}

/// The layers that exclude each other.
fn group(kind: u16) -> u16 {
    if kind == NO_KIND { WAR_PAINT } else { kind }
}

/// The layers and `QNAM` of an `NPC_`.
#[derive(Debug, Clone, Copy)]
pub struct Record<'a> {
    pub tints: &'a [NpcTint],
    pub qnam: Option<[f32; 3]>,
}

/// A race's `layers` with their colours read (`CLFM`); one that is gone is
/// not offered. Apart from the race's record, which every actor reads:
/// there are hundreds of colours.
pub fn colored(db: &(impl ActorRecords + ?Sized), layers: &[TintLayer]) -> Vec<TintLayer> {
    let rgb = |id| match db.form(id) {
        Some(Form::Color(c)) => Some(c.map(|x| (x * 255.0).round().clamp(0.0, 255.0) as u8)),
        _ => None,
    };
    let read = |p: &TintPreset| {
        Some(TintPreset {
            rgb: rgb(p.color)?,
            ..*p
        })
    };
    (layers.iter())
        .map(|l| TintLayer {
            presets: l.presets.iter().filter_map(read).collect(),
            mask: l.mask.clone(),
            ..*l
        })
        .collect()
}

/// The head of one sex of a race, with what is worn on it.
pub struct Face<'a> {
    pub layers: &'a [TintLayer],
    /// The record's layers and `QNAM`, when the record is of this race and
    /// sex: what it does not list is then not painted. Without one the
    /// race's defaults are.
    pub own: Option<Record<'a>>,
    pub chosen: &'a [TintChoice],
}

impl Face<'_> {
    /// The choice for `layer`, when the race still offers that colour.
    fn chosen_for(&self, layer: &TintLayer) -> Option<TintPreset> {
        let c = self.chosen.iter().find(|c| c.layer == layer.index)?;
        let same = |p: &&TintPreset| p.color == c.color;
        let preset = (layer.presets.iter().filter(same))
            .find(|p| p.value == c.value)
            .or_else(|| (c.value == 0).then(|| layer.presets.iter().find(same))?)?;
        Some(TintPreset {
            value: c.value,
            ..*preset
        })
    }

    /// The colour and value `layer` is painted with.
    pub fn worn(&self, layer: &TintLayer) -> ([u8; 3], u8) {
        if let Some(p) = self.chosen_for(layer) {
            return (p.rgb, p.value);
        }
        // Another paint or dirt chosen takes this one off. A new colour for
        // the first the record wears is not another: some presets wear more.
        let same = || (self.layers.iter()).filter(|l| group(l.kind) == group(layer.kind));
        let replaced = matches!(group(layer.kind), WAR_PAINT | DIRT) && {
            let worn =
                |i| (self.own).is_some_and(|o| o.tints.iter().any(|t| t.index == i && t.value > 0));
            let first = same().map(|l| l.index).find(|&i| worn(i));
            same().any(|l| {
                (self.chosen_for(l)).is_some_and(|p| p.value == 0 || first != Some(l.index))
            })
        };
        if replaced {
            return ([0; 3], 0);
        }
        if let Some(own) = self.own {
            if let Some(t) = own.tints.iter().find(|t| t.index == layer.index) {
                return (t.rgb, t.value);
            }
            let qnam = own.qnam.filter(|q| q.iter().all(|x| x.is_finite()));
            match qnam.filter(|_| layer.kind == SKIN_TONE) {
                Some(q) => return (q.map(|x| (x * 255.0).round().clamp(0.0, 255.0) as u8), 100),
                None if layer.kind != SKIN_TONE => return ([0; 3], 0),
                None => {}
            }
        }
        (layer.presets.iter())
            .find(|p| Some(p.color) == layer.default)
            .map_or(([0; 3], 0), |p| (p.rgb, p.value))
    }

    /// What is painted, in order.
    pub fn paint(&self) -> Vec<Paint> {
        (self.layers.iter())
            .filter_map(|l| {
                let (rgb, value) = self.worn(l);
                (value > 0 && !l.mask.is_empty()).then(|| Paint {
                    mask: l.mask.clone(),
                    rgb,
                    value,
                })
            })
            .collect()
    }

    /// The skin tone as `QNAM` holds it: the body's, and the hands'.
    pub fn skin_tone(&self) -> Option<[f32; 3]> {
        let (rgb, value) = self.worn(self.layers.iter().find(|l| l.kind == SKIN_TONE)?);
        let part = f32::from(value) / 100.0;
        Some(rgb.map(|x| (BASE + (f32::from(x) - BASE) * part) / 255.0))
    }

    /// The paint or dirt layers, and the worn one's place after "none".
    fn masks(&self, kind: u16) -> (Vec<&TintLayer>, usize) {
        let layers: Vec<_> = self
            .layers
            .iter()
            .filter(|l| group(l.kind) == kind)
            .collect();
        let at = layers.iter().position(|l| self.worn(l).1 > 0);
        (layers, at.map_or(0, |i| i + 1))
    }

    /// The colours a slot walks: the layer and those of its presets.
    fn colors(&self, slot: TintSlot) -> Option<(&TintLayer, Vec<TintPreset>)> {
        let (layer, all) = match slot {
            TintSlot::Color(kind) => (self.layers.iter().find(|l| l.kind == kind)?, true),
            TintSlot::PaintColor | TintSlot::DirtColor => {
                let kind = if slot == TintSlot::DirtColor {
                    DIRT
                } else {
                    WAR_PAINT
                };
                let (layers, at) = self.masks(kind);
                (*layers.get(at.checked_sub(1)?)?, false)
            }
            TintSlot::Paint | TintSlot::Dirt => return None,
        };
        let presets = (layer.presets.iter()).filter(|p| all || p.value > 0);
        Some((layer, presets.copied().collect()))
    }

    /// The places of `slot` and the worn one's.
    pub fn slider(&self, slot: TintSlot) -> Option<(usize, usize)> {
        match slot {
            TintSlot::Paint | TintSlot::Dirt => {
                let kind = if slot == TintSlot::Dirt {
                    DIRT
                } else {
                    WAR_PAINT
                };
                let (layers, at) = self.masks(kind);
                (!layers.is_empty()).then_some((layers.len() + 1, at))
            }
            _ => {
                let (layer, presets) = self.colors(slot)?;
                let (rgb, value) = self.worn(layer);
                // The nearest, for a colour no preset is.
                let at = (0..presets.len()).min_by_key(|&i| {
                    let p = presets[i];
                    let far: u32 = (0..3).map(|c| u32::from(p.rgb[c].abs_diff(rgb[c]))).sum();
                    (far, p.value.abs_diff(value))
                })?;
                Some((presets.len(), at))
            }
        }
    }

    /// The choices after `slot` is moved to `at`.
    pub fn choose(&self, slot: TintSlot, at: usize) -> Option<Vec<TintChoice>> {
        let (layer, preset, value) = match slot {
            TintSlot::Paint | TintSlot::Dirt => {
                let kind = if slot == TintSlot::Dirt {
                    DIRT
                } else {
                    WAR_PAINT
                };
                let (layers, was) = self.masks(kind);
                let layer = *layers.get(at.saturating_sub(1))?;
                // The colour stays through a change of paint where it can.
                let had = (was.checked_sub(1)).map(|i| self.worn(layers[i]).0);
                let offered = || layer.presets.iter().filter(|p| p.value > 0);
                let preset =
                    (offered().find(|p| Some(p.rgb) == had)).or_else(|| offered().next())?;
                let value = if at == 0 { 0 } else { preset.value };
                (layer, *preset, value)
            }
            _ => {
                let (layer, presets) = self.colors(slot)?;
                let preset = *presets.get(at)?;
                (layer, preset, preset.value)
            }
        };
        // One choice per layer index, also where a modded race has an index
        // twice: a save refuses two.
        let kept = |c: &&TintChoice| {
            c.layer != layer.index
                && (self.layers.iter())
                    .any(|l| l.index == c.layer && group(l.kind) != group(layer.kind))
        };
        let mut chosen: Vec<_> = self.chosen.iter().filter(kept).copied().collect();
        chosen.push(TintChoice {
            layer: layer.index,
            color: preset.color,
            value,
        });
        Some(chosen)
    }
}

#[cfg(test)]
#[path = "tints_tests.rs"]
mod tests;
