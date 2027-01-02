//! What an actor a trade ([`crate::follower_trade`]) or a script's outfit
//! ([`sky_runtime::outfits`]) dressed wears and fights with, and what is
//! left on a looted body: put on it whenever the records' look is back (a
//! cell or a save loaded), and taken off when a load forgets it. Without
//! one this does nothing.
//!
//! A body (UESP "Skyrim talk:Waking Nightmare" speaks of one stripped
//! naked) wears what it wore less the armor, weapons and ammunition taken
//! from it ([`Runtime::taken_gear`]), the skin beneath. Its bow stays
//! without its arrows, and the quiver goes with the last of them.
//! TODO(unverified): that a piece put back on a body does not show before
//! it is raised (UESP "Skyrim:Dead Thrall" says a thrall equips it), and
//! that the original takes the quiver off.
//!
//! A dead one that only a trade dressed, with nothing taken, is left as it
//! is; one a load made whole again is dressed again.

use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_render::ActorRecipe;
use sky_runtime::Runtime;
use sky_world::World;
use sky_world::actors::AppearanceOptions;

use super::LiveAi;
use crate::combat::Gear;
use crate::scripts::ScriptHost;

/// `gear` without what was `taken` (sorted).
fn without(mut gear: Gear, taken: &[GlobalFormId]) -> Gear {
    let gone = |f| taken.binary_search(&f).is_ok();
    gear.weapon.take_if(|w| gone(w.form));
    gear.left.take_if(|w| gone(w.form));
    gear.ranged.take_if(|w| gone(w.form));
    gear.ammo.take_if(|a| gone(a.form));
    gear.armor.retain(|a| !a.form.is_some_and(gone));
    gear
}

/// What a dressed actor was last given.
pub(super) struct Dressed {
    /// The inventory revision it was chosen at.
    revision: u64,
    gear: Gear,
    recipe: Option<Arc<ActorRecipe>>,
    /// Chosen for a looted body: chosen again when a load makes it whole.
    looted: bool,
}

fn recipe_of(
    world: &World<'_>,
    rt: &Runtime,
    base: GlobalFormId,
    id: GlobalFormId,
    gear: &Gear,
) -> Option<Arc<ActorRecipe>> {
    let options = AppearanceOptions {
        worn: Some(crate::follower_trade::armor_records(rt, gear)),
        ..AppearanceOptions::default()
    };
    let mut a = world.actor_appearance_with(base, id, &options).ok()?;
    a.weapon = gear.weapon.clone();
    a.left = gear.left.clone();
    a.ranged = gear.ranged.clone().zip(gear.ammo.clone());
    let mut recipe = crate::adapt::actor_recipe(&a);
    // A bow is drawn without arrows too.
    if let (Some(bow), None) = (&gear.ranged, &gear.ammo) {
        recipe.parts.extend(crate::adapt::weapon_part(bow));
    }
    crate::player_body::add_bowless_ammo(&mut recipe, gear);
    Some(Arc::new(recipe))
}

impl LiveAi {
    pub(super) fn dress_actors(&mut self, world: &World<'_>, host: Option<&mut ScriptHost>) {
        let Some(h) = host else { return };
        let Some(rt) = h.runtime() else { return };
        // Those a trade or a script's outfit dressed, and those whose
        // gear was taken (looted bodies, the disarmed), sorted.
        let looted = rt.stripped_actors();
        let mut list = rt.dressed_actors();
        list.extend(rt.outfitted_actors());
        list.extend(&looted);
        list.sort_unstable();
        list.dedup();
        let gone: Vec<_> = self
            .dressed
            .keys()
            .copied()
            .filter(|id| list.binary_search(id).is_err())
            .collect();
        for id in gone {
            // Kept until it is read again (after a load): the host may
            // still draw it as it was given.
            let Some(k) = self.known.get(&id) else {
                continue;
            };
            self.dressed.remove(&id);
            if self.driver.ai.actor(id).is_some() {
                self.driver.combat.set_gear(id, k.gear.clone());
            }
            if let Some(recipe) = &k.recipe {
                h.set_look(id, recipe.clone());
            }
        }
        for id in list {
            let Some(rt) = h.runtime() else { return };
            let (Some(k), Some(base)) = (self.known.get(&id), rt.base_of(id)) else {
                continue;
            };
            // A body keeps the clothes a script put on it; a trade's
            // pick is left as it was, unless looted.
            let dead = rt.is_dead(id);
            let loot = looted.binary_search(&id).is_ok();
            let was_looted = self.dressed.get(&id).is_some_and(|d| d.looted);
            if dead && !loot && !was_looted && rt.outfit_pieces(id).is_none() {
                continue;
            }
            let revision = rt.inventory_revision();
            if self.dressed.get(&id).is_none_or(|d| d.revision != revision) {
                let dual = k.gear.left.is_some();
                let taken = if loot { rt.taken_gear(id) } else { Vec::new() };
                // What it wore: a dressed one's pick with what was taken
                // still there, else the record's.
                let dressed = rt.is_dressed(id) || rt.outfit_pieces(id).is_some();
                let worn = if loot && !dressed && dead {
                    k.gear.clone()
                } else if loot && !dressed {
                    // A living one whose weapon is gone takes its next.
                    let mut g = k.gear.clone();
                    let held = [&g.weapon, &g.left, &g.ranged];
                    let lost = (held.iter().copied().flatten())
                        .any(|w| taken.binary_search(&w.form).is_ok());
                    if lost {
                        let next = crate::follower_trade::best_gear_with(world, rt, id, dual, &[]);
                        (g.weapon, g.left, g.ranged, g.ammo) =
                            (next.weapon, next.left, next.ranged, next.ammo);
                    }
                    g
                } else {
                    crate::follower_trade::best_gear_with(world, rt, id, dual, &taken)
                };
                let gear = without(worn, &taken);
                match self.dressed.get_mut(&id) {
                    Some(d) if d.gear == gear => (d.revision, d.looted) = (revision, loot),
                    _ => {
                        // Nothing it wore is gone: the look it has.
                        let recipe = if loot && !dressed && gear == k.gear {
                            k.recipe.clone()
                        } else {
                            recipe_of(world, rt, base, id, &gear)
                        };
                        self.dressed.insert(
                            id,
                            Dressed {
                                revision,
                                gear,
                                recipe,
                                looted: loot,
                            },
                        );
                    }
                }
            }
            let Some(d) = self.dressed.get_mut(&id) else {
                continue;
            };
            if !dead
                && self.driver.ai.actor(id).is_some()
                && self.driver.combat.gear(id) != Some(&d.gear)
            {
                self.driver.combat.set_gear(id, d.gear.clone());
            }
            if let Some(recipe) = &mut d.recipe {
                *recipe = h.set_look(id, recipe.clone());
            }
        }
    }
}
