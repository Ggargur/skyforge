//! Critical hits: a weapon's blow or arrow of the player's that does extra
//! damage.
//!
//! - The chance, in percent: the `CritChance` actor value (no magic effect
//!   of the masters changes it), then the perks on "Calculate My Critical
//!   Hit Chance" (Bladesman, Deep Wounds, Critical Shot, and the player's
//!   own for Valdr's Lucky Dagger), times the weapon's `CRDT` "% Mult".
//!   Without perks the player's is zero, and a weapon with a "% Mult" of
//!   zero never does (CK wiki "Perk Entry Point" and "Weapons").
//! - The damage: the `CRDT` damage through "Calculate My Critical Hit
//!   Damage". Skill, tempering, power and sneak attacks add nothing to it
//!   (UESP "Skyrim:Damage", "Critical Strikes"), and armor does not take
//!   it down (CK wiki "Weapons"). UESP's page says since its revision
//!   3709830 that armor does; the older text and the wiki agree.
//! - The weapon's `CRDT` effect is cast on the target, with "On Death"
//!   only on one the blow killed (CK wiki "Weapons"). No weapon of the
//!   masters has one.
//!
//! Only the player crits: the masters give many others the perks, but UESP
//! "Skyrim:Riekling" says of one of them that the perk does nothing, as
//! nobody but the player can. TODO(unverified): that a block and the
//! difficulty scale the extra damage as they do the rest, and the order
//! of the actor value and the perks. The masters name no sound or blood of
//! its own for a critical hit, so there is none.

use sky_loadorder::GlobalFormId;
use sky_records::perk::entry_point as ep;
use sky_runtime::Runtime;

use super::Combat;

/// A critical hit that was rolled.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Critical {
    /// Extra damage, past armor.
    pub damage: f32,
    effect: Option<GlobalFormId>,
    on_death: bool,
}

impl Critical {
    /// The spell the hit casts, given whether it killed.
    pub fn effect_for(self, killed: bool) -> Option<GlobalFormId> {
        self.effect.filter(|_| killed || !self.on_death)
    }
}

impl Combat {
    /// Rolls a critical hit of `attacker`'s `source` on `target`; None for
    /// anybody but the player.
    pub(super) fn critical(
        &self,
        rt: &mut Runtime,
        attacker: GlobalFormId,
        target: GlobalFormId,
        source: Option<GlobalFormId>,
    ) -> Option<Critical> {
        if attacker != rt.player() {
            return None;
        }
        let info = &self.gear.get(&attacker)?.held(source)?.info;
        let tabs = [source, Some(target)];
        let av = rt.actor_value(attacker, "critchance").unwrap_or(0.0);
        let chance = rt.perk_value(attacker, ep::CALCULATE_MY_CRITICAL_HIT_CHANCE, av, tabs)
            * info.crit_mult;
        // Also false for a NaN from a modded record.
        let possible = chance > 0.0;
        if !possible || rt.random_fraction() * 100.0 >= chance {
            return None;
        }
        let damage = rt.perk_value(
            attacker,
            ep::CALCULATE_MY_CRITICAL_HIT_DAMAGE,
            f32::from(info.crit_damage),
            tabs,
        );
        Some(Critical {
            damage: damage.max(0.0),
            effect: info.crit_effect,
            on_death: info.crit_on_death,
        })
    }

    /// The share of `attacker`'s weapon blow that `target`'s armor takes
    /// off, after "Mod Target Damage Resistance" (Bone Breaker and
    /// Skullcrusher: maces ignore 25, 50 or 75% of armor).
    /// TODO(unverified): that it scales the share and not the rating.
    pub(super) fn armor_against(
        &self,
        rt: &mut Runtime,
        attacker: GlobalFormId,
        target: GlobalFormId,
        source: Option<GlobalFormId>,
    ) -> f32 {
        let share = self.armor_of(rt, target);
        let tabs = [source, Some(target)];
        rt.perk_value(attacker, ep::MOD_TARGET_DAMAGE_RESISTANCE, share, tabs)
            .clamp(0.0, 1.0)
    }
}
