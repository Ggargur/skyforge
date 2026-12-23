//! Alchemy: eating ingredients, learning their effects, and mixing
//! potions and poisons at an alchemy lab.
//!
//! Sources: UESP "Skyrim:Alchemy" and "Skyrim:Alchemy Effects" (the
//! strength formula, naming, the value, the experience), the `INGR`
//! and `MGEF` records, the perk records and the game settings.
//!
//! # Learning effects
//!
//! An ingredient has up to four effects; the player knows some of each
//! (saved). Eating one applies its first effect and shows the first
//! "Mod Initial Ingredient Effects Learned" (1; Experimenter 2, 3, 4).
//! Mixing shows the effects the potion got, on every ingredient used
//! that has them.
//!
//! # Mixing
//!
//! Two or three different ingredients make a potion of the effects that
//! at least two of them share; for each, the ingredient whose version of
//! it is worth most gives its magnitude and duration. With none shared
//! nothing is made. The costliest effect (before the player's skill)
//! names it (`sCreatedPotionNamePrefix` / `sCreatedPoisonNamePrefix` and
//! the effect's name) and makes it a poison when hostile. With Purity
//! ("Purify Alchemy Ingredients") a potion loses its hostile effects and
//! a poison its others.
//!
//! The strength is
//!
//! ```text
//! power = fAlchemyIngredientInitMult × (1 + (fAlchemySkillFactor − 1) × skill / 100)
//!         × Mod Alchemy Effectiveness
//! ```
//!
//! multiplying the magnitude of effects flagged "Power Affects
//! Magnitude" and the duration of those flagged "Power Affects
//! Duration", each rounded. "Mod Alchemy Effectiveness" starts at 1: the
//! Alchemist ranks (×1.2 to ×2), Physician (×1.25 on restore health,
//! magicka, stamina: `EPAlchemyEffectHasKeyword`), Benefactor and
//! Poisoner (×1.25 on beneficial effects of potions, harmful effects of
//! poisons: `EPAlchemyGetMakingPoison`), and Fortify Alchemy
//! (`1 + AlchemyMod / 100`, the skill boost perks).
//!
//! The value is the sum of the effects' costs
//! (`base cost × (magnitude × duration / 10)^1.1`, each at least 1). It
//! weighs [`CREATED_ITEM_WEIGHT`](crate::magic::CREATED_ITEM_WEIGHT).
//! "Mod Potions Created" may make more than one.
//!
//! Experience: the potion's value (UESP), through the Alchemy `AVSK`.
//! TODO(unverified): UESP's "minuscule" experience for an effect learned
//! by eating is not given.

use std::sync::Arc;

use sky_conditions::Crafting;
use sky_loadorder::GlobalFormId;
use sky_records::magic::{
    MGEF_NO_DURATION, MGEF_NO_MAGNITUDE, MGEF_POWER_AFFECTS_DURATION, MGEF_POWER_AFFECTS_MAGNITUDE,
};
use sky_records::perk::entry_point as ep;

use crate::crafting::{ALCHEMY, CraftingEvent, CreatedEffect, CreatedPotion, MAX_CREATED};
use crate::inventory::Move;
use crate::magic::{Cast, EffectDef, ItemEffect, MagicItem, MagicKind};
use crate::natives::lock;
use crate::state::State;

/// What mixing would make.
#[derive(Debug, Clone, PartialEq)]
pub struct PotionPlan {
    pub poison: bool,
    pub name_effect: GlobalFormId,
    /// Costliest first.
    pub effects: Vec<CreatedEffect>,
    pub value: u32,
    /// How many one mixing makes.
    pub count: u32,
}

/// An effect's cost at `magnitude` and `duration`, not rounded down
/// (to tell close versions apart).
fn effect_cost(def: &Arc<EffectDef>, magnitude: f32, duration: u32) -> f32 {
    let or_one = |x: f32| if x > 0.0 { x } else { 1.0 };
    let m = if def.flags & MGEF_NO_MAGNITUDE != 0 {
        1.0
    } else {
        or_one(magnitude)
    };
    let d = if def.flags & MGEF_NO_DURATION != 0 {
        1.0
    } else {
        or_one(duration as f32 / 10.0)
    };
    def.base_cost * (m * d).powf(1.1)
}

impl State {
    /// The effects of `ingredient` the player knows (bit `i`: the `i`th).
    pub fn known_effects(&self, ingredient: GlobalFormId) -> u8 {
        self.crafting
            .known_effects
            .get(&ingredient)
            .copied()
            .unwrap_or(0)
    }

    /// The player learns `ingredient`'s effect `index`; false when known.
    pub fn learn_effect(&mut self, ingredient: GlobalFormId, index: usize, eaten: bool) -> bool {
        let Some(i) = self.ingredient(ingredient) else {
            return false;
        };
        let Some(e) = i.effects.get(index) else {
            return false;
        };
        let bit = 1u8 << index;
        let known = &mut self.crafting.known_effects;
        if known.len() >= MAX_CREATED && !known.contains_key(&ingredient) {
            return false;
        }
        let k = known.entry(ingredient).or_insert(0);
        if *k & bit != 0 {
            return false;
        }
        *k |= bit;
        self.crafting_event(CraftingEvent::EffectLearned {
            ingredient,
            effect: e.effect,
            eaten,
        });
        true
    }

    /// The player eats one `ingredient`: its first effect, and the first
    /// effects learned (see the module docs).
    pub fn eat_ingredient(&mut self, ingredient: GlobalFormId) -> bool {
        let p = self.player;
        let Some(i) = self.ingredient(ingredient) else {
            return false;
        };
        if self.item_count(p, ingredient) == 0 {
            return false;
        }
        self.take(p, ingredient, 1, Move::default());
        self.increment_stat("Ingredients Eaten", 1);
        self.crafting.popped.clear();
        if let Some(first) = i.effects.first()
            && let Some(def) = self.magic_effect(first.effect)
        {
            let mut item = MagicItem::blank(ingredient, MagicKind::Potion);
            item.manual_cost = true;
            item.effects.push(ItemEffect {
                def,
                magnitude: first.magnitude,
                area: first.area,
                duration: first.duration,
                conditions: Vec::new(),
            });
            self.apply_magic(Cast {
                item: &item,
                target: p,
                caster: Some(p),
                seconds: None,
                splash: false,
            });
        }
        let n = self
            .crafting_perk(ep::MOD_INITIAL_INGREDIENT_EFFECTS_LEARNED, 1.0, None, None)
            .floor()
            .clamp(1.0, 4.0) as usize;
        for index in 0..n.min(i.effects.len()) {
            self.learn_effect(ingredient, index, true);
        }
        true
    }

    /// What mixing `ingredients` would make; None when they make nothing
    /// (fewer than two different ingredients, more than three, or no
    /// effect shared).
    pub fn mix_plan(&mut self, ingredients: &[GlobalFormId]) -> Option<PotionPlan> {
        let mut ids = ingredients.to_vec();
        ids.sort_unstable();
        ids.dedup();
        if !(2..=3).contains(&ids.len()) || ids.len() != ingredients.len() {
            return None;
        }
        let list: Vec<_> = ids
            .iter()
            .map(|&i| self.ingredient(i))
            .collect::<Option<_>>()?;
        // The shared effects, each with its most valuable version.
        let mut shared: Vec<(Arc<EffectDef>, f32, u32, u32)> = Vec::new();
        for (n, ing) in list.iter().enumerate() {
            for e in &ing.effects {
                if shared.iter().any(|s| s.0.id == e.effect) {
                    continue;
                }
                let others = list
                    .iter()
                    .enumerate()
                    .filter(|(m, o)| *m != n && o.effects.iter().any(|x| x.effect == e.effect))
                    .count();
                if others == 0 {
                    continue;
                }
                let Some(def) = self.magic_effect(e.effect) else {
                    continue;
                };
                let best = list
                    .iter()
                    .flat_map(|o| o.effects.iter().filter(|x| x.effect == e.effect))
                    .max_by(|a, b| {
                        effect_cost(&def, a.magnitude, a.duration).total_cmp(&effect_cost(
                            &def,
                            b.magnitude,
                            b.duration,
                        ))
                    })?;
                shared.push((def, best.magnitude, best.area, best.duration));
            }
        }
        // The costliest names it and decides potion or poison.
        let first = shared
            .iter()
            .max_by(|a, b| effect_cost(&a.0, a.1, a.3).total_cmp(&effect_cost(&b.0, b.1, b.3)))?;
        let (name_effect, poison) = (first.0.id, first.0.hostile());
        let pure = self.crafting_perk(ep::PURIFY_ALCHEMY_INGREDIENTS, 0.0, None, None) > 0.0;
        if pure {
            shared.retain(|s| s.0.hostile() == poison);
        }
        let s = self.crafting_settings();
        let skill = self.player_skill(ALCHEMY);
        let base_power =
            s.ingredient_init_mult * (1.0 + (s.alchemy_skill_factor - 1.0) * skill / 100.0);
        let mut effects: Vec<(f32, CreatedEffect)> = Vec::new();
        for (def, magnitude, area, duration) in shared {
            let power = base_power
                * self.crafting_perk(
                    ep::MOD_ALCHEMY_EFFECTIVENESS,
                    1.0,
                    Some(def.id),
                    Some(Crafting::Alchemy {
                        effect: def.id,
                        poison,
                    }),
                );
            let power = if power.is_finite() {
                power.max(0.0)
            } else {
                0.0
            };
            let magnitude = if def.flags & MGEF_NO_MAGNITUDE != 0 {
                0.0
            } else if def.flags & MGEF_POWER_AFFECTS_MAGNITUDE != 0 {
                (magnitude * power).round()
            } else {
                magnitude
            };
            let duration = if def.flags & MGEF_NO_DURATION != 0 {
                0
            } else if def.flags & MGEF_POWER_AFFECTS_DURATION != 0 {
                (duration as f32 * power).round().min(u32::MAX as f32) as u32
            } else {
                duration
            };
            let cost = effect_cost(&def, magnitude, duration);
            effects.push((
                cost,
                CreatedEffect {
                    effect: def.id,
                    magnitude,
                    area,
                    duration,
                },
            ));
        }
        if effects.is_empty() {
            return None;
        }
        effects.sort_by(|a, b| b.0.total_cmp(&a.0));
        let value = effects.iter().map(|e| e.0.floor()).sum::<f32>().max(0.0) as u32;
        let count = self
            .crafting_perk(ep::MOD_POTIONS_CREATED, 1.0, None, None)
            .floor()
            .clamp(1.0, 100.0) as u32;
        Some(PotionPlan {
            poison,
            name_effect,
            effects: effects.into_iter().map(|e| e.1).collect(),
            value,
            count,
        })
    }

    /// Mixes one of each of `ingredients` the player carries; returns the
    /// potion (a form made at play) and how many were made.
    pub fn mix(&mut self, ingredients: &[GlobalFormId]) -> Option<(GlobalFormId, u32)> {
        let p = self.player;
        if ingredients.iter().any(|&i| self.item_count(p, i) == 0) {
            return None;
        }
        let plan = self.mix_plan(ingredients)?;
        for &i in ingredients {
            self.take(p, i, 1, Move::default());
            // What the potion has is learned on every ingredient.
            if let Some(ing) = self.ingredient(i) {
                for (index, e) in ing.effects.iter().enumerate() {
                    if plan.effects.iter().any(|x| x.effect == e.effect) {
                        self.learn_effect(i, index, false);
                    }
                }
            }
        }
        self.crafting.popped.clear();
        let id = match self.crafting.potions.values().find(|c| {
            c.poison == plan.poison
                && c.effects == plan.effects
                && c.name_effect == plan.name_effect
        }) {
            Some(c) => c.id,
            None => {
                if self.crafting.potions.len() >= MAX_CREATED {
                    return None;
                }
                let id = self.new_created_id();
                self.crafting.potions.insert(
                    id,
                    CreatedPotion {
                        id,
                        poison: plan.poison,
                        name_effect: plan.name_effect,
                        value: plan.value,
                        effects: plan.effects.clone(),
                    },
                );
                id
            }
        };
        let made = self.give(p, id, plan.count, Move::default());
        if made > 0 {
            let stat = if plan.poison {
                "Poisons Mixed"
            } else {
                "Potions Mixed"
            };
            self.increment_stat(stat, 1);
        }
        self.advance_skill(p, ALCHEMY, plan.value as f32);
        Some((id, made))
    }
}

impl crate::Runtime {
    pub fn known_effects(&self, ingredient: GlobalFormId) -> u8 {
        lock(&self.shared).known_effects(ingredient)
    }
    /// `State::eat_ingredient`.
    pub fn eat_ingredient(&mut self, ingredient: GlobalFormId) -> bool {
        lock(&self.shared).eat_ingredient(ingredient)
    }
    /// `State::mix_plan`.
    pub fn mix_plan(&self, ingredients: &[GlobalFormId]) -> Option<PotionPlan> {
        lock(&self.shared).mix_plan(ingredients)
    }
    /// `State::mix`.
    pub fn mix(&mut self, ingredients: &[GlobalFormId]) -> Option<(GlobalFormId, u32)> {
        lock(&self.shared).mix(ingredients)
    }
}
