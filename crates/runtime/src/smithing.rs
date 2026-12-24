//! Smithing: making items at the forge, the tanning rack and the
//! smelter, and improving (tempering) them at the grindstone and the
//! workbench.
//!
//! Sources: UESP "Skyrim:Smithing" (the quality formula, the bonuses,
//! the experience), the `COBJ` records ([`sky_records::Cobj`]), the
//! perk records and the game settings in the load order.
//!
//! # Making
//!
//! A bench offers the recipes whose workbench keyword (`BNAM`) is one of
//! its keywords. The menu lists those whose conditions pass for the
//! player (the material perks: `HasPerk SteelSmithing`) and of which it
//! carries at least one component; it can make one when it carries all
//! of them. Making takes the components and gives `NAM1` of the item.
//! TODO(unverified): that a recipe of which nothing is carried is not
//! listed (UESP says the list grows with the materials carried).
//!
//! Experience: `3 × value^0.65 + 25`, the value of all made (UESP).
//!
//! # Improving
//!
//! A grindstone (weapons) or workbench (armor) recipe names the item it
//! improves in `CNAM` and what one improvement costs. The quality level
//! the player reaches is
//!
//! ```text
//! effective = (skill − 13.29) × Mod Tempering Health + 13.29
//! quality   = floor((effective + 38) × 3 / 103)
//! ```
//!
//! "Mod Tempering Health" starts at 1: the material perks double it on
//! items with their keyword (`HasKeyword WeapMaterialSteel` on the
//! item); Fortify Smithing multiplies it by `1 + SmithingMod / 100`
//! (the skill boost perks). An item improves only to a higher level; an
//! enchanted one only with Arcane Blacksmith. An enchanted variant of
//! the load order is improved by its template's recipe (`WEAP` `CNAM`,
//! `ARMO` `TNAM`: the Iron Sword of Embers as the Iron Sword), one
//! enchanted at play by its base's.
//!
//! An improved item adds `(3.6 × quality − 1.6) × f` to its damage or
//! armor rating, with `f` 1 for body armor and 0.5 for the rest, and is
//! worth `1 + quality / 6` times as much. It is named with
//! `sHealthDataPrefixWeap1..6` / `sHealthDataPrefixArmo1..6` (Fine to
//! Legendary; past 6 it stays Legendary).
//!
//! Experience: `3.8 × √(Δvalue × Δquality)` (UESP).

use std::sync::Arc;

use sky_conditions::Crafting;
use sky_loadorder::GlobalFormId;
use sky_papyrus::Vm;
use sky_records::perk::entry_point as ep;
use sky_world::items::ItemType;

use crate::crafting::{Recipe, SMITHING};
use crate::inventory::Move;
use crate::natives::lock;
use crate::state::State;

/// Arcane Blacksmith (`Skyrim.esm`): improves enchanted items.
pub const ARCANE_BLACKSMITH: u32 = 0x0005_218E;
/// The skill below which the perks do not help (UESP).
pub const SKILL_OFFSET: f32 = 13.29;
/// Body armor's slot (32: bit 2).
pub const BODY_SLOT: u32 = 1 << 2;
/// The quality levels with a name of their own.
pub const NAMED_QUALITIES: u16 = 6;

/// The quality level an effective skill reaches.
pub fn quality_level(effective: f32) -> u16 {
    let q = ((effective + 38.0) * 3.0 / 103.0).floor();
    if q.is_finite() && q > 0.0 {
        q.min(f32::from(u16::MAX)) as u16
    } else {
        0
    }
}

/// What an improvement of `quality` adds to damage or armor rating.
pub fn temper_bonus(quality: u16, body: bool) -> f32 {
    if quality == 0 {
        return 0.0;
    }
    let f = if body { 1.0 } else { 0.5 };
    (3.6 * f32::from(quality) - 1.6) * f
}

/// What an improvement of `quality` multiplies the value by.
pub fn temper_value_mult(quality: u16) -> f32 {
    1.0 + f32::from(quality) / 6.0
}

/// Experience for making items worth `value` together.
pub fn craft_xp(value: f32) -> f32 {
    3.0 * value.max(0.0).powf(0.65) + 25.0
}

/// Experience for raising an item's value by `delta_value` and quality
/// by `delta_quality`.
pub fn temper_xp(delta_value: f32, delta_quality: u16) -> f32 {
    3.8 * (delta_value.max(0.0) * f32::from(delta_quality)).sqrt()
}

/// Why an item cannot be improved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TemperBlock {
    /// No recipe at this bench, or its conditions fail.
    NoRecipe,
    /// The player lacks a component.
    Components,
    /// It would not get better.
    Skill,
    /// Enchanted, without Arcane Blacksmith.
    Enchanted,
}

impl State {
    /// The recipes of the bench with `keywords`.
    pub fn bench_recipes(&mut self, keywords: &[GlobalFormId]) -> Vec<Arc<Recipe>> {
        self.recipes()
            .iter()
            .filter(|r| keywords.contains(&r.workbench))
            .cloned()
            .collect()
    }

    /// The recipes the menu lists at the bench with `keywords` (see the
    /// module docs).
    pub fn smithing_recipes(
        &mut self,
        keywords: &[GlobalFormId],
        vm: &Vm,
    ) -> Vec<Arc<Recipe>> {
        let p = self.player;
        self.bench_recipes(keywords)
            .into_iter()
            .filter(|r| {
                (r.components.is_empty()
                    || r.components.iter().any(|c| self.item_count(p, c.0) > 0))
                    && self.evaluate(GlobalFormId::NULL, &r.conditions, Some(p), Some(vm))
            })
            .collect()
    }

    /// The player carries all `recipe` takes.
    pub fn has_components(&self, recipe: &Recipe) -> bool {
        let p = self.player;
        recipe
            .components
            .iter()
            .all(|&(f, n)| self.item_count(p, f) >= n)
    }

    /// Makes `recipe` (its conditions pass, the player has the
    /// components); returns how many were made.
    pub fn craft(&mut self, recipe: &Recipe, vm: &Vm) -> u32 {
        let p = self.player;
        if !self.has_components(recipe)
            || !self.evaluate(GlobalFormId::NULL, &recipe.conditions, Some(p), Some(vm))
        {
            return 0;
        }
        for &(f, n) in &recipe.components {
            self.take(p, f, n, Move::default());
        }
        self.crafting.popped.clear();
        let made = self.give(p, recipe.created, recipe.count, Move::default());
        if made > 0 {
            self.count_smithed(recipe.created, "Weapons Made", "Armor Made");
        }
        let value = self.item_info(recipe.created).map_or(0, |i| i.value.max(0));
        self.advance_skill(p, SMITHING, craft_xp(value as f32 * made as f32));
        made
    }

    /// One more `weapon` or `armor` stat, by what `item` is.
    fn count_smithed(&mut self, item: GlobalFormId, weapon: &str, armor: &str) {
        match self.item_info(item).map(|i| i.kind) {
            Some(ItemType::Weapon) => self.increment_stat(weapon, 1),
            Some(ItemType::Armor) => self.increment_stat(armor, 1),
            _ => {}
        }
    }

    /// The quality level the player would improve `item` to now.
    pub fn temper_quality(&mut self, item: GlobalFormId) -> u16 {
        let skill = self.player_skill(SMITHING);
        let enchanted = self.item_enchantment(item).is_some();
        let base = self.base_item(item);
        let mult = self.crafting_perk(
            ep::MOD_TEMPERING_HEALTH,
            1.0,
            Some(base),
            Some(Crafting::Tempering {
                item: base,
                enchanted,
            }),
        );
        quality_level((skill - SKILL_OFFSET) * mult + SKILL_OFFSET)
    }

    /// The bench recipe that improves `item`.
    pub fn temper_recipe(
        &mut self,
        keywords: &[GlobalFormId],
        item: GlobalFormId,
    ) -> Option<Arc<Recipe>> {
        let base = self.temper_base(item);
        self.bench_recipes(keywords)
            .into_iter()
            .find(|r| r.created == base)
    }

    /// The item whose recipe improves `item`: the base of one made at
    /// play, then the template of an enchanted variant (once: vanilla
    /// templates are plain items).
    pub fn temper_base(&mut self, item: GlobalFormId) -> GlobalFormId {
        use sky_records::items::{Armo, Weap};
        use sky_records::{FormRef, RecordView};
        let base = self.base_item(item);
        let world = self.world.clone();
        let order = world.load_order();
        world
            .with_record(base, |info, body| {
                let t: Option<FormRef> = match &info.signature.0 {
                    b"WEAP" => Weap::decode(body, false).ok()?.template,
                    b"ARMO" => Armo::decode(body, false).ok()?.template,
                    _ => None,
                };
                order
                    .resolve(info.plugin, t?.raw())
                    .ok()
                    .filter(|t| *t != GlobalFormId::NULL)
            })
            .and_then(|r| r.ok().flatten())
            .unwrap_or(base)
    }

    /// The items of the player's that the bench with `keywords` improves:
    /// weapons at a grindstone, armor at a workbench (whichever its
    /// recipes name).
    pub fn temper_items(&mut self, keywords: &[GlobalFormId]) -> Vec<GlobalFormId> {
        let p = self.player;
        let inv = self.inventory(p);
        let recipes = self.bench_recipes(keywords);
        inv.items
            .keys()
            .copied()
            .filter(|&f| {
                let base = self.temper_base(f);
                recipes.iter().any(|r| r.created == base)
                    && self
                        .item_info(f)
                        .is_some_and(|i| matches!(i.kind, ItemType::Weapon | ItemType::Armor))
            })
            .collect()
    }

    /// Whether the player can improve `item` at the bench with
    /// `keywords`: the level it would reach, or why not.
    pub fn can_temper(
        &mut self,
        keywords: &[GlobalFormId],
        item: GlobalFormId,
        vm: &Vm,
    ) -> Result<u16, TemperBlock> {
        let p = self.player;
        let Some(recipe) = self.temper_recipe(keywords, item) else {
            return Err(TemperBlock::NoRecipe);
        };
        if !self.evaluate(GlobalFormId::NULL, &recipe.conditions, Some(p), Some(vm)) {
            return Err(TemperBlock::NoRecipe);
        }
        if self.item_enchantment(item).is_some() {
            let perk = GlobalFormId::new(0, ARCANE_BLACKSMITH);
            if !self.has_perk(p, perk) {
                return Err(TemperBlock::Enchanted);
            }
        }
        if !self.has_components(&recipe) {
            return Err(TemperBlock::Components);
        }
        let q = self.temper_quality(item);
        if q <= self.worst_temper(p, item) {
            return Err(TemperBlock::Skill);
        }
        Ok(q)
    }

    /// The quality of the item of the stack that an improvement goes to:
    /// one not improved, else the worst.
    fn worst_temper(&self, holder: GlobalFormId, form: GlobalFormId) -> u16 {
        let list = self.tempered(holder, form);
        if (list.len() as u32) < self.item_count(holder, form) {
            0
        } else {
            list.last().copied().unwrap_or(0)
        }
    }

    /// Improves one of the player's `item` (see [`State::can_temper`]);
    /// returns the level it reached.
    pub fn temper(
        &mut self,
        keywords: &[GlobalFormId],
        item: GlobalFormId,
        vm: &Vm,
    ) -> Option<u16> {
        let q = self.can_temper(keywords, item, vm).ok()?;
        let recipe = self.temper_recipe(keywords, item)?;
        let p = self.player;
        for &(f, n) in &recipe.components {
            self.take(p, f, n, Move::default());
        }
        self.crafting.popped.clear();
        let was = self.worst_temper(p, item);
        self.add_temper(p, item, q);
        self.count_smithed(item, "Weapons Improved", "Armor Improved");
        let value = self.item_info(item).map_or(0.0, |i| i.value.max(0) as f32);
        let delta = value * (temper_value_mult(q) - temper_value_mult(was));
        self.advance_skill(p, SMITHING, temper_xp(delta, q - was));
        Some(q)
    }
}

impl crate::Runtime {
    pub fn bench_recipes(&self, keywords: &[GlobalFormId]) -> Vec<Arc<Recipe>> {
        lock(&self.shared).bench_recipes(keywords)
    }
    /// `State::smithing_recipes`.
    pub fn smithing_recipes(&self, keywords: &[GlobalFormId]) -> Vec<Arc<Recipe>> {
        lock(&self.shared).smithing_recipes(keywords, &self.vm)
    }
    pub fn has_components(&self, recipe: &Recipe) -> bool {
        lock(&self.shared).has_components(recipe)
    }
    /// `State::craft`.
    pub fn craft(&mut self, recipe: &Recipe) -> u32 {
        lock(&self.shared).craft(recipe, &self.vm)
    }
    pub fn temper_quality(&self, item: GlobalFormId) -> u16 {
        lock(&self.shared).temper_quality(item)
    }
    /// `State::temper_base`.
    pub fn temper_base(&self, item: GlobalFormId) -> GlobalFormId {
        lock(&self.shared).temper_base(item)
    }
    pub fn temper_recipe(
        &self,
        keywords: &[GlobalFormId],
        item: GlobalFormId,
    ) -> Option<Arc<Recipe>> {
        lock(&self.shared).temper_recipe(keywords, item)
    }
    pub fn temper_items(&self, keywords: &[GlobalFormId]) -> Vec<GlobalFormId> {
        lock(&self.shared).temper_items(keywords)
    }
    pub fn can_temper(
        &self,
        keywords: &[GlobalFormId],
        item: GlobalFormId,
    ) -> Result<u16, TemperBlock> {
        lock(&self.shared).can_temper(keywords, item, &self.vm)
    }
    /// `State::temper`.
    pub fn temper(&mut self, keywords: &[GlobalFormId], item: GlobalFormId) -> Option<u16> {
        lock(&self.shared).temper(keywords, item, &self.vm)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// UESP's table: Fine from effective 14, Superior from 31 (without
    /// the perk) and the bonuses of the first levels.
    #[test]
    fn quality_levels_and_bonuses_follow_uesp() {
        assert_eq!(quality_level(13.0), 1);
        assert_eq!(quality_level(-5.0), 0);
        assert_eq!(quality_level(31.0), 2);
        assert_eq!(quality_level(30.0), 1);
        assert_eq!(quality_level(100.0), 4);
        // With the perk Superior comes at 22: (22 − 13.29) × 2 + 13.29.
        assert_eq!(quality_level((22.0 - SKILL_OFFSET) * 2.0 + SKILL_OFFSET), 2);
        assert_eq!(quality_level((21.0 - SKILL_OFFSET) * 2.0 + SKILL_OFFSET), 1);
        assert!((temper_bonus(1, true) - 2.0).abs() < 1e-4);
        assert!((temper_bonus(1, false) - 1.0).abs() < 1e-4);
        assert!((temper_bonus(4, true) - 12.8).abs() < 1e-4);
        assert_eq!(temper_bonus(0, true), 0.0);
        assert!((temper_value_mult(1) - 1.1667).abs() < 1e-3);
        // An iron dagger worth 10: 38.4 (UESP).
        assert!((craft_xp(10.0) - 38.4).abs() < 0.05);
        // Iron armor from Fine (145) to Exquisite (187): ~34.8.
        assert!((temper_xp(42.0, 2) - 34.8).abs() < 0.1);
    }
}
