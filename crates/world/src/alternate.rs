//! Alternate textures of a base record's world model (`MODS`): which of the
//! model's shapes draw with which texture set (`TXST`), resolved.
//!
//! Skyrim's placed references carry no texture override of their own (no
//! `REFR` subrecord names a texture set; Fallout 4's `XMSP` material swaps
//! have no Skyrim counterpart), so a reference draws its base's alternate
//! textures. Vanilla makes many bases of one mesh this way
//! (`MountainTrim01RiverbedEdge01`, `RockPileL04SnowRocks01_LightSN`...).

use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_records::{RecordBody, RecordView, Txst, world_model_alternates};

use crate::exterior::normalize_texture_path;
use crate::index::World;

/// `TXST` `DNAM` flag: "No Specular Map".
pub const TXST_NO_SPECULAR: u16 = 0x01;
/// `TXST` `DNAM` flag: "Facegen Textures".
pub const TXST_FACEGEN: u16 = 0x02;
/// `TXST` `DNAM` flag: "Has Model Space Normal Map".
pub const TXST_MODEL_SPACE_NORMALS: u16 = 0x04;

/// A texture set (`TXST`), reduced to what a shape draws with.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TextureSet {
    /// `TX00..TX07`, normalised (`textures/...`), in record order: color,
    /// normal, environment mask, glow, height, environment, multilayer,
    /// backlight.
    pub textures: [Option<String>; 8],
    /// `DNAM` flags ([`TXST_NO_SPECULAR`], ...).
    pub flags: u16,
}

/// One entry of a base record's alternate textures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapeTextures {
    /// The shape's NIF name ("3D name"), as stored.
    pub shape: String,
    /// The shape's place among the model's shapes ("3D index").
    pub index: u32,
    /// The texture set, resolved through the base's plugin.
    pub texture_set: GlobalFormId,
    /// `None` when `texture_set` is not a `TXST` of the load order.
    pub set: Option<TextureSet>,
}

impl World<'_> {
    /// The alternate textures of base `base`'s world model, in record
    /// order, each with its texture set when that resolves. Empty for a
    /// base without any (or one that does not decode).
    pub fn alternate_textures(&self, base: GlobalFormId) -> Vec<ShapeTextures> {
        let Some(&loc) = self.records.get(&base) else {
            return Vec::new();
        };
        let Ok(rec) = self.record_at(loc) else {
            return Vec::new();
        };
        let Ok(body) = RecordBody::new(&rec) else {
            return Vec::new();
        };
        let Ok(list) = world_model_alternates(&body) else {
            return Vec::new();
        };
        list.into_iter()
            .map(|t| {
                let id = self
                    .order
                    .resolve(loc.plugin as usize, t.texture_set.raw())
                    .unwrap_or(GlobalFormId::NULL);
                ShapeTextures {
                    shape: t.name.into_owned(),
                    index: t.index,
                    texture_set: id,
                    set: self.texture_set(id),
                }
            })
            .collect()
    }

    /// The `TXST` `id`, reduced; `None` when it is missing or another
    /// record type.
    pub fn texture_set(&self, id: GlobalFormId) -> Option<TextureSet> {
        let rec = self.record(id)?.ok()?;
        if &rec.signature().0 != b"TXST" {
            return None;
        }
        let body = RecordBody::new(&rec).ok()?;
        let t = Txst::decode(&body, false).ok()?;
        Some(TextureSet {
            textures: std::array::from_fn(|i| {
                t.textures[i]
                    .as_deref()
                    .filter(|p| !p.trim().is_empty())
                    .map(normalize_texture_path)
            }),
            flags: t.flags.unwrap_or(0),
        })
    }

    /// [`World::alternate_textures`] as an instance carries them
    /// ([`crate::Instance::alternate`]): the entries whose texture set
    /// resolves; `None` when there are none.
    pub fn instance_alternates(&self, base: GlobalFormId) -> Option<Arc<[ShapeTextures]>> {
        let list: Vec<ShapeTextures> = self
            .alternate_textures(base)
            .into_iter()
            .filter(|t| t.set.is_some())
            .collect();
        (!list.is_empty()).then(|| list.into())
    }
}
