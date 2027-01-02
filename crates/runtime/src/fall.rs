//! What a fall costs: the player's and everybody else's.
//!
//! - UESP, "Skyrim:Damage", "Fall Damage": damage = ((height -
//!   `fJumpFallHeightMin`) x `fJumpFallHeightMult`) ^
//!   `fJumpFallHeightExponent` x modifiers, height in game units, the
//!   settings ending in `NPC` for everybody but the player. The data has
//!   600, 0.1 and 1.45 (450, 0.1 and 1.65).
//! - The modifiers are the perks' "Mod Falling Damage" (Cushioned halves
//!   it) and the caller's `scale` (the difficulty, for the player).
//! - None for the ethereal, or one paralysed when it lands (the same
//!   page); a ghost and the invulnerable keep their health, the essential
//!   and protected go down.
//! - Nobody is named as the killer. TODO(unverified): whose a death is
//!   when a shout threw the dead off a height (crime, experience, kills).
//! - The data has no sound of its own for the hurt of a fall, and none
//!   plays. `fJumpFallRiderMult`, `SkillBase`, `SkillMult` and
//!   `VelocityMin` are not read: the CK wiki lists them without saying
//!   what they do. TODO(unverified).
//!
//! Where a fall starts and ends is the physics' (`sky_physics`).

use sky_loadorder::GlobalFormId;
use sky_records::perk::entry_point::MOD_FALLING_DAMAGE;

use crate::Runtime;
use crate::actor_values::HitOutcome;
use crate::natives::lock;
use crate::state::State;

/// The most one fall takes, whatever the settings and the height say.
const MOST: f32 = 1.0e9;

/// One set of the `fJumpFallHeight*` settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FallRule {
    pub min: f32,
    pub mult: f32,
    pub exponent: f32,
}

impl FallRule {
    /// The damage of a fall of `height` game units, before modifiers.
    pub fn damage(self, height: f32) -> f32 {
        let over = (height - self.min) * self.mult;
        if !(height.is_finite() && over > 0.0) {
            return 0.0;
        }
        let damage = over.powf(self.exponent);
        if damage.is_nan() {
            0.0
        } else {
            damage.min(MOST)
        }
    }
}

impl State {
    /// `actor` landed from `height` game units up, the damage times
    /// `scale`. None when the fall does it nothing.
    pub(crate) fn fall(
        &mut self,
        actor: GlobalFormId,
        height: f32,
        scale: f32,
    ) -> Option<HitOutcome> {
        let settings = self.av_settings();
        let rule = if actor == self.player {
            settings.fall
        } else {
            settings.fall_npc
        };
        let damage = rule.damage(height) * scale;
        if damage.is_nan() || damage <= 0.0 {
            return None;
        }
        let magic = self.magic_flags(actor);
        if magic.paralyzed || magic.ethereal {
            return None;
        }
        let damage = self.perk_value(actor, MOD_FALLING_DAMAGE, damage, Default::default());
        (damage > 0.0).then(|| self.damage_health(actor, None, damage.min(MOST)))
    }
}

impl Runtime {
    /// `actor` landed from `height` game units up, the damage times
    /// `scale`: see [`crate::fall`].
    pub fn fall(&mut self, actor: GlobalFormId, height: f32, scale: f32) -> Option<HitOutcome> {
        lock(&self.shared).fall(actor, height, scale)
    }
}
