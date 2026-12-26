//! Shouts and lines by order: what an actor's package has it do out of a
//! fight ([`sky_ai::Act`]). The AI walks it to its place and turns it to
//! the target; here it draws breath, shouts and then ends its package (CK
//! wiki "Shout (Procedure)",
//! <https://ck.uesp.net/wiki/Shout_(Procedure)>), or says its line and
//! ends it once the line is over (CK wiki "Say (Procedure)",
//! <https://ck.uesp.net/wiki/Say_(Procedure)>). The shout goes like one in
//! a fight, so scripts hear `OnSpellCast` of it.
//!
//! Nothing here is saved: an act broken off by a save is begun again, since
//! its package's end was not told yet. One broken off by a fight, death,
//! paralysis, a talk or another package is dropped, and begun again when
//! the actor is back at it; once the shout went, it is done instead.
//!
//! TODO(unverified): that the breath is `fAIShoutMinAimSeconds` long, how
//! long after the shout the procedure counts as over, and that an order
//! waits for the voice to recover; no range is asked of the target.

use std::collections::BTreeMap;

use sky_ai::{Act, Deed, Target};

use super::magic::DEFAULT_CONE;
use super::shout::NPC_SHOUT_AIM;
use super::*;

/// Seconds between looks for who is ready to act.
const LOOK_EVERY: f32 = 0.25;
/// Seconds a shout takes after it goes, before its package is done.
const SHOUT_ENDS: f32 = 1.0;
/// Seconds a `Say` waits for its line before its package is done anyway:
/// for one the host lost (a scene's line waits as long).
const LINE_WAIT: f32 = sky_runtime::scenes::SAY_WAIT;

#[derive(Debug, Default)]
pub(super) struct Acting {
    look_in: f32,
    under: BTreeMap<GlobalFormId, Underway>,
}

#[derive(Debug, Clone, Copy)]
struct Underway {
    package: GlobalFormId,
    act: Act,
    /// Where the target was when the breath began.
    at: Vec3,
    /// Seconds until the shout goes, then until it is over.
    left: f32,
    /// The shout went, or the line was asked for.
    gone: bool,
    /// The line asked for.
    line: Option<u32>,
}

impl Combat {
    /// One frame of the acts, before the AI's tick.
    pub(crate) fn package_acts(
        &mut self,
        ai: &mut Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: Vec3,
        collision: Option<&CollisionWorld>,
        dt: f32,
    ) {
        let player = (rt.player(), player);
        let underway: Vec<_> = self.spells.acting.under.keys().copied().collect();
        for id in underway {
            let Some(mut u) = self.spells.acting.under.remove(&id) else {
                continue;
            };
            let asked = ai.act_pending(id) == Some((u.package, u.act));
            // One saying its line is in a talk: its own.
            let talking = u.line.is_none() && ai.is_talking(id);
            if !asked || talking || !self.can_act(ai, rt, id) {
                if !u.gone {
                    // A line not asked for yet leaves nothing to stop.
                    if matches!(u.act.deed, Deed::Shout(_)) {
                        self.spells.owe(id, "shoutStop");
                    }
                } else if asked {
                    // It is not shouted a second time.
                    ai.acted(id);
                }
                continue;
            }
            u.left -= dt;
            if u.left > 0.0 && u.line.is_none_or(|l| rt.say_pending(l)) {
                self.spells.acting.under.insert(id, u);
                continue;
            }
            if u.gone {
                ai.acted(id);
                continue;
            }
            let shout = match u.act.deed {
                Deed::Shout(shout) => shout,
                Deed::Say(topic) => {
                    let to = match u.act.target {
                        Target::Reference(r) => Some(r),
                        _ => None,
                    };
                    u.line = rt.say_by_order(id, topic, to);
                    // Too many lines wait: asked again next frame.
                    if u.line.is_some() {
                        u.gone = true;
                        u.left = LINE_WAIT;
                    }
                    self.spells.acting.under.insert(id, u);
                    continue;
                }
            };
            let Some(me) = Self::spot(ai, scales, id) else {
                continue;
            };
            // Chest high for one that is somebody, where it is by now.
            let at = match u.act.target {
                Target::Reference(r) => {
                    Self::spot_of(ai, scales, player, r).map_or(u.at, |s| s.chest())
                }
                _ => u.at,
            };
            let dir = at - me.chest();
            match rt.shout_by_order(id, shout, usize::MAX) {
                Ok(shouted) => {
                    let aim = None;
                    self.shout_goes(
                        ai,
                        scales,
                        rt,
                        player,
                        collision,
                        id,
                        shouted,
                        me.chest(),
                        dir,
                        aim,
                    );
                    u.gone = true;
                    u.left = SHOUT_ENDS;
                    self.spells.acting.under.insert(id, u);
                }
                // A shout the data does not have: the package is over,
                // or its scene would wait for it.
                Err(_) => {
                    self.spells.owe(id, "shoutStop");
                    ai.acted(id);
                }
            }
        }
        self.spells.acting.look_in -= dt;
        if self.spells.acting.look_in > 0.0 {
            return;
        }
        self.spells.acting.look_in = LOOK_EVERY;
        let ready: Vec<_> = ai.ready_acts().collect();
        for (id, package, act, at) in ready {
            if self.spells.acting.under.contains_key(&id)
                || !self.can_act(ai, rt, id)
                || (matches!(act.deed, Deed::Shout(_)) && rt.voice_recovery(id) > 0.0)
                || (act.hold_when_blocked && self.in_the_way(ai, rt, player, id, act, at))
            {
                continue;
            }
            let u = Underway {
                package,
                act,
                at,
                left: 0.0,
                gone: false,
                line: None,
            };
            let u = match act.deed {
                Deed::Shout(_) => {
                    self.spells.owe(id, "shoutStart");
                    Underway {
                        left: NPC_SHOUT_AIM,
                        ..u
                    }
                }
                Deed::Say(_) => u,
            };
            self.spells.acting.under.insert(id, u);
        }
    }

    /// Whether `id` is free to do what its package says.
    fn can_act(&self, ai: &Ai, rt: &Runtime, id: GlobalFormId) -> bool {
        !rt.is_dead(id)
            && !rt.is_disabled(id)
            && !rt.magic_flags(id).paralyzed
            && !ai.is_held(id)
            && ai.combat(id).is_none()
            // One whose package ignores a fight still counts as in it.
            && (ai.actor(id).and_then(|a| a.package()).is_some_and(|p| p.ignore_combat)
                || self.fighters.get(&id).is_none_or(|f| f.target.is_none()))
    }

    /// Whether someone else stands in front of `id`, nearer than its
    /// target.
    fn in_the_way(
        &self,
        ai: &Ai,
        rt: &Runtime,
        player: (GlobalFormId, Vec3),
        id: GlobalFormId,
        act: Act,
        at: Vec3,
    ) -> bool {
        let Some(me) = ai.actor(id).map(|a| a.feet()) else {
            return false;
        };
        let to = (at - me).truncate();
        let cone = DEFAULT_CONE.to_radians().cos();
        Self::bodies(ai, rt, player).into_iter().any(|b| {
            let off = (b.1 - me).truncate();
            b.0 != id
                && act.target != Target::Reference(b.0)
                && off.length() < to.length()
                && off.normalize_or_zero().dot(to.normalize_or_zero()) > cone
        })
    }
}
