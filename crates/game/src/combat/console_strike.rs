//! The console's `strike` (ours, #607): a killing blow dealt as the
//! fight deals one. The target is brought to the brink of death, then the
//! weapon or the spell lands on it from the attacker through the same code
//! a swing, an arrow or a spell goes through, so perks, crime, events,
//! the corpse's push and its ragdoll are the fight's. Reach, aim, block
//! and stamina are passed over.

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_runtime::actor_values::HitOutcome;
use sky_runtime::magic::MagicItem;
use sky_world::actors::WeaponInfo;
use std::sync::Arc;

use super::magic::Delivery;
use super::{BlowKind, Combat, NAMES, Strike, weapon_damage};

/// The health left before the blow: less than any blow takes.
const BRINK: f32 = 0.01;

/// What `strike` lands.
pub enum StrikeWith {
    Weapon(GlobalFormId, WeaponInfo),
    Spell(Arc<MagicItem>),
}

impl Combat {
    /// Lands `with` on `target` from `attacker`, to kill. The attacker
    /// stands at `from`, the target's middle is at `at`. What came of it:
    /// one that lived through it has its health back.
    #[allow(clippy::too_many_arguments)]
    pub fn console_strike(
        &mut self,
        ai: &sky_ai::Ai,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        (attacker, from): (GlobalFormId, Vec3),
        (target, at): (GlobalFormId, Vec3),
        with: StrikeWith,
    ) -> Result<HitOutcome, &'static str> {
        let health = rt.actor_value(target, "health").ok_or("not an actor")?;
        rt.damage_actor_value(target, "health", (health - BRINK).max(0.0));
        // A ghost and the invulnerable kept theirs: only what was taken is
        // given back.
        let taken = health - rt.actor_value(target, "health").unwrap_or(health);
        match with {
            StrikeWith::Weapon(form, info) => {
                let skill = NAMES
                    .get(info.skill as usize)
                    .and_then(|n| rt.actor_value(attacker, n))
                    .unwrap_or(0.0);
                let raw = weapon_damage(f32::from(info.damage), skill, false);
                let kind = if info.is_ranged() {
                    BlowKind::Shot
                } else {
                    BlowKind::Melee
                };
                self.apply(
                    rt,
                    Strike {
                        attacker,
                        target,
                        source: Some(form),
                        hand: sky_runtime::magic::HAND_RIGHT,
                        raw,
                        power: false,
                        blocking: false,
                        kind,
                        quiet: false,
                    },
                );
            }
            StrikeWith::Spell(item) => {
                let d = Delivery {
                    caster: attacker,
                    item: &item,
                    from,
                    dir: at - from,
                    aim: Some(target),
                    // One second of a concentration spell, whose damage
                    // that lasts would else come after the answer.
                    seconds: item.concentration().then_some(1.0),
                };
                self.land(ai, rt, player, &d, Some(target), at);
            }
        }
        let outcome = if rt.is_dead(target) {
            HitOutcome::Killed
        } else if rt.is_bleeding_out(target) {
            HitOutcome::BleedingOut
        } else {
            rt.restore_actor_value(target, "health", taken);
            HitOutcome::Damaged(rt.actor_value(target, "health").unwrap_or(0.0))
        };
        Ok(outcome)
    }
}
