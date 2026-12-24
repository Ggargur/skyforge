//! What an actor a trade ([`crate::follower_trade`]) or a script's outfit
//! ([`sky_runtime::outfits`]) dressed wears and fights with: put on it
//! whenever the records' look is back (a cell or a save loaded), and taken
//! off when a load forgets it. Without one this does nothing. A dead one that
//! only a trade dressed is left as it is.

use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_render::ActorRecipe;
use sky_runtime::Runtime;
use sky_world::World;
use sky_world::actors::AppearanceOptions;

use super::LiveAi;
use crate::combat::Gear;
use crate::scripts::ScriptHost;

/// What a dressed actor was last given.
pub(super) struct Dressed {
    /// The inventory revision it was chosen at.
    revision: u64,
    gear: Gear,
    recipe: Option<Arc<ActorRecipe>>,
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
    Some(Arc::new(crate::adapt::actor_recipe(&a)))
}

impl LiveAi {
    pub(super) fn dress_actors(&mut self, world: &World<'_>, host: Option<&mut ScriptHost>) {
        let Some(h) = host else { return };
        let Some(rt) = h.runtime() else { return };
        // Those a trade or a script's outfit dressed, sorted.
        let mut list = rt.dressed_actors();
        list.extend(rt.outfitted_actors());
        list.sort_unstable();
        list.dedup();
        let gone: Vec<_> = self
            .dressed
            .keys()
            .copied()
            .filter(|id| list.binary_search(id).is_err())
            .collect();
        for id in gone {
            self.dressed.remove(&id);
            let Some(k) = self.known.get(&id) else {
                continue;
            };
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
            // pick is left as it was.
            let dead = rt.is_dead(id);
            if dead && rt.outfit_pieces(id).is_none() {
                continue;
            }
            let revision = rt.inventory_revision();
            if self.dressed.get(&id).is_none_or(|d| d.revision != revision) {
                let dual = k.gear.left.is_some();
                let gear = crate::follower_trade::best_gear(world, rt, id, dual);
                match self.dressed.get_mut(&id) {
                    Some(d) if d.gear == gear => d.revision = revision,
                    _ => {
                        let recipe = recipe_of(world, rt, base, id, &gear);
                        self.dressed.insert(
                            id,
                            Dressed {
                                revision,
                                gear,
                                recipe,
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
