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
use super::{BlowKind, Combat, Fighter, NAMES, Phase, Strike, Swing, killmove, weapon_damage};
use crate::animation::Animator;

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
                let range = self.config.damage_range(attacker == rt.player());
                let raw = weapon_damage(f32::from(info.damage), skill, false, range);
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

/// The attacks whose idle trees are asked for a killmove, and how often:
/// their leaves are picked by chance.
const ATTACKS: [(Swing, bool); 4] = [
    (Swing::Right, false),
    (Swing::Right, true),
    (Swing::Dual, false),
    (Swing::Dual, true),
];
const TRIES: usize = 16;

impl Combat {
    /// The console's `killmove` (ours, #607): `attacker`'s killmove on
    /// `target` starts, whatever their healths, the foes near and the way
    /// they face. `event` names the paired event; without one the idle
    /// tree picks as for a killing blow. Returns the event, which the
    /// attacker's graph is to be told.
    pub(crate) fn console_killmove(
        &mut self,
        ai: &sky_ai::Ai,
        rt: &mut Runtime,
        (attacker, feet, yaw): (GlobalFormId, Vec3, f32),
        target: GlobalFormId,
        event: Option<&str>,
        graph: Option<&Animator>,
    ) -> Result<String, &'static str> {
        let player = rt.player();
        if attacker == target {
            return Err("nobody kills himself so");
        }
        if rt.is_dead(attacker) || rt.is_dead(target) {
            return Err("the dead take no part");
        }
        if self.in_killmove(attacker) || self.in_killmove(target) {
            return Err("a killmove is playing already");
        }
        if target == player && rt.god() {
            return Err("the player is in god mode");
        }
        if rt.is_untouchable(target)
            || rt.is_invulnerable(target)
            || !super::may_be_killed(
                rt.is_essential(target),
                rt.is_protected(target),
                attacker == player,
            )
        {
            return Err("the target cannot die");
        }
        let project = graph.map(|a| Arc::clone(a.project()));
        let found = match event {
            Some(e) if killmove::is_paired(e) => {
                let decapitation = e.to_ascii_lowercase().contains("decap");
                Some((GlobalFormId::NULL, e.to_owned(), decapitation))
            }
            Some(_) => return Err("a paired event begins with pa_"),
            None => {
                let tree = self.idles.clone().ok_or("the idle tree is not read")?;
                let behavior = project.as_ref().map_or_else(
                    || killmove::HUMAN_BEHAVIOR.to_owned(),
                    |p| crate::idles::project_behavior(p),
                );
                // As a blow from in front, on level ground.
                let ahead = Vec3::new(yaw.cos(), yaw.sin(), 0.0);
                let ask = killmove::KillAsk {
                    attacker,
                    target,
                    attacker_feet: feet,
                    attacker_yaw: yaw,
                    target_feet: feet + ahead * killmove::PAIRED_DISTANCE,
                    target_yaw: yaw + std::f32::consts::PI,
                    would_kill: true,
                    last_hostile: true,
                    attacker_staggered: false,
                    target_staggered: false,
                    attacker_paired: false,
                    target_paired: false,
                };
                let rng = &mut self.rng;
                (0..TRIES).find_map(|_| {
                    ATTACKS.iter().find_map(|&attack| {
                        rt.with_queries(|q| {
                            killmove::pick(&tree, &behavior, &ask, attack, q, rng)
                                .map(|n| (n.id, n.event.clone(), killmove::decapitates(n)))
                        })
                    })
                })
            }
        };
        let found = found.ok_or("the idle tree picks no killmove for these two")?;
        if target != player && ai.actor(target).is_none() {
            return Err("the AI does not run the target here");
        }
        let event = self
            .push_killmove(
                rt,
                (attacker, target),
                Swing::Right,
                found,
                project.as_ref(),
                graph,
            )
            .ok_or("the killer's graph does not play it")?;
        // What holds an NPC to its pair ([`Combat::advance_killmoves`]).
        if attacker != player {
            self.fighters
                .entry(attacker)
                .or_insert_with(|| Fighter::new(0.0))
                .enter(Phase::Paired);
        }
        Ok(event)
    }
}
