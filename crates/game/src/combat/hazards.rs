//! What stays on the ground and casts on whoever stands in it (`HAZD`,
//! [`sky_runtime::Hazard`]): the burning oil an explosion leaves, the
//! flames of a fire plate that its script places. CK wiki, "Hazard"
//! (<https://ck.uesp.net/wiki/Hazard>): its spell goes on the actors
//! within its radius every target interval, never on its caster; it
//! lasts its lifetime, one of 0 until it is taken away; past its limit
//! the oldest goes.
//!
//! An actor is within as for an explosion, by its feet. What it does is
//! blamed on whoever is to blame for what left it. Its caster is the one
//! the explosion spares (the caster of the spell that set it off): oil a
//! player lit burns the player too, as UESP "Skyrim:Traps"
//! (<https://en.uesp.net/wiki/Skyrim:Traps>) has it burn "anyone touched
//! by the flames". TODO(unverified): that the first cast comes at once.
//!
//! Hazards are not saved, as object streams are not: a load or a door
//! ends them.

use std::sync::Arc;

use glam::Vec3;
use sky_ai::Ai;
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_runtime::{Hazard, Runtime};

use super::blast::LIFT;
use super::{Combat, hull};

/// Hazards at once: the oldest goes when one more comes.
const MAX_HAZARDS: usize = 32;
/// The shortest time between two casts: no record asks for less.
const MIN_INTERVAL: f32 = 0.1;
/// How far under its point one that drops looks for the ground.
const DROP: f32 = 4096.0;

/// A hazard that stands, for the host to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct Standing {
    /// Never given again.
    pub key: u64,
    pub at: Vec3,
    pub model: Option<String>,
}

#[derive(Debug)]
struct One {
    base: GlobalFormId,
    at: Vec3,
    blame: Option<GlobalFormId>,
    /// Its caster, never touched.
    spared: Option<GlobalFormId>,
    /// A spell's own: only its caster's enemies are touched.
    owned: bool,
    /// The reference a script placed: it goes with it.
    of: Option<GlobalFormId>,
    /// Read at the first step.
    def: Option<Arc<Hazard>>,
    key: u64,
    age: f32,
    /// Seconds to the next cast.
    next: f32,
}

#[derive(Debug, Default)]
pub(super) struct Hazards {
    list: Vec<One>,
    made: u64,
}

impl Hazards {
    pub(super) fn clear(&mut self) {
        self.list.clear();
    }

    pub(super) fn add(
        &mut self,
        base: GlobalFormId,
        at: Vec3,
        (blame, spared): (Option<GlobalFormId>, Option<GlobalFormId>),
        of: Option<GlobalFormId>,
    ) {
        if !at.is_finite() {
            return;
        }
        if self.list.len() >= MAX_HAZARDS {
            self.list.remove(0);
        }
        self.made += 1;
        self.list.push(One {
            base,
            at,
            blame,
            spared,
            owned: false,
            of,
            def: None,
            key: self.made,
            age: 0.0,
            next: 0.0,
        });
    }

    /// The hazard a Spawn Hazard effect leaves, `owner`'s (CK wiki "Magic
    /// Effect": owned by the caster, so it only hits enemies).
    /// TODO(unverified): its spell is not scaled with the effect's
    /// magnitude, as the page says the original scales it.
    pub(super) fn add_owned(
        &mut self,
        base: GlobalFormId,
        at: Vec3,
        owner: Option<GlobalFormId>,
    ) {
        let before = self.made;
        self.add(base, at, (owner, owner), None);
        if self.made > before
            && let Some(h) = self.list.last_mut()
        {
            h.owned = owner.is_some();
        }
    }
}

impl Combat {
    /// Puts the hazard `base` at `at` from the next [`Combat::resolve`];
    /// `of` is the reference a script placed for it.
    pub fn place_hazard(
        &mut self,
        base: GlobalFormId,
        at: Vec3,
        blame: Option<GlobalFormId>,
        of: Option<GlobalFormId>,
    ) {
        self.hazards.add(base, at, (blame, None), of);
    }

    /// The hazards standing now.
    pub fn hazards(&self) -> impl Iterator<Item = Standing> + '_ {
        (self.hazards.list.iter()).filter_map(|h| {
            Some(Standing {
                key: h.key,
                at: h.at,
                model: h.def.as_ref()?.model.clone(),
            })
        })
    }

    /// `dt` seconds of the hazards.
    pub(super) fn hazard_step(
        &mut self,
        ai: &Ai,
        rt: &mut Runtime,
        player: (GlobalFormId, Vec3),
        collision: Option<&CollisionWorld>,
        dt: f32,
    ) {
        if self.hazards.list.is_empty() {
            return;
        }
        let mut list = std::mem::take(&mut self.hazards.list);
        // Enemies: those the owner fights and those who fight it.
        let fighters = &self.fighters;
        let enemies = |a: GlobalFormId, b: GlobalFormId| {
            fighters.get(&a).and_then(|f| f.target) == Some(b)
                || fighters.get(&b).and_then(|f| f.target) == Some(a)
        };
        // The newest first, to keep each kind within its limit.
        let mut kinds: Vec<GlobalFormId> = Vec::with_capacity(list.len());
        let mut over = Vec::new();
        for h in list.iter_mut().rev() {
            if h.def.is_none() {
                h.def = rt.hazard(h.base).map(Arc::new);
                // Onto the ground under it, looked for from a little over
                // it: an oil pool's origin is often under the floor's mesh.
                if h.def.as_ref().is_some_and(|d| d.drops)
                    && let Some(world) = collision
                    && let Some(down) = world.fixed_hit(h.at + Vec3::Z * LIFT, -Vec3::Z, DROP)
                {
                    h.at.z += LIFT + 1.0 - down.distance;
                }
            }
            let Some(def) = &h.def else {
                over.push(h.key);
                continue;
            };
            let newer = kinds.iter().filter(|&&k| k == h.base).count();
            kinds.push(h.base);
            if def.limit > 0 && newer >= def.limit as usize {
                over.push(h.key);
            }
        }
        let mut casts = Vec::new();
        list.retain_mut(|h| {
            let Some(def) = h.def.clone() else {
                return false;
            };
            h.age += dt.max(0.0);
            let spent = def.lifetime > 0.0 && h.age >= def.lifetime;
            if spent || over.contains(&h.key) || h.of.is_some_and(|r| !rt.still_placed(r)) {
                return false;
            }
            h.next -= dt.max(0.0);
            if h.next <= 0.0 {
                h.next = def.interval.max(MIN_INTERVAL);
                if let Some(item) = &def.spell
                    && def.radius > 0.0
                {
                    for (id, feet, _, _) in Self::bodies(ai, rt, player) {
                        let inside = hull::within(ai, id, feet, h.at, def.radius);
                        let friend = h.owned && h.spared.is_some_and(|o| !enemies(o, id));
                        let spared = Some(id) == h.spared || friend || rt.is_ghost(id);
                        if inside && !spared && !rt.magic_flags(id).ethereal {
                            // Nobody attacks oneself.
                            let by = h.blame.filter(|&b| b != id);
                            casts.push((by, id, Arc::clone(item)));
                        }
                    }
                }
            }
            true
        });
        self.hazards.list = list;
        for (by, id, item) in casts {
            self.enchant(rt, by, id, &item);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hazards_are_bounded_and_stand_somewhere() {
        let mut h = Hazards::default();
        h.add(GlobalFormId(1), Vec3::NAN, (None, None), None);
        assert!(h.list.is_empty());
        for n in 0..100 {
            h.add(GlobalFormId(n), Vec3::ZERO, (None, None), None);
        }
        assert_eq!(h.list.len(), MAX_HAZARDS);
        // The oldest went, and no key is given twice.
        assert_eq!(h.list[0].key, 101 - MAX_HAZARDS as u64);
        h.clear();
        h.add(GlobalFormId(1), Vec3::ZERO, (None, None), None);
        assert_eq!(h.list[0].key, 101);
    }
}
