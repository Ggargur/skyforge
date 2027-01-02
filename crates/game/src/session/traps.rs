//! The frame's trap hits: whom the moving parts touch, what their scripts
//! are told, the hits the scripts order ([`crate::traps`]) and the shots
//! they fire.

use crate::audio::AudioOut;
use sky_loadorder::GlobalFormId;
use sky_physics::world::PLAYER;

use super::Session;

impl<A: AudioOut> Session<A> {
    /// `dt` is the time the world moved.
    pub(super) fn update_traps(&mut self, dt: f32) {
        let (Some(ai), Some(sc)) = (self.ai.as_mut(), self.scripts.as_mut()) else {
            return;
        };
        let moving: Vec<u64> = sc.host.moving_objects().iter().map(|id| id.0).collect();
        let Some(rt) = sc.host.runtime_mut() else {
            return;
        };
        let me = rt.player();
        let mut pairs = Vec::new();
        let mut contacts = self.rig.world.trap_contacts(&moving);
        for c in &mut contacts {
            if c.actor == PLAYER {
                c.actor = me.0;
            }
        }
        contacts.retain(|c| !rt.is_dead(GlobalFormId(c.actor)));
        pairs.extend(
            contacts
                .iter()
                .map(|c| (GlobalFormId(c.trap), GlobalFormId(c.actor))),
        );
        for (trap, who, touch) in self.trap_contacts.step(dt, &pairs) {
            let at = contacts
                .iter()
                .find(|c| (c.trap, c.actor) == (trap.0, who.0));
            let velocity = at.map_or_else(Default::default, |c| c.motion / dt);
            let point = at.map_or_else(Default::default, |c| c.point);
            rt.trap_touch(trap, who, touch, velocity.to_array(), point.to_array());
        }
        for shot in rt.take_shots() {
            ai.driver.combat.trap_shot(shot);
        }
        for hit in rt.take_trap_hits() {
            let outcome = ai.driver.combat.trap_hit(rt, &hit);
            if outcome.is_some() {
                eprintln!(
                    "trap {:08x} hit {:08x}: {outcome:?}",
                    hit.trap.local_id(),
                    hit.target.local_id()
                );
            }
        }
    }
}
