//! Explosions going off (`EXPL`): whom they reach and what they do to
//! them. CK wiki, "Explosion" (<https://ck.uesp.net/wiki/Explosion>):
//!
//! - An explosion reaches a reference whose location, for an actor its
//!   feet, is within its radius.
//! - What stands between shields from it unless "Ignore LOS Check" is
//!   set; UESP "Skyrim:Elemental Bolt"
//!   (<https://en.uesp.net/wiki/Skyrim:Elemental_Bolt>) says explosive
//!   spells go by line of sight. TODO(unverified): the points looked at.
//!   Other actors shield nobody here.
//! - Its damage, its enchantment (through resistances, as any magic) and
//!   its knock down flag. Without "Knock Down Living Actors" those not
//!   killed "remain standing": only one it knocks down is moved, away at
//!   its force, the player by a shove. Nobody is shoved from the middle
//!   (within the own body's radius).
//! - A race "Not Pushable" is neither shoved nor thrown, one with "No
//!   Knockdowns" never thrown (CK wiki, "Race",
//!   <https://ck.uesp.net/wiki/Race>). TODO(unverified): that "Not
//!   Pushable" stops the knock down too, which the page does not say; a
//!   dragon would else be thrown down by its own mound's explosion as it
//!   rises at Kynesgrove.
//!
//! TODO(unverified), no page read settles them: damage is the same
//! anywhere in the radius; armour takes its share of it and difficulty
//! scales it, as of a weapon's; the force is the speed (units a second)
//! it throws actors at, up to [`MOST_PUSH`]; "Knock Down - By Formula"
//! knocks nobody down (the formula is not published); a spell's explosion
//! spares its caster, as the spell's area does, and a weapon's does not.
//!
//! Whoever shot or cast it is blamed; one a script placed and one an
//! object fired or cast with no blame are nobody's doing. The hazard it
//! leaves is [`super::hazards`]'. Not done: the push of loose things and
//! corpses, other objects left behind, chains.
//!
//! An explosion waits for the frame's [`Combat::resolve`]; a load or a
//! door drops what waits.

use std::collections::HashMap;

use glam::{Vec2, Vec3};
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_records::shout::expl_flags;
use sky_runtime::Explosion;
use sky_runtime::Runtime;
use sky_runtime::destruction::ObjectHit;
use sky_runtime::magic::{Cast, MagicItem};

use super::{Combat, hull};
use sky_ai::Ai;

/// Explosions waiting at once: more are not set off.
const MAX_WAITING: usize = 32;
/// The fastest an explosion pushes.
const MOST_PUSH: f32 = 1000.0;
/// How far above its point an explosion looks from, out of the floor.
pub(super) const LIFT: f32 = 16.0;
/// A surface this near over the point is the one it lies on.
const ON_SURFACE: f32 = 0.05;
/// Shares of an actor's height looked at: seen at either, it is reached.
const SEEN_AT: [f32; 2] = [0.5, 0.9];
/// `dunCGfakeForceBall1024`, `256` and `512` of `Skyrim.esm`: what
/// `dunCGfakeExplosionTriggerScript` places as Alduin passes in the
/// opening. Named fake, of 10000 damage and always knocking down, they
/// would kill who stands near; here they do nothing to anyone.
/// TODO(unverified): what keeps the original's from killing.
const FOR_SHOW: [u32; 3] = [0x000d_56ce, 0x000e_6d59, 0x000e_6d5d];

/// An explosion to set off.
#[derive(Debug, Clone)]
pub(super) struct SetOff {
    pub expl: GlobalFormId,
    pub at: Vec3,
    pub blame: Option<GlobalFormId>,
    pub spare: Option<GlobalFormId>,
    /// Whether it came there through the open air, as what an actor casts
    /// or shoots. Else it is at a thing's own place (a script's, an
    /// object's), often a little under the floor's mesh.
    pub flown: bool,
    /// Whether the host is to draw it (a spell's is drawn with the spell,
    /// a script's where the script's explosions are).
    pub draw: bool,
    /// A spell whose effects go on whom it reaches (a rune's).
    pub carries: Option<std::sync::Arc<MagicItem>>,
}

/// An explosion that went off, for the host's sight and sound.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WentOff {
    pub expl: GlobalFormId,
    pub at: Vec3,
    pub draw: bool,
    pub sounds: [Option<GlobalFormId>; 2],
}

#[derive(Debug, Default)]
pub(super) struct Blasts {
    waiting: Vec<SetOff>,
    went_off: Vec<WentOff>,
}

impl Blasts {
    pub(super) fn clear(&mut self) {
        self.waiting.clear();
        self.went_off.clear();
    }

    pub(super) fn add(&mut self, blast: SetOff) {
        if self.waiting.len() < MAX_WAITING && blast.at.is_finite() {
            self.waiting.push(blast);
        }
    }
}

/// Whether someone `height` tall standing at `feet` is in sight of an
/// explosion at `at`, `flown` there or not ([`SetOff::flown`]).
fn sees(
    collision: Option<&CollisionWorld>,
    (at, flown): (Vec3, bool),
    feet: Vec3,
    height: f32,
) -> bool {
    let Some(world) = collision else {
        return true;
    };
    // Under what hangs over one that flew: halfway there. The landscape
    // never does. What is over the others is the floor they lie in.
    let lift = match world.fixed_hit(at, Vec3::Z, LIFT) {
        Some(h) if flown && h.instance.is_some() && h.distance > ON_SURFACE => h.distance * 0.5,
        _ => LIFT,
    };
    let from = at + Vec3::Z * lift;
    SEEN_AT.iter().any(|share| {
        let to = feet + Vec3::Z * height * share - from;
        let len = to.length();
        // No instance is passed over, only what the explosion is in.
        len < 1.0 || world.world_ray_past(u64::MAX, from, to, len).is_none()
    })
}

impl Combat {
    /// Sets off the `EXPL` `expl` at `at` at the next
    /// [`Combat::resolve`], `blame` having done it.
    pub fn set_off(&mut self, expl: GlobalFormId, at: Vec3, blame: Option<GlobalFormId>) {
        self.spells.blasts.add(SetOff {
            expl,
            at,
            blame,
            spare: None,
            flown: false,
            draw: false,
            carries: None,
        });
    }

    /// The explosions that went off since the last call.
    pub fn take_went_off(&mut self) -> Vec<WentOff> {
        std::mem::take(&mut self.spells.blasts.went_off)
    }

    /// Sets off what waits.
    pub(super) fn explosions(
        &mut self,
        ai: &Ai,
        scales: &HashMap<GlobalFormId, f32>,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        collision: Option<&CollisionWorld>,
    ) {
        for b in std::mem::take(&mut self.spells.blasts.waiting) {
            let Some(e) = rt.explosion(b.expl) else {
                continue;
            };
            if self.spells.blasts.went_off.len() < MAX_WAITING {
                self.spells.blasts.went_off.push(WentOff {
                    expl: b.expl,
                    at: b.at,
                    draw: b.draw,
                    sounds: e.sounds,
                });
            }
            if FOR_SHOW.contains(&u32::try_from(b.expl.0).unwrap_or(0)) {
                continue;
            }
            if let Some(imod) = e.image_space
                && player.1.distance(b.at) <= e.image_space_radius
            {
                rt.apply_modifier(imod);
            }
            for (id, feet, radius, height) in Self::bodies(ai, rt, player) {
                // A NaN anywhere reaches nobody.
                let near = e.radius > 0.0 && hull::within(ai, id, feet, b.at, e.radius);
                if !near || Some(id) == b.spare {
                    continue;
                }
                let scale = scales.get(&id).copied().unwrap_or(1.0);
                if e.flags & expl_flags::IGNORE_LOS == 0
                    && !sees(collision, (b.at, b.flown), feet, height * scale)
                {
                    continue;
                }
                if rt.is_ghost(id) || rt.magic_flags(id).ethereal {
                    continue;
                }
                self.blown(ai, rt, player, &e, &b, id, (feet, radius));
            }
            if let Some(hazard) = e.leaves {
                self.hazards.add(hazard, b.at, (b.blame, b.spare), None);
            }
            Self::blown_things(rt, collision, &e, &b);
        }
    }

    /// The things that break within the explosion `b` take its damage and
    /// hear of it (`OnHit` with the explosion): by the CK wiki
    /// ("Explosion"), a reference whose location is within the radius.
    fn blown_things(
        rt: &mut Runtime,
        collision: Option<&CollisionWorld>,
        e: &Explosion,
        b: &SetOff,
    ) {
        if e.radius.is_nan() || e.radius <= 0.0 {
            return;
        }
        for t in rt.breakables() {
            let at = Vec3::from(t.position);
            // A NaN anywhere reaches nothing.
            if at.distance(b.at) > e.radius || !at.is_finite() || !b.at.is_finite() {
                continue;
            }
            // Its own collision does not shield it, nor the floor it lies
            // in: an oil pool's origin is often a little under the mesh.
            if e.flags & expl_flags::IGNORE_LOS == 0
                && let Some(world) = collision
            {
                let from = b.at + Vec3::Z * LIFT;
                let to = at + Vec3::Z * LIFT - from;
                let len = to.length();
                if len >= 1.0 && world.world_ray_past(t.id.0, from, to, len).is_some() {
                    continue;
                }
            }
            let hit = ObjectHit {
                attacker: b.blame,
                source: Some(b.expl),
                damage: e.damage,
                ..Default::default()
            };
            rt.hit_object(t.id, hit);
        }
    }

    /// What the explosion `b` does to `id`, a body `radius` wide
    /// standing at `feet`.
    #[allow(clippy::too_many_arguments)]
    fn blown(
        &mut self,
        ai: &Ai,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        e: &Explosion,
        b: &SetOff,
        id: GlobalFormId,
        (feet, radius): (Vec3, f32),
    ) {
        if e.damage > 0.0 {
            let by = b.blame.unwrap_or(GlobalFormId::NULL);
            let damage =
                e.damage * (1.0 - self.armor_of(rt, id)) * self.difficulty_mult(player.0, by, id);
            // Asked before the health goes, as for a blow.
            let begun = rt.was_assaulted(id);
            let enemy = (b.blame).is_some_and(|a| self.enemy_of_its_own(rt, id, a, begun));
            let outcome = rt.damage_health(id, b.blame, damage);
            if let Some(a) = b.blame
                && a != id
            {
                self.after_hit(rt, a, id, (enemy, begun), outcome, true, (e.damage, damage));
            }
        }
        for item in [&e.enchantment, &b.carries].into_iter().flatten() {
            self.enchant(rt, b.blame, id, item);
        }
        let speed = e.force.min(MOST_PUSH);
        let knocks = e.flags & expl_flags::KNOCK_DOWN_ALWAYS != 0 && speed > 0.0;
        if !knocks || rt.is_dead(id) || !rt.actor_is_pushable(id) {
            return;
        }
        let off = (feet - b.at).truncate();
        let away = match off.length() > radius {
            true => off.normalize_or_zero(),
            false => Vec2::ZERO,
        };
        let push = (away * speed).extend(0.0);
        if id != player.0 {
            self.throw_down(ai, rt, player, id, push + Vec3::Z * speed * 0.25);
        } else if away != Vec2::ZERO && rt.actor_can_be_knocked_down(id) {
            // The player is never thrown: a shove stands for it.
            self.stagger_player(id, Some(1.0));
            *self.spells.player_knock.get_or_insert(Vec3::ZERO) += push;
        }
    }

    pub(super) fn enchant(
        &mut self,
        rt: &mut Runtime,
        blame: Option<GlobalFormId>,
        target: GlobalFormId,
        item: &std::sync::Arc<MagicItem>,
    ) {
        match blame {
            Some(a) => {
                // Its effects have no area of their own; the explosion is.
                self.touch_in(rt, a, target, item, None, false, true);
                self.show_hit(target, item, false);
            }
            None => {
                rt.apply_magic(Cast {
                    item,
                    target,
                    caster: None,
                    seconds: None,
                    splash: false,
                });
                self.show_hit(target, item, false);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archery::{Arrow, ByOrder, Flight};

    /// An exploding bolt of a practice (`DoNoDamage`) sets nothing off.
    #[test]
    fn a_practice_shot_does_not_explode() {
        let order = |harmless| ByOrder {
            target: None,
            at: Vec3::ZERO,
            harmless,
            sure: false,
            quiet: true,
        };
        let mut bolt = Arrow {
            id: 1,
            shooter: GlobalFormId::new(0, 1),
            weapon: None,
            ammo: GlobalFormId::new(0, 2),
            model: String::new(),
            position: Vec3::ZERO,
            velocity: Vec3::X,
            flight: Flight::of(None),
            raw: 0.0,
            age: 0.0,
            flown: 0.0,
            stuck: None,
            spell: None,
            trap: None,
            burst: Some(GlobalFormId::new(0, 3)),
            order: Some(order(true)),
        };
        let mut combat = Combat::default();
        combat.burst(&bolt, Vec3::ZERO);
        assert!(combat.spells.blasts.waiting.is_empty());
        bolt.order = Some(order(false));
        combat.burst(&bolt, Vec3::ZERO);
        assert_eq!(combat.spells.blasts.waiting.len(), 1);
    }
}
