//! What an explosion (`EXPL`) does where it goes off (CK wiki,
//! "Explosion", <https://ck.uesp.net/wiki/Explosion>; the fields are
//! xEdit's). Who sets one off and what reaches whom is the combat's.
//! Not read: the placed object, the chained projectile and the vertical
//! offset (TODO(unverified): its unit).

use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_records::RecordView;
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
        Some(e)
    }
}
