//! Disarmed by the Disarm effect (a shout's, the Disarming Bash's): a
//! drawn weapon falls into the world, to be picked up; the other of a
//! dual wielder goes back to the inventory, and a bound one stays (UESP
//! "Skyrim:Disarm"). An NPC takes its next weapon or fights with its
//! fists, and picks the fallen one up if it is still beside it
//! `fCombatAcquireWeaponDisarmedTime` (2 s) later.
//! TODO(unverified): that a quest object stays in hand, and what the
//! time is for; the original walks to the weapon, which is not done.

use glam::Vec3;
use sky_loadorder::GlobalFormId;

use super::Session;
use crate::audio::AudioOut;

/// `fCombatAcquireWeaponDisarmedTime` (CK wiki "Category:Settings").
const PICK_UP_AFTER: f32 = 2.0;
/// How near the fallen weapon still is to be taken without walking to it.
/// TODO(unverified): the port's own.
const PICK_UP_REACH: f32 = 150.0;

impl<A: AudioOut> Session<A> {
    /// The disarms of this frame, and the owners' picking up again.
    pub(super) fn update_disarms(&mut self, dt: f32) {
        let Some(ai) = self.ai.as_mut() else {
            return;
        };
        let combat = &mut ai.driver.combat;
        for target in std::mem::take(&mut combat.disarms) {
            self.disarm(target);
        }
        let Some((ai, rt)) =
            (self.ai.as_mut()).zip(self.scripts.as_mut().and_then(|s| s.host.runtime_mut()))
        else {
            return;
        };
        ai.driver.combat.grabs.retain_mut(|(actor, weapon, time)| {
            *time += dt.max(0.0);
            if *time < PICK_UP_AFTER {
                return !rt.is_dead(*actor);
            }
            let near = ai.driver.ai.actor(*actor).is_some_and(|a| {
                rt.position(*weapon)
                    .is_some_and(|p| a.feet().distance(Vec3::from(p)) <= PICK_UP_REACH)
            });
            if near && !rt.is_dead(*actor) && !rt.is_disabled(*actor) {
                rt.pick_up(*weapon, *actor);
            }
            false
        });
    }

    /// `target` loses the weapon it has drawn.
    fn disarm(&mut self, target: GlobalFormId) {
        let drawn = self.turn.drawn();
        let (Some(ai), Some(sc)) = (self.ai.as_mut(), self.scripts.as_mut()) else {
            return;
        };
        let Some(rt) = sc.host.runtime_mut() else {
            return;
        };
        let me = rt.player();
        let combat = &ai.driver.combat;
        let out = match target == me {
            true => drawn,
            false => combat.fighter(target).is_some_and(|f| f.drawn),
        };
        let Some(gear) = combat.gear(target).filter(|_| out && !rt.is_dead(target)) else {
            return;
        };
        let main = match combat.shooting(target) {
            true => gear.ranged.as_ref(),
            false => gear.weapon.as_ref(),
        };
        let (main, left) = (main.map(|w| w.form), gear.left.as_ref().map(|w| w.form));
        // The other hand's is put away, not dropped.
        if let Some(left) = left.filter(|&w| target == me && !rt.is_bound_weapon(me, w)) {
            rt.set_equipped(me, left, false);
        }
        let Some(main) = main.filter(|&w| !rt.is_bound_weapon(target, w)) else {
            return;
        };
        // What its record gives is moved in before any of it can leave.
        rt.fill_inventory(target);
        let count = match target == me {
            true => rt.player_may_part(main, 1, None),
            false => u32::from(!rt.inventory(target).quest.contains_key(&main)),
        };
        let Some(dropped) = rt.drop_item(target, main, count) else {
            return;
        };
        // From now on what it carries says what it wears and fights with,
        // saved as a trade's dressing is.
        if target != me {
            rt.set_dressed(target);
        }
        if target != me && ai.driver.combat.grabs.len() < crate::combat::MAX_DISARMS {
            ai.driver.combat.grabs.push((target, dropped, 0.0));
        }
        if target == me {
            let told = self.names.as_ref().and_then(|n| {
                let mut t = n.setting_texts(&self.world, &["sPlayerDisarmedMessage"]);
                t.pop().flatten()
            });
            if let Some(told) = told {
                self.notify(&told);
            }
        }
        self.place_dropped(target, dropped);
    }
}
