//! The frame's heads ([`crate::head_track`]): who is there to look, what
//! each one's state lets it do, and the scene told.

use glam::Vec3;
use sky_ai::Activity;
use sky_ai::furniture::MarkerUse;
use sky_loadorder::GlobalFormId;

use super::Session;
use crate::adapt::{EYE_HEIGHT, actor_key};
use crate::audio::AudioOut;
use crate::head_track::{Awareness, GIVE_UP_ANGLE, PlayerAt, Watcher};
use crate::sink::SceneSink;
use crate::speech_face::{angle_between, heading};
use crate::travel::SpaceKey;

/// The head node of the vanilla skeletons, as the scene names it.
const HEAD_NODE: &str = "npc head [head]";

impl<A: AudioOut> Session<A> {
    /// Turns the heads near the player, after the actors moved.
    pub(super) fn update_heads(&mut self, dt: f32, scene: &mut dyn SceneSink) {
        let (Some(ai), Some(sc)) = (self.ai.as_ref(), self.scripts.as_mut()) else {
            return;
        };
        let Some(rt) = sc.host.runtime_mut() else {
            return;
        };
        let me = rt.player();
        let eye = self.camera.position;
        let feet = eye - Vec3::Z * EYE_HEIGHT;
        let player = (!self.turn.is_dead()).then_some(PlayerAt { feet, eye });
        let reach = self.heads.settings.from_player;
        // Whom the playing scenes have the heads follow.
        let looks = rt.scene_looks();
        let led = |id: GlobalFormId| looks.iter().any(|l| l.0 == id);
        let watchers: Vec<Watcher> = (ai.driver.ai.actors().iter())
            .filter(|a| a.reference != me)
            .filter(|a| {
                a.feet().distance(feet) <= reach
                    || self.heads.is_directed(a.reference)
                    || led(a.reference)
            })
            .map(|a| {
                // Where its head was last drawn (a sitting one's is lower
                // than a standing one's).
                let head = scene
                    .actor_node_world(&actor_key(a.reference), HEAD_NODE)
                    .map(|m| m.w_axis.truncate())
                    .filter(|h| h.is_finite())
                    .unwrap_or_else(|| {
                        let scale = ai.driver.scale(a.reference).unwrap_or(1.0);
                        a.feet() + Vec3::Z * (EYE_HEIGHT * scale)
                    });
                Watcher {
                    id: a.reference,
                    feet: a.feet(),
                    yaw: a.yaw(),
                    head,
                }
            })
            .collect();
        // A line said now directs its speaker itself. A scene's target is
        // looked at while in front, not by one in a fight or whose head
        // may not turn.
        for &(id, target) in &looks {
            let Some(w) = watchers.iter().find(|w| w.id == id) else {
                continue;
            };
            let at = if target == me {
                player.map(|p| (p.feet, p.eye))
            } else {
                let other = ai.driver.ai.actor(target);
                other.map(|o| {
                    let scale = ai.driver.scale(target).unwrap_or(1.0);
                    (o.feet(), o.feet() + Vec3::Z * (EYE_HEIGHT * scale))
                })
            };
            let Some((there, eye)) = at else {
                continue;
            };
            if !self.heads.is_directed(id)
                && angle_between(w.yaw, heading(w.feet, there)).abs() <= GIVE_UP_ANGLE
                && rt.combat_target(id).is_none()
                && rt.actor_turns_head(id)
            {
                self.heads.direct(id, eye, None);
            }
        }
        let sneaking = rt.is_sneaking(me);
        let aware = |id: GlobalFormId| {
            let Some(a) = ai.driver.ai.actor(id) else {
                return Awareness::default();
            };
            let asleep = rt.is_sleeping(id)
                || a.activity() == Some(Activity::Sleeping)
                || a.pose().is_some_and(|p| p.0 == MarkerUse::Sleep);
            let down = asleep
                || rt.is_dead(id)
                || rt.is_disabled(id)
                || rt.is_bleeding_out(id)
                || ai.driver.ai.is_knocked(id)
                || ai.driver.combat.in_killmove(id);
            // One that fights has its eyes on its foe, and one that runs
            // on its way.
            let gait = a.movement();
            let runs = a.speed() > (gait.walk.forward + gait.run.forward) / 2.0;
            Awareness {
                down,
                looks_about: !down
                    && !runs
                    && rt.combat_target(id).is_none()
                    && rt.actor_turns_head(id),
                sees_player: !sneaking || rt.detects(id, me),
            }
        };
        let interior = matches!(self.travel.current(), SpaceKey::Interior(_));
        self.heads
            .update(dt, interior, player, &watchers, aware, scene);
    }
}
