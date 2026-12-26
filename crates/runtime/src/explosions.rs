//! What an explosion (`EXPL`) does where it goes off (CK wiki,
//! "Explosion", <https://ck.uesp.net/wiki/Explosion>; the fields are
//! xEdit's). Who sets one off and what reaches whom is the combat's.
//! Of the placed object only a hazard is used. Not read: the chained
//! projectile and the vertical offset (units, by the page).
//!
//! A hazard (`HAZD`; CK wiki, "Hazard",
//! <https://ck.uesp.net/wiki/Hazard>) is what stays behind: burning oil,
//! the flames of a fire plate. TODO(unverified): its radius is taken as
//! feet, as a spell's area is (the 4 of the burning oil against its
//! object bounds of 80 units either way).

use std::sync::Arc;

use sky_esp::Subrecords;
use sky_loadorder::GlobalFormId;
use sky_records::RecordView;
use sky_records::field::text;
use sky_records::shout::Expl;

use crate::Runtime;
use crate::magic::MagicItem;
use crate::natives::lock;
use sky_records::magic::casting;

/// An explosion, its numbers finite and not negative.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Explosion {
    pub damage: f32,
    pub force: f32,
    /// Units.
    pub radius: f32,
    /// `expl_flags`.
    pub flags: u32,
    pub enchantment: Option<Arc<MagicItem>>,
    /// `SNDR`.
    pub sounds: [Option<GlobalFormId>; 2],
    /// The `IMAD` seen within `image_space_radius`.
    pub image_space: Option<GlobalFormId>,
    pub image_space_radius: f32,
    /// The `HAZD` it leaves.
    pub leaves: Option<GlobalFormId>,
}

/// Units in a foot.
const FEET: f32 = 21.333;
/// `HAZD` `DATA` flag (xEdit): it appears on the ground.
const DROP_TO_GROUND: u32 = 0x10;

/// A hazard, its numbers finite and not negative.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Hazard {
    /// Units.
    pub radius: f32,
    /// Seconds; 0 lasts until what placed it takes it away.
    pub lifetime: f32,
    /// Seconds between two casts of its spell on those inside.
    pub interval: f32,
    /// The most of its kind at once; 0 for no limit.
    pub limit: u32,
    pub drops: bool,
    pub spell: Option<Arc<MagicItem>>,
    pub model: Option<String>,
}

fn amount(x: f32) -> f32 {
    if x.is_finite() { x.max(0.0) } else { 0.0 }
}

impl Runtime {
    /// The `EXPL` `id`; None for anything else.
    pub fn explosion(&mut self, id: GlobalFormId) -> Option<Explosion> {
        let world = Arc::clone(&lock(&self.shared).world);
        let (mut e, enchantment) = world
            .with_record(id, |info, body| {
                if info.signature.0 != *b"EXPL" {
                    return None;
                }
                let x = Expl::decode(body, info.localized).ok()?;
                let form = |f: sky_records::FormRef| {
                    (!f.is_null())
                        .then(|| world.load_order().resolve(info.plugin, f.raw()).ok())
                        .flatten()
                        .filter(|g| *g != GlobalFormId::NULL)
                };
                let e = Explosion {
                    damage: amount(x.damage),
                    force: amount(x.force),
                    radius: amount(x.radius),
                    flags: x.flags,
                    enchantment: None,
                    sounds: x.sounds.map(form),
                    image_space: form(x.image_space),
                    image_space_radius: amount(x.is_radius),
                    leaves: form(x.placed),
                };
                Some((e, form(x.enchantment)))
            })?
            .ok()
            .flatten()?;
        // A constant effect is what worn things give: the wisps' death
        // names an armour's (+70 magicka), which would stay for good on
        // whoever stood near. TODO(unverified): that the original puts
        // none of it on anyone.
        e.enchantment = enchantment
            .and_then(|id| self.magic_item(id))
            .filter(|item| item.casting != casting::CONSTANT_EFFECT);
        e.leaves = e.leaves.filter(|&id| self.is_hazard(id));
        Some(e)
    }

    fn is_hazard(&self, id: GlobalFormId) -> bool {
        let world = Arc::clone(&lock(&self.shared).world);
        world
            .with_record(id, |info, _| info.signature.0 == *b"HAZD")
            .is_some_and(|r| r.unwrap_or(false))
    }

    /// The `HAZD` `id`; None for anything else or without its `DATA`.
    pub fn hazard(&mut self, id: GlobalFormId) -> Option<Hazard> {
        let world = Arc::clone(&lock(&self.shared).world);
        let (mut h, spell) = world
            .with_record(id, |info, body| {
                if info.signature.0 != *b"HAZD" {
                    return None;
                }
                let (mut data, mut model) = (None, None);
                for sub in Subrecords::new(body.data()).filter_map(Result::ok) {
                    match &sub.signature.0 {
                        b"DATA" => data = sub.data.get(..28),
                        b"MODL" => model = Some(text(sub.data).into_owned()),
                        _ => {}
                    }
                }
                let d = data?;
                let word = |i: usize| {
                    let at = i * 4;
                    u32::from_le_bytes([d[at], d[at + 1], d[at + 2], d[at + 3]])
                };
                let number = |i: usize| amount(f32::from_bits(word(i)));
                let spell = (word(6) != 0)
                    .then(|| world.load_order().resolve(info.plugin, word(6)).ok())
                    .flatten();
                let h = Hazard {
                    limit: word(0),
                    radius: number(1) * FEET,
                    lifetime: number(2),
                    interval: number(4),
                    drops: word(5) & DROP_TO_GROUND != 0,
                    spell: None,
                    model: model.filter(|m| !m.is_empty()),
                };
                Some((h, spell))
            })?
            .ok()
            .flatten()?;
        h.spell = spell.and_then(|id| self.magic_item(id));
        Some(h)
    }
}
