//! What a trap's hit (`ProcessTrapHit`) does: damage, stagger and push.
//!
//! - Armour takes its share: UESP "Skyrim:Armor" says the rating reduces
//!   physical damage, and "Skyrim:Traps" calls these traps' damage
//!   physical. TODO(unverified): that the original counts it here.
//! - The player's difficulty setting scales what it takes (UESP
//!   "Skyrim:Difficulty Level": damage dealt to you is reduced or raised).
//!   TODO(unverified): that trap hits are among it.
//! - The ethereal take none (UESP "Skyrim:Traps", "Swinging Blades").
//! - TODO(unverified): the unit of `afPushback`. It is taken as the speed
//!   (game units a second) the player is shoved along the part's way. Others
//!   are not pushed.

use glam::{Vec2, Vec3};
use sky_runtime::Runtime;
use sky_runtime::actor_values::HitOutcome;
use sky_runtime::traps::TrapHit;

use super::{Combat, Phase};

/// The fastest a trap shoves.
const MOST_PUSH: f32 = 1000.0;

impl Combat {
    /// Deals a hit a trap's script ordered. None when it does nothing.
    pub fn trap_hit(&mut self, rt: &mut Runtime, hit: &TrapHit) -> Option<HitOutcome> {
        let target = hit.target;
        if rt.is_dead(target) || rt.magic_flags(target).ethereal {
            return None;
        }
        let player = target == rt.player();
        let mut damage = hit.damage * (1.0 - self.armor_of(rt, target));
        if player {
            damage *= self.config.difficulty_settings.to_player[self.config.difficulty.index()];
        }
        let outcome = rt.damage_health(target, None, damage);
        if rt.is_ghost(target) {
            return Some(outcome);
        }
        if hit.stagger > 0.0 {
            if player {
                if matches!(outcome, HitOutcome::Damaged(_)) {
                    self.stagger_player(target, Some(hit.stagger));
                }
            } else if matches!(outcome, HitOutcome::Damaged(_))
                && let Some(f) = self.fighters.get_mut(&target)
                && !matches!(
                    f.phase,
                    Phase::Paired
                        | Phase::Paralyzed
                        | Phase::Down
                        | Phase::Fleeing
                        | Phase::Drawing
                )
            {
                // As with a blow: not the dead, one going down, or one
                // held by a killmove or paralysis.
                self.spells.cancel(target);
                f.stagger_by(hit.stagger);
            }
        }
        let along = Vec2::new(hit.velocity[0], hit.velocity[1]).normalize_or_zero();
        let speed = hit.pushback.min(MOST_PUSH);
        if player && speed > 0.0 && along != Vec2::ZERO {
            let knock = self.spells.player_knock.get_or_insert(Vec3::ZERO);
            *knock += (along * speed).extend(0.0);
        }
        Some(outcome)
    }
}
