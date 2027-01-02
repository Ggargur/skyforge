//! `UseWeapon` by order ([`sky_ai::Uses`]; CK wiki "UseWeapon
//! (Procedure)", <https://ck.uesp.net/wiki/UseWeapon_(Procedure)>): the
//! actor draws the weapon the package names and swings it or shoots at the
//! target, in volleys, for good or for a number of them.
//!
//! A practice blow or shot (`DoNoDamage`) is no attack and no crime: it is
//! never the player's, takes nothing off and starts no fight, and its
//! arrow passes anyone who is not the target. The target hears `OnHit` of
//! it. Without `DoNoDamage` the blow is as any other, and starts a fight
//! only with `AllowCombatStart`; with `AlwaysHit` the target takes it
//! wherever the arrow or the arc went. Nobody walks into it because, with
//! `HoldWhenBlocked`, the actor waits while another than the target is in
//! the line to it (`fAIAimBlockedToleranceDegrees`, 10) or in the half
//! circle before the actor of `fAIAimBlockedHalfCircleDistance` (250; CK
//! wiki "FAIAimBlockedHalfCircleDistance",
//! <https://ck.uesp.net/wiki/FAIAimBlockedHalfCircleDistance>).
//!
//! The actor uses what it holds: it does not look for or pick up a weapon
//! (the templates' `Find` and `Acquire`), nor use up arrows.
//!
//! TODO(unverified): that a number of shots or volleys of 0 is one; the
//! seconds a swing and its follow through take; that line and half circle
//! are judged on the ground, among those within a body's height and no wall
//! away; that a
//! blow reaches a thing [`THING_SLACK`] further than an actor's reach; and
//! that one whose target died is done.

use sky_ai::{Arm, Uses};

use super::package_act::{LOOK_EVERY, Step, Underway};
use super::*;
use crate::archery::ByOrder;

/// `fAIAimBlockedHalfCircleDistance`.
const HALF_CIRCLE: f32 = 250.0;
/// `fAIAimBlockedToleranceDegrees`.
const TOLERANCE: f32 = 10.0;
/// Seconds after a swing's hit before the next one.
const FOLLOW: f32 = SWING_HIT * 1.5;
/// Seconds to get the weapon out.
const DRAW: f32 = 1.0;
/// How near the mark a stray practice arrow still counts as on it.
const NEAR_MARK: f32 = 64.0;
/// How much further than its reach a blow meets a thing.
const THING_SLACK: f32 = 64.0;
/// Attacks in a volley, and volleys, at most.
const MOST: f32 = 1000.0;

/// `f` has its weapon out for an order: ready, also when it was putting
/// it away, so that a fight that breaks the act off does not draw it again.
fn draw_by_order(f: &mut Fighter, ranged: bool) {
    f.drawn = true;
    f.ranged = ranged;
    // A ready fighter long at peace puts its weapon away.
    f.calm = 0.0;
    if matches!(f.phase, Phase::Calm | Phase::Sheathing) {
        f.enter(Phase::Ready);
    }
}

impl Combat {
    /// Whether `id` uses a ranged weapon for `arm`; None when it holds
    /// none that fits.
    pub(super) fn armed(&self, id: GlobalFormId, arm: Arm) -> Option<bool> {
        let gear = self.gear.get(&id)?;
        let (melee, ranged) = (gear.weapon.is_some(), gear.can_shoot());
        match arm {
            Arm::Melee => melee.then_some(false),
            Arm::Ranged => ranged.then_some(true),
            Arm::Form(f) if ranged && gear.ranged.as_ref().is_some_and(|w| w.form == f) => {
                Some(true)
            }
            Arm::Any | Arm::Form(_) => (melee || ranged).then_some(!melee),
        }
    }

    /// The number of volleys or shots, at least one.
    pub(super) fn count(&mut self, range: (f32, f32)) -> u32 {
        self.between(range).round().clamp(1.0, MOST) as u32
    }

    /// Puts the weapon away that was drawn for an order.
    pub(super) fn put_back(&mut self, id: GlobalFormId) {
        let Some(f) = self.fighters.get_mut(&id) else {
            return;
        };
        if std::mem::replace(&mut f.drawn, false) {
            self.weapon_changes.push((id, None));
        }
    }

    /// A step of a `UseWeapon`; false once the package is done.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn using_weapon(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        collision: Option<&CollisionWorld>,
        id: GlobalFormId,
        u: &mut Underway,
        w: Uses,
    ) -> bool {
        // Not put away by the fighter's peace while it is used.
        if u.drew
            && let Some(f) = self.fighters.get_mut(&id)
        {
            f.calm = 0.0;
        }
        if u.left > 0.0 {
            return true;
        }
        if matches!(u.step, Step::Over) {
            return false;
        }
        let Some(ranged) = self.armed(id, w.arm) else {
            return true;
        };
        let Some(me) = Self::spot(ai, scales, id) else {
            return true;
        };
        let actor = u.aimed.and_then(|t| Self::spot_of(ai, scales, player, t));
        if actor.is_some() && u.aimed.is_some_and(|t| rt.is_dead(t)) {
            return false;
        }
        let to = actor.map_or(u.at, |s| s.chest());
        let order = ByOrder {
            target: u.aimed,
            at: to,
            harmless: w.harmless,
            sure: w.always_hit,
            quiet: !w.starts_fight,
        };
        let held = u.act.hold_when_blocked
            && matches!(u.step, Step::Waiting | Step::Aiming)
            && Self::barred(ai, rt, player, collision, id, u.aimed, &me, to);
        if held {
            if matches!(u.step, Step::Aiming) {
                self.spells.owe(id, "attackStop");
            }
            u.step = Step::Waiting;
            u.left = LOOK_EVERY;
            return true;
        }
        match u.step {
            Step::Waiting if !u.drew => {
                u.drew = true;
                u.left = DRAW;
                let f = self.fighters.entry(id).or_insert_with(|| Fighter::new(0.0));
                draw_by_order(f, ranged);
                self.weapon_changes.push((id, Some(u8::from(ranged))));
                let draw = if ranged { "DrawRanged" } else { "DrawMelee" };
                self.spells.owe(id, draw);
            }
            Step::Waiting => {
                if u.shots == 0 {
                    u.shots = self.count(w.shots);
                }
                if ranged {
                    let bow = self.gear.get(&id).and_then(|g| g.ranged.as_ref());
                    let speed = bow.map_or(1.0, |w| w.info.speed);
                    let crossbow = Self::has_crossbow(self.gear.get(&id));
                    u.left =
                        archery::full_draw_time(speed) + self.rng.range(AIM_HOLD.0, AIM_HOLD.1);
                    u.step = Step::Aiming;
                    self.spells.owe(id, bow_start_event(crossbow));
                } else {
                    u.left = SWING_HIT;
                    u.step = Step::Swinging;
                    self.spells.owe(id, Swing::Right.event(w.power));
                }
            }
            Step::Aiming => {
                self.spells.owe(id, "attackRelease");
                self.loose_by_order(rt, id, me.chest(), to, order);
                u.step = Step::Followed;
                u.left = FOLLOW;
            }
            Step::Swinging => {
                self.swing_by_order(ai, scales, rt, player, id, w.power, order);
                u.step = Step::Followed;
                u.left = FOLLOW;
            }
            _ => {
                u.step = Step::Waiting;
                u.shots = u.shots.saturating_sub(1);
                if u.shots > 0 {
                    return true;
                }
                if !w.repeat {
                    u.casts = u.casts.saturating_sub(1);
                    if u.casts == 0 {
                        u.step = Step::Over;
                        return true;
                    }
                }
                u.left = w.pause.map_or(0.0, |p| self.between(p));
            }
        }
        true
    }

    /// Looses an arrow from `from` at `to`; NPCs do not use theirs up.
    fn loose_by_order(
        &mut self,
        rt: &Runtime,
        id: GlobalFormId,
        from: Vec3,
        to: Vec3,
        order: ByOrder,
    ) {
        let Some(g) = self.gear.get(&id) else {
            return;
        };
        let (Some(w), Some(ammo)) = (&g.ranged, &g.ammo) else {
            return;
        };
        let skill = NAMES
            .get(w.info.skill as usize)
            .and_then(|n| rt.actor_value(id, n))
            .unwrap_or(0.0);
        let raw = archery::shot_damage(
            f32::from(w.info.damage),
            ammo.info.damage,
            skill,
            1.0,
            self.config.damage_range(false),
        );
        let flight = Flight::of(ammo.projectile.as_ref());
        let aim = archery::aim(from, to, flight.speed, flight.gravity);
        let spread = if order.sure {
            0.0
        } else {
            self.config.npc_spread
        };
        let (a, b) = (self.rng.range(0.0, 1.0), self.rng.range(0.0, 1.0));
        let dir = archery::spread(aim, spread, a, b);
        let raw = if order.harmless { 0.0 } else { raw };
        self.arrows.launch(id, w, ammo, from, dir, 1.0, raw);
        if let Some(arrow) = self.arrows.list.last_mut() {
            arrow.order = Some(order);
        }
    }

    /// A swing by order reaches its hit.
    #[allow(clippy::too_many_arguments)]
    fn swing_by_order(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        id: GlobalFormId,
        power: bool,
        order: ByOrder,
    ) {
        let (Some(me), Some(target)) = (Self::spot(ai, scales, id), order.target) else {
            return;
        };
        let reach = self.swing_reach(rt, id, Swing::Right) * me.scale;
        let meets = match Self::spot_of(ai, scales, player, target) {
            Some(foe) => hull::arc_meets(ai, (id, &me), (target, &foe), (me.yaw, HIT_CONE, reach)),
            None => (order.at - me.feet).truncate().length() <= reach + THING_SLACK,
        };
        if !order.sure && !meets {
            return;
        }
        let mult = self.attack_info(rt, id, Swing::Right, power).damage_mult;
        let (raw, weapon) = self.swing(rt, id, sky_runtime::magic::HAND_RIGHT, mult);
        let blow = (id, weapon, raw, power, BlowKind::Melee);
        self.blow_by_order(ai, scales, rt, player, blow, target, order);
    }

    /// A blow or an arrow of an order meets `target`.
    #[allow(clippy::too_many_arguments)]
    fn blow_by_order(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        (attacker, source, raw, power, kind): (
            GlobalFormId,
            Option<GlobalFormId>,
            f32,
            bool,
            BlowKind,
        ),
        target: GlobalFormId,
        order: ByOrder,
    ) {
        let damage = if order.harmless { 0.0 } else { raw };
        if Self::spot_of(ai, scales, player, target).is_none() {
            let hit = ObjectHit {
                attacker: Some(attacker),
                source,
                damage,
                power,
                ..Default::default()
            };
            rt.hit_object(target, hit);
        } else if rt.is_dead(target) {
        } else if order.harmless {
            if target != player.0 {
                rt.hit(Hit {
                    target,
                    attacker: Some(attacker),
                    source,
                    damage,
                    power,
                    blocked: false,
                });
            }
        } else {
            self.apply(
                rt,
                Strike {
                    attacker,
                    target,
                    source,
                    hand: sky_runtime::magic::HAND_RIGHT,
                    raw,
                    power,
                    blocking: false,
                    kind,
                    quiet: order.quiet,
                },
            );
        }
    }

    /// The arrow of an order meets `target`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn ordered_hit(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        arrow: &Arrow,
        target: GlobalFormId,
        order: ByOrder,
    ) {
        let blow = (
            arrow.shooter,
            arrow.weapon,
            arrow.raw,
            false,
            BlowKind::Shot,
        );
        self.blow_by_order(ai, scales, rt, player, blow, target, order);
    }

    /// The arrow of an order stopped short of an actor: its target is hit
    /// all the same when sure, or a thing when it stopped on it.
    pub(super) fn order_ends(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        arrow: &Arrow,
    ) {
        let Some((order, target)) = arrow.order.and_then(|o| Some((o, o.target?))) else {
            return;
        };
        let on_thing = Self::spot_of(ai, scales, player, target).is_none()
            && arrow.position.distance(order.at) <= NEAR_MARK;
        if order.sure || on_thing {
            self.ordered_hit(ai, scales, rt, player, arrow, target, order);
        }
    }

    /// Whether another than `target` is in the line from `me` to `to`, or
    /// close before it.
    #[allow(clippy::too_many_arguments)]
    fn barred(
        ai: &Ai,
        rt: &Runtime,
        player: (GlobalFormId, Vec3),
        collision: Option<&CollisionWorld>,
        id: GlobalFormId,
        target: Option<GlobalFormId>,
        me: &Spot,
        to: Vec3,
    ) -> bool {
        let line = (to - me.feet).truncate();
        let ahead = line.normalize_or_zero();
        let cone = TOLERANCE.to_radians().cos();
        Self::bodies(ai, rt, player).into_iter().any(|b| {
            let off = (b.1 - me.feet).truncate();
            let away = off.length();
            b.0 != id
                && Some(b.0) != target
                && (away <= HALF_CIRCLE && off.dot(ahead) > 0.0
                    || away <= line.length() && off.normalize_or_zero().dot(ahead) > cone)
                && Self::open_to(collision, me.chest(), b.1, b.3)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draw_by_order_leaves_the_fighter_ready() {
        // Its first, and one that takes back a sheathing.
        for phase in [Phase::Calm, Phase::Sheathing] {
            let mut f = Fighter::new(0.0);
            f.enter(phase);
            f.calm = CALM_TIME * 2.0;
            draw_by_order(&mut f, true);
            assert!(f.drawn && f.ranged, "{phase:?}");
            assert_eq!(f.calm, 0.0, "{phase:?}");
            assert_eq!(f.phase, Phase::Ready, "{phase:?}");
        }
        // What has it busy goes on.
        let mut f = Fighter::new(0.0);
        f.enter(Phase::Staggered);
        draw_by_order(&mut f, false);
        assert_eq!(f.phase, Phase::Staggered);
    }
}
