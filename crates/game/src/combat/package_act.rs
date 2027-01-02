//! Shouts, lines, casts and attacks by order: what an actor's package has it
//! do out of a fight ([`sky_ai::Act`]). The AI walks it to its place and
//! turns it to the target; here it draws breath, shouts and then ends its
//! package (CK wiki "Shout (Procedure)",
//! <https://ck.uesp.net/wiki/Shout_(Procedure)>), or says its line and
//! ends it once the line is over (CK wiki "Say (Procedure)",
//! <https://ck.uesp.net/wiki/Say_(Procedure)>). The shout goes like one in
//! a fight, so scripts hear `OnSpellCast` of it.
//!
//! A `UseMagic` casts the spell for the cast time, waits the cool down and
//! goes on until it has cast as often as asked, without spending magicka
//! and whether the actor has the spell or not (CK wiki "UseMagic
//! (Procedure)"); a repeating template never ends. With
//! `HoldWhenBlocked`, no cast begins, and a stream stops, while another
//! than the target is in the line of the cast, or within
//! [`BLOCKED_DEGREES`] of it (`fAIAimBlockedToleranceDegrees`, CK wiki
//! "FAIAimBlockedToleranceDegrees",
//! <https://ck.uesp.net/wiki/FAIAimBlockedToleranceDegrees>). That is what
//! keeps practice casts from being taken for attacks: the College's
//! students cast real flames at a marker and hold for whoever steps in,
//! and `MG01`'s teaching Firebolt is a copy whose effect lacks the Hostile
//! flag. A cast is never the player's, so no crime comes of one.
//!
//! A `UseWeapon` is [`super::package_weapon`]'s.
//!
//! Nothing here is saved: an act broken off by a save is begun again, since
//! its package's end was not told yet. One broken off by a fight, death,
//! paralysis, a talk or another package is dropped, and begun again when
//! the actor is back at it; once the shout went, it is done instead.
//!
//! The casts made are not saved: a package's casts start over after a
//! load or a break.
//!
//! TODO(unverified): that the breath is `fAIShoutMinAimSeconds` long, how
//! long after the shout the procedure counts as over, and that an order
//! waits for the voice to recover; no range is asked of the target. Of a
//! cast: that the cast time is the charge of a spell that is let go
//! (never shorter than the spell's own) and the whole of a stream
//! ([`NPC_STREAM`] when it is 0); that a most below the least means the
//! least (the data gives 1 and 0), and a number of 0 one cast; that a
//! stream broken off by someone in the way does not count; and that
//! whoever a spell already flying meets takes it as any spell.

use std::collections::BTreeMap;
use std::sync::Arc;

use sky_ai::{Act, Casts, Deed, Target};
use sky_records::magic::{delivery, sound_type};
use sky_runtime::magic::{HAND_LEFT, HAND_RIGHT, MagicItem};

use super::magic::{
    DEFAULT_CONE, Delivery, NPC_CAST_TIME, NPC_STREAM, RELEASE_EVENT, reach_of_spell, spell_sound,
};
use super::shout::NPC_SHOUT_AIM;
use super::*;

/// Seconds between looks for who is ready to act.
pub(super) const LOOK_EVERY: f32 = 0.25;
/// Seconds a shout takes after it goes, before its package is done.
const SHOUT_ENDS: f32 = 1.0;
/// Seconds a `Say` waits for its line before its package is done anyway:
/// for one the host lost (a scene's line waits as long).
const LINE_WAIT: f32 = sky_runtime::scenes::SAY_WAIT;
/// Degrees to either side of the line of a cast within which another holds
/// it (`fAIAimBlockedToleranceDegrees`).
const BLOCKED_DEGREES: f32 = 10.0;
/// Casts a package is asked for at most (the masters ask up to 10000000).
const MOST_CASTS: f32 = 1e9;
/// Seconds a caster takes to get its hands up, and to have them free of
/// its last cast.
const HANDS_UP: f32 = 1.0;

#[derive(Debug, Default)]
pub(super) struct Acting {
    look_in: f32,
    under: BTreeMap<GlobalFormId, Underway>,
}

#[derive(Debug, Clone)]
pub(super) struct Underway {
    package: GlobalFormId,
    pub(super) act: Act,
    /// Where the target was when it began.
    pub(super) at: Vec3,
    /// The reference aimed at, if it is one.
    pub(super) aimed: Option<GlobalFormId>,
    /// Seconds until the step is over.
    pub(super) left: f32,
    pub(super) step: Step,
    /// Casts, or volleys, still to make.
    pub(super) casts: u32,
    /// Attacks left in this volley.
    pub(super) shots: u32,
    /// It had its hands up, or its weapon out, for this, and is to lower
    /// them.
    pub(super) drew: bool,
}

#[derive(Debug, Clone)]
pub(super) enum Step {
    /// Drawing breath for a shout.
    Breath,
    /// The shout went.
    Shouted,
    /// Before a cast.
    Waiting,
    /// The last cast, shot or swing went.
    Over,
    /// The bow drawn.
    Aiming,
    /// A swing before its hit.
    Swinging,
    /// After a shot or a swing's hit.
    Followed,
    /// The line asked for.
    Saying(u32),
    Casting {
        item: Arc<MagicItem>,
        /// Where a stream points, for its art.
        at: Vec3,
        /// Scripts heard of this stream's cast.
        told: bool,
    },
}

impl Acting {
    /// Whether `actor` has its hands up to cast by order.
    pub(super) fn hands_up(&self, actor: GlobalFormId) -> bool {
        let u = self.under.get(&actor);
        u.is_some_and(|u| u.drew && matches!(u.act.deed, Deed::Cast(_)))
    }

    /// Who casts by order, what, whether with both hands and where to.
    pub(super) fn casts(
        &self,
    ) -> impl Iterator<Item = (GlobalFormId, &MagicItem, bool, Option<Vec3>)> {
        self.under.iter().filter_map(|(&id, u)| match &u.step {
            Step::Casting { item, at, .. } => {
                let dual = matches!(u.act.deed, Deed::Cast(c) if c.dual);
                Some((id, &**item, dual, Some(*at)))
            }
            _ => None,
        })
    }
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
            let talking = !matches!(u.step, Step::Saying(_)) && ai.is_talking(id);
            if !asked || talking || !self.can_act(ai, rt, id) {
                match u.step {
                    Step::Breath => self.spells.owe(id, "shoutStop"),
                    // It is not shouted or said a second time.
                    Step::Shouted | Step::Saying(_) if asked => ai.acted(id),
                    Step::Casting { .. } => self.owe_release(id, u.act),
                    Step::Aiming => self.spells.owe(id, "attackStop"),
                    _ => {}
                }
                self.lower(rt, id, &u);
                continue;
            }
            u.left -= dt;
            let go_on = match u.act.deed {
                Deed::Shout(shout) => {
                    self.shouting(ai, scales, rt, player, collision, id, &mut u, shout)
                }
                Deed::Say(topic) => Self::saying(rt, id, &mut u, topic),
                Deed::Cast(c) => {
                    self.casting_on(ai, scales, rt, player, collision, id, &mut u, c, dt)
                }
                Deed::Weapon(w) => {
                    self.using_weapon(ai, scales, rt, player, collision, id, &mut u, w)
                }
            };
            if go_on {
                self.spells.acting.under.insert(id, u);
            } else {
                self.lower(rt, id, &u);
                ai.acted(id);
            }
        }
        self.spells.acting.look_in -= dt;
        if self.spells.acting.look_in > 0.0 {
            return;
        }
        self.spells.acting.look_in = LOOK_EVERY;
        let ready: Vec<_> = ai.ready_acts().collect();
        for (id, package, act, at) in ready {
            if self.spells.acting.under.contains_key(&id) || !self.can_act(ai, rt, id) {
                continue;
            }
            let mut u = Underway {
                package,
                act,
                at,
                aimed: match act.target {
                    Target::Reference(r) => Some(r),
                    Target::LinkedReference(keyword) => rt.linked_reference(id, keyword),
                    _ => None,
                },
                left: 0.0,
                step: Step::Waiting,
                casts: 0,
                shots: 0,
                drew: false,
            };
            match act.deed {
                Deed::Shout(shout) => {
                    if rt.voice_recovery(id) > 0.0
                        || (act.hold_when_blocked && self.in_the_way(ai, rt, player, id, act, at))
                    {
                        continue;
                    }
                    u.left = NPC_SHOUT_AIM;
                    u.step = Step::Breath;
                    let words = rt.shout_words(id, shout);
                    rt.say_shout(id, shout, words, true);
                    self.spells.owe(id, "shoutStart");
                }
                // The line is asked for next frame.
                Deed::Say(_) => {}
                Deed::Cast(c) => u.casts = self.between(c.number).round().max(1.0) as u32,
                Deed::Weapon(w) => {
                    // Without the weapon it stands.
                    if self.armed(id, w.arm).is_none() {
                        continue;
                    }
                    u.casts = self.count((w.volleys, w.volleys));
                }
            }
            self.spells.acting.under.insert(id, u);
        }
    }

    /// Lowers what was raised for an act that ends or breaks off. A
    /// weapon drawn is left to the fighter, which fights with it or puts it
    /// away after [`CALM_TIME`] of peace, when its graph takes that. What
    /// broke the act off (a killmove, a fall, a fight) keeps its phase.
    fn lower(&mut self, rt: &Runtime, id: GlobalFormId, u: &Underway) {
        if !u.drew || rt.is_dead(id) {
            return;
        }
        if !matches!(u.act.deed, Deed::Weapon(_)) {
            self.spells.owe(id, "Unequip");
        } else if let Some(f) = self.fighters.get_mut(&id)
            && f.drawn
        {
            if f.phase == Phase::Calm {
                f.enter(Phase::Ready);
            }
            f.calm = 0.0;
        }
    }

    /// Before a load: the weapons drawn by order are away, as their acts
    /// start over.
    pub(super) fn drop_acts(&mut self) {
        let drawn: Vec<_> = self
            .spells
            .acting
            .under
            .iter()
            .filter(|(_, u)| u.drew && matches!(u.act.deed, Deed::Weapon(_)))
            .map(|(&id, _)| id)
            .collect();
        for id in drawn {
            self.put_back(id);
        }
        self.spells.acting = Default::default();
    }

    /// A step of a shout; false once the package is done.
    #[allow(clippy::too_many_arguments)]
    fn shouting(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        collision: Option<&CollisionWorld>,
        id: GlobalFormId,
        u: &mut Underway,
        shout: GlobalFormId,
    ) -> bool {
        if u.left > 0.0 {
            return true;
        }
        if matches!(u.step, Step::Shouted) {
            return false;
        }
        let Some(me) = Self::spot(ai, scales, id) else {
            return true;
        };
        let dir = Self::aim_at(ai, scales, player, u) - me.chest();
        match rt.shout_by_order(id, shout, usize::MAX) {
            Ok(shouted) => {
                let (from, aim) = (me.chest(), None);
                self.shout_goes(
                    ai, scales, rt, player, collision, id, shouted, from, dir, aim,
                );
                u.step = Step::Shouted;
                u.left = SHOUT_ENDS;
                true
            }
            // A shout the data does not have: the package is over,
            // or its scene would wait for it.
            Err(_) => {
                self.spells.owe(id, "shoutStop");
                false
            }
        }
    }

    /// A step of a `Say`; false once the package is done.
    fn saying(rt: &mut Runtime, id: GlobalFormId, u: &mut Underway, topic: GlobalFormId) -> bool {
        if let Step::Saying(line) = u.step {
            return u.left > 0.0 && rt.say_pending(line);
        }
        let to = match u.act.target {
            Target::Reference(r) => Some(r),
            _ => None,
        };
        // Too many lines wait: asked again next frame.
        if let Some(line) = rt.say_by_order(id, topic, to) {
            u.step = Step::Saying(line);
            u.left = LINE_WAIT;
        }
        true
    }

    /// Chest high for one that is somebody, where it is by now.
    fn aim_at(
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        player: (GlobalFormId, Vec3),
        u: &Underway,
    ) -> Vec3 {
        match u.act.target {
            Target::Reference(r) => {
                Self::spot_of(ai, scales, player, r).map_or(u.at, |s| s.chest())
            }
            _ => u.at,
        }
    }

    /// A step of a `UseMagic`; false once the package is done.
    #[allow(clippy::too_many_arguments)]
    fn casting_on(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        collision: Option<&CollisionWorld>,
        id: GlobalFormId,
        u: &mut Underway,
        c: Casts,
        dt: f32,
    ) -> bool {
        let casting = matches!(u.step, Step::Casting { .. });
        if !casting && u.left > 0.0 {
            return true;
        }
        if matches!(u.step, Step::Over) {
            return false;
        }
        let Some(me) = Self::spot(ai, scales, id) else {
            return true;
        };
        let (from, to) = (me.chest(), Self::aim_at(ai, scales, player, u));
        let item = match &u.step {
            Step::Casting { item, .. } => Arc::clone(item),
            _ => {
                // A spell the data does not have: over, as for a shout.
                let Some(item) = rt.magic_item(c.spell) else {
                    return false;
                };
                let dual = c.dual.then(|| rt.dual_cast_item(id, &item)).flatten();
                dual.unwrap_or(item)
            }
        };
        let stream = item.concentration();
        // A let go spell is aimed again as it goes; until then only a
        // stream is held by someone stepping in.
        let looks = !casting || stream || u.left <= 0.0;
        if looks
            && u.act.hold_when_blocked
            && Self::blocked(ai, rt, player, collision, id, u.act, &item, from, to)
        {
            if casting {
                self.owe_release(id, u.act);
                u.step = Step::Waiting;
                u.left = self.between(c.cooldown);
            } else {
                u.left = LOOK_EVERY;
            }
            return true;
        }
        if !casting {
            // Its graph casts with its hands up.
            if !u.drew && self.fighters.get(&id).is_none_or(|f| !f.drawn) {
                u.drew = true;
                u.left = HANDS_UP;
                self.spells.owe(id, "Magic_Equip");
                return true;
            }
            let time = self.between(c.time);
            u.left = match (stream, time > 0.0) {
                (false, _) if item.charge_time > 0.0 => time.max(item.charge_time),
                (false, false) => NPC_CAST_TIME,
                (true, false) => self.rng.range(NPC_STREAM.0, NPC_STREAM.1),
                _ => time,
            };
            for &left in hands(c.dual) {
                let begin = ["BeginCastRight", "BeginCastLeft"][usize::from(left)];
                self.spells.owe(id, begin);
            }
            u.step = Step::Casting {
                item,
                at: to,
                told: false,
            };
            return true;
        }
        if !stream && u.left > 0.0 {
            return true;
        }
        if let Step::Casting { at, told, .. } = &mut u.step {
            *at = to;
            if !stream {
                spell_sound(rt, &item, sound_type::RELEASE, id);
            }
            // Once for a stream, as it begins.
            if !std::mem::replace(told, true) {
                rt.spell_was_cast(id, item.id);
            }
        }
        self.deliver(
            ai,
            scales,
            rt,
            player,
            collision,
            Delivery {
                caster: id,
                item: &item,
                from,
                dir: to - from,
                aim: match u.act.target {
                    Target::Reference(r) if item.delivery == delivery::TARGET_ACTOR => Some(r),
                    _ => None,
                },
                seconds: stream.then_some(dt),
            },
        );
        if stream && u.left > 0.0 {
            return true;
        }
        self.owe_release(id, u.act);
        u.step = Step::Waiting;
        u.left = self.between(c.cooldown);
        if !c.repeat {
            u.casts = u.casts.saturating_sub(1);
            if u.casts == 0 {
                u.step = Step::Over;
                u.left = HANDS_UP;
            }
        }
        true
    }

    /// Owes `id`'s graph the end of its cast.
    fn owe_release(&mut self, id: GlobalFormId, act: Act) {
        let dual = matches!(act.deed, Deed::Cast(c) if c.dual);
        for &left in hands(dual) {
            let hand = if left { HAND_LEFT } else { HAND_RIGHT };
            self.spells.owe(id, RELEASE_EVENT[hand]);
        }
        self.spells.owe(id, "CastStop");
    }

    /// A number between the least and the most; a most below the least
    /// is the least, and what is no number of anything is 0.
    pub(super) fn between(&mut self, (least, most): (f32, f32)) -> f32 {
        let sane = |v: f32| {
            if v.is_finite() {
                v.clamp(0.0, MOST_CASTS)
            } else {
                0.0
            }
        };
        let (least, most) = (sane(least), sane(most));
        if most > least {
            self.rng.range(least, most)
        } else {
            least
        }
    }

    /// Whether another than the target is in the line of the cast of
    /// `item` from `from` to `to`, or near it.
    #[allow(clippy::too_many_arguments)]
    fn blocked(
        ai: &Ai,
        rt: &Runtime,
        player: (GlobalFormId, Vec3),
        collision: Option<&CollisionWorld>,
        id: GlobalFormId,
        act: Act,
        item: &MagicItem,
        from: Vec3,
        to: Vec3,
    ) -> bool {
        let reach = reach_of_spell(rt, item);
        if reach <= 0.0 {
            return false;
        }
        let other = |who: GlobalFormId| who != id && act.target != Target::Reference(who);
        let (hit, _) =
            Self::first_along(ai, rt, player, collision, from, to - from, reach, id, None);
        let line = (to - from).truncate().normalize_or_zero();
        let cone = BLOCKED_DEGREES.to_radians().cos();
        hit.is_some_and(other)
            || Self::bodies(ai, rt, player).into_iter().any(|b| {
                let off = (b.1 - from).truncate();
                other(b.0)
                    && off.length() <= reach
                    && off.normalize_or_zero().dot(line) > cone
                    && Self::open_to(collision, from, b.1, b.3)
            })
    }

    /// Whether one of `height` standing at `feet` is on the floor of
    /// `from` (a chest), no wall between: another cannot be in the way.
    pub(super) fn open_to(
        collision: Option<&CollisionWorld>,
        from: Vec3,
        feet: Vec3,
        height: f32,
    ) -> bool {
        let way = feet + Vec3::Z * height * 0.7 - from;
        way.z.abs() < PLAYER_HEIGHT
            && collision.is_none_or(|c| c.world_ray(from, way, way.length()).is_none())
    }

    /// Whether `id` is free to do what its package says.
    fn can_act(&self, ai: &Ai, rt: &Runtime, id: GlobalFormId) -> bool {
        !rt.is_dead(id)
            && !rt.is_disabled(id)
            && !rt.magic_flags(id).paralyzed
            && !rt.is_restrained(id)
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

/// The hands cast with, as `left`.
fn hands(dual: bool) -> &'static [bool] {
    if dual { &[false, true] } else { &[false] }
}
