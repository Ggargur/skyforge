//! Enchanting: learning enchantments by destroying items, enchanting
//! items with a soul, recharging weapons, and trapping souls.
//!
//! Sources: UESP "Skyrim:Enchanting", "Skyrim:Enchanting Effects" (the
//! strength and charge formulas), "Skyrim:Soul Gems", "Skyrim:Souls",
//! "Skyrim:Leveling"; the `ENCH`, `SLGM` and perk records; the game
//! settings.
//!
//! # Learning
//!
//! Disenchanting an item with an enchantment the player does not know
//! destroys it and teaches its base enchantment (`ENIT`'s base, else
//! itself; saved). Items with `MagicDisallowEnchanting` cannot be.
//! Experience: `fDisenchantSkillUse` × the item's value.
//! TODO(unverified): UESP gives the enchantment's value; the item's
//! is used.
//!
//! # Enchanting
//!
//! An item without an enchantment, one to "Mod # Applied Enchantments
//! Allowed" (1; Extra Effect 2) known enchantments of its kind (weapon
//! enchantments are fire and forget, apparel ones constant; an
//! enchantment's worn restrictions list the keywords the apparel needs)
//! and a filled soul gem make a new item. Each effect's magnitude:
//!
//! ```text
//! skill mult = 1 + (skill / 100) × (skill / 100 − 0.14) / 3.4
//! apparel    = floor(base × soul mult × skill mult × Mod Enchantment Power)
//! weapon max = floor(base × skill mult × Mod Enchantment Power)
//! ```
//!
//! with the soul multiplier 1/12, 1/6, 1/3, 2/3, 1 for petty to grand,
//! and "Mod Enchantment Power" starting at 1: Enchanter (×1.2 to ×2),
//! the Fire, Frost, Storm, Insightful and Corpus Enchanters (×1.25 on
//! effects with their keyword) and Fortify Enchanting (the skill boost
//! perks). A weapon's magnitude is a share of its maximum (the slider);
//! it holds the soul's charge (250, 500, 1000, 2000, 3000), and a hit
//! costs
//!
//! ```text
//! 3 × base cost × (magnitude × duration / 10)^1.1 × (1 − √(skill / 200))
//! ```
//!
//! (the effect's cost, [`crate::magic`], at the record's magnitude times
//! the share chosen: the perks raise the strength, not the cost) summed
//! over the effects. A gem whose charge does not pay one hit
//! cannot be used. The gem is used up, or a reusable one (Azura's Star)
//! empties. Experience: 1 per item.
//! An enchanted item's value is the base's plus the enchantment's (UESP
//! "Skyrim:Enchanting"). TODO(unverified): the enchantment's, here the
//! effects' costs.
//!
//! # Recharging
//!
//! A filled gem gives a weapon its soul's charge ("Mod Soul Gem
//! Recharge": Soul Squeezer adds 250). Experience:
//! `fSkillUsageRechargeMult` × the charge.
//!
//! # Soul trap
//!
//! An actor that dies under a Soul Trap effect fills the smallest empty
//! gem of the caster's that holds its soul: by level petty below
//! `iLesserSoulActorLevel` (4), lesser below 16, common below 28,
//! greater below 38, else grand. People (`ActorTypeNPC`) have grand
//! black souls, which only black soul gems hold. The soul is kept on
//! the gem's stack, as the game keeps it on the inventory entry (no
//! vanilla empty gem names a filled form): by holder and form, one
//! entry per filled gem, with the improvements
//! ([`crate::crafting`]), so that a filled gem moves, is saved and is
//! used up the same way. A gem filled in the load order (`SoulGemPettyFilled`)
//! holds its record's soul. A body gives one soul: two Soul Trap
//! effects at its death fill one gem (it is free again if it lives
//! again).
//! TODO(unverified): that a creature's soul goes to a black soul gem
//! only when no other fits.

use sky_loadorder::GlobalFormId;
use sky_records::RecordView;
use sky_records::magic::{MGEF_NO_MAGNITUDE, archetype, casting};
use sky_records::perk::entry_point as ep;
use sky_world::items::ItemType;

use crate::crafting::{
    CraftingEvent, CreatedEffect, CreatedEnchantment, CreatedItem, ENCHANTING, KW_ACTOR_TYPE_NPC,
    MAX_CREATED, SOUL_CHARGE, SoulGem,
};
use crate::inventory::Move;
use crate::magic::ItemEffect;
use crate::natives::lock;
use crate::state::State;

/// `MagicDisallowEnchanting` keyword (`Skyrim.esm`).
pub const KW_DISALLOW_ENCHANTING: u32 = 0x000C_27BD;
/// The soul multipliers of apparel, petty to grand.
pub const SOUL_MULT: [f32; 5] = [1.0 / 12.0, 1.0 / 6.0, 1.0 / 3.0, 2.0 / 3.0, 1.0];

/// The most characters of the name the player gives an enchanted item.
/// UESP "Skyrim:Enchanting": 32 on PC. A longer name in a save is cut.
pub const MAX_NAME_CHARS: usize = 32;

/// The name the player typed, as it is kept: no control characters
/// (a new line would break the card and the lists), spaces trimmed at
/// both ends, at most [`MAX_NAME_CHARS`] characters. Empty means the
/// base item's name.
pub fn clean_name(name: &str) -> String {
    let kept: String = name.chars().filter(|c| !c.is_control()).collect();
    let cut: String = kept.trim().chars().take(MAX_NAME_CHARS).collect();
    // The cut may leave a space at the end.
    cut.trim_end().to_owned()
}

/// What to keep of the name the player `typed` for an item made from one
/// called `base`: nothing when it is the base's own, whole or as the
/// name's limit cuts it.
pub fn given_name(typed: &str, base: &str) -> String {
    let typed = clean_name(typed);
    if typed == clean_name(base) {
        String::new()
    } else {
        typed
    }
}

/// The skill multiplier of enchantment magnitudes.
pub fn skill_mult(skill: f32) -> f32 {
    let s = skill / 100.0;
    1.0 + s * (s - 0.14) / 3.4
}

/// What a hit costs of an enchanted weapon's charge, for an effect
/// costing `cost` at the share chosen (its `^1.1` already in), with
/// `skill`.
pub fn charge_per_use(cost: f32, skill: f32) -> f32 {
    let skill = skill.clamp(0.0, 199.0);
    3.0 * cost.max(0.0) * (1.0 - (skill / 200.0).sqrt())
}

/// Why something cannot be enchanted or disenchanted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnchantBlock {
    /// The player has none of the item, or it is no weapon or apparel.
    NoItem,
    /// It has an enchantment already (enchanting) or none (disenchanting).
    Enchanted,
    NotEnchanted,
    /// `MagicDisallowEnchanting`.
    Disallowed,
    /// The enchantment is known already (`sEnchantmentKnown`).
    Known,
    /// No enchantment chosen, one not known, or more than allowed.
    Enchantments,
    /// The enchantment does not go on this item
    /// (`sEnchantArmorIncompatible`).
    Incompatible,
    /// No filled gem, or one too small (`sSoulGemTooSmall`).
    Gem,
}

/// What enchanting would make.
#[derive(Debug, Clone, PartialEq)]
pub struct EnchantPlan {
    pub weapon: bool,
    pub effects: Vec<CreatedEffect>,
    /// A weapon's: the charge, what a hit costs, how many hits.
    pub charge: u32,
    pub cost: f32,
    pub uses: u32,
    /// A weapon's slider: the magnitude of its strongest effect at the
    /// least and at the most (the power asked for), `None` when no effect
    /// has a magnitude to choose. See [`slider_power`].
    pub slider: Option<(u32, u32)>,
}

/// The power (0 to 1, as [`crate::Runtime::enchant_plan`] takes it) for a slider
/// at `value` of `max`: the strongest effect then has magnitude `value`.
pub fn slider_power(value: u32, max: u32) -> f32 {
    if max == 0 {
        return 1.0;
    }
    (value.min(max) as f32 / max as f32).clamp(0.0, 1.0)
}

impl State {
    /// The enchantments the player knows, sorted.
    pub fn known_enchantments(&self) -> Vec<GlobalFormId> {
        self.crafting.known_enchantments.iter().copied().collect()
    }

    /// `ENCH` `id`'s base enchantment (itself when it names none) and
    /// its worn restrictions list.
    fn enchantment_record(&mut self, id: GlobalFormId) -> (GlobalFormId, Option<GlobalFormId>) {
        let world = self.world.clone();
        let order = world.load_order();
        world
            .with_record(id, |info, body| {
                let e = sky_records::Ench::decode(body, info.localized).ok()?;
                let d = e.data?;
                let res = |f: sky_records::FormRef| {
                    f.resolve(order, info.plugin)
                        .ok()
                        .filter(|g| *g != GlobalFormId::NULL)
                };
                Some((
                    res(d.base_enchantment).unwrap_or(id),
                    d.worn_restrictions.and_then(res),
                ))
            })
            .and_then(|r| r.ok().flatten())
            .unwrap_or((id, None))
    }

    /// The enchantment destroying `item` teaches.
    pub fn base_enchantment(&mut self, ench: GlobalFormId) -> GlobalFormId {
        if self.crafting.enchantments.contains_key(&ench) {
            return ench;
        }
        self.enchantment_record(ench).0
    }

    /// Whether `ench` goes on weapons (fire and forget) rather than
    /// apparel (constant); None for no enchantment.
    pub fn enchantment_for_weapons(&mut self, ench: GlobalFormId) -> Option<bool> {
        let m = self.magic_item(ench)?;
        Some(m.casting != casting::CONSTANT_EFFECT)
    }

    fn disallowed(&mut self, item: GlobalFormId) -> bool {
        let base = self.base_item(item);
        self.keywords(base)
            .contains(&GlobalFormId::new(0, KW_DISALLOW_ENCHANTING))
    }

    /// What disenchanting `item` would teach, or why it cannot be.
    pub fn can_disenchant(&mut self, item: GlobalFormId) -> Result<GlobalFormId, EnchantBlock> {
        let p = self.player;
        if self.item_count(p, item) == 0 {
            return Err(EnchantBlock::NoItem);
        }
        let Some(ench) = self.item_enchantment(item) else {
            return Err(EnchantBlock::NotEnchanted);
        };
        // A staff's or a made enchantment teaches nothing.
        if self.crafting.items.contains_key(&item)
            || self
                .item_info(item)
                .is_none_or(|i| !matches!(i.kind, ItemType::Weapon | ItemType::Armor))
            || self.magic_item(ench).is_some_and(|m| m.staff)
            || self.disallowed(item)
        {
            return Err(EnchantBlock::Disallowed);
        }
        let base = self.base_enchantment(ench);
        if self.crafting.known_enchantments.contains(&base) {
            return Err(EnchantBlock::Known);
        }
        Ok(base)
    }

    /// Destroys one `item` and learns its enchantment.
    pub fn disenchant(&mut self, item: GlobalFormId) -> Result<GlobalFormId, EnchantBlock> {
        let base = self.can_disenchant(item)?;
        if self.crafting.known_enchantments.len() >= MAX_CREATED {
            return Err(EnchantBlock::Known);
        }
        let p = self.player;
        let value = self.item_info(item).map_or(0, |i| i.value.max(0));
        self.remove_item(p, item, 1);
        self.crafting.popped.clear();
        self.crafting.known_enchantments.insert(base);
        self.crafting_event(CraftingEvent::EnchantmentLearned {
            enchantment: base,
            item,
        });
        let s = self.crafting_settings();
        self.advance_skill(p, ENCHANTING, s.disenchant_skill_use * value as f32);
        Ok(base)
    }

    /// Whether the known `ench` goes on `item`.
    pub fn enchantment_fits(&mut self, ench: GlobalFormId, item: GlobalFormId) -> bool {
        let Some(info) = self.item_info(item) else {
            return false;
        };
        let Some(weapon) = self.enchantment_for_weapons(ench) else {
            return false;
        };
        match info.kind {
            ItemType::Weapon => weapon && !self.magic_item(ench).is_some_and(|m| m.staff),
            ItemType::Armor => {
                if weapon {
                    return false;
                }
                match self.enchantment_record(ench).1 {
                    Some(list) => {
                        let allowed = self.form_list(list).unwrap_or_default();
                        let base = self.base_item(item);
                        let kw = self.keywords(base);
                        allowed.iter().any(|k| kw.contains(k))
                    }
                    None => true,
                }
            }
            _ => false,
        }
    }

    /// The best soul in the player's `gem`s (1 petty .. 5 grand; a
    /// black soul is grand): the record's, or one trapped in an empty
    /// gem; 0 for none or not a gem.
    pub fn soul_in(&mut self, gem: GlobalFormId) -> u8 {
        let Some(g) = self.soul_gem(gem) else {
            return 0;
        };
        if g.soul > 0 {
            return g.soul.min(5);
        }
        let trapped = self.best_temper(self.player, gem);
        u8::try_from(trapped.min(5)).unwrap_or(0)
    }

    /// How many enchantments one item may take.
    pub fn enchantments_allowed(&mut self) -> usize {
        self.crafting_perk(ep::MOD_APPLIED_ENCHANTMENTS_ALLOWED, 1.0, None, None)
            .floor()
            .clamp(1.0, 4.0) as usize
    }

    /// What enchanting `item` with `enchantments` and `gem` would make;
    /// `power` (0 to 1) is a weapon's share of the maximum magnitude.
    pub fn enchant_plan(
        &mut self,
        item: GlobalFormId,
        enchantments: &[GlobalFormId],
        gem: GlobalFormId,
        power: f32,
    ) -> Result<EnchantPlan, EnchantBlock> {
        let p = self.player;
        let Some(info) = self.item_info(item) else {
            return Err(EnchantBlock::NoItem);
        };
        if self.item_count(p, item) == 0 || !matches!(info.kind, ItemType::Weapon | ItemType::Armor)
        {
            return Err(EnchantBlock::NoItem);
        }
        if info.enchantment.is_some() {
            return Err(EnchantBlock::Enchanted);
        }
        if self.disallowed(item) {
            return Err(EnchantBlock::Disallowed);
        }
        let allowed = self.enchantments_allowed();
        if enchantments.is_empty()
            || enchantments.len() > allowed
            || enchantments
                .iter()
                .any(|e| !self.crafting.known_enchantments.contains(e))
        {
            return Err(EnchantBlock::Enchantments);
        }
        for &e in enchantments {
            if !self.enchantment_fits(e, item) {
                return Err(EnchantBlock::Incompatible);
            }
        }
        let soul = self.soul_in(gem);
        if soul == 0 || self.item_count(p, gem) == 0 {
            return Err(EnchantBlock::Gem);
        }
        let weapon = info.kind == ItemType::Weapon;
        let skill = self.player_skill(ENCHANTING);
        let mult = skill_mult(skill);
        let soul_mult = if weapon {
            1.0
        } else {
            SOUL_MULT[usize::from(soul - 1)]
        };
        let share = if power.is_finite() {
            power.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let mut effects = Vec::new();
        let mut cost = 0.0;
        let mut top = 0.0_f32;
        for &e in enchantments {
            let Some(m) = self.magic_item(e) else {
                return Err(EnchantBlock::Enchantments);
            };
            for x in &m.effects {
                let perk = self.crafting_perk(ep::MOD_ENCHANTMENT_POWER, 1.0, Some(x.def.id), None);
                let max = if x.def.flags & MGEF_NO_MAGNITUDE != 0 {
                    x.magnitude
                } else {
                    (x.magnitude * soul_mult * mult * perk).floor().max(0.0)
                };
                let scales = weapon && x.def.flags & MGEF_NO_MAGNITUDE == 0;
                if scales {
                    top = top.max(max);
                }
                let magnitude = if scales {
                    (max * share).round().clamp(1.0_f32.min(max), max)
                } else {
                    max
                };
                if weapon {
                    // The record's magnitude at the share chosen: the
                    // perks raise the strength, not the cost.
                    let r = if max > 0.0 { magnitude / max } else { 1.0 };
                    let chosen = ItemEffect {
                        magnitude: x.magnitude * r,
                        ..x.clone()
                    };
                    cost += charge_per_use(chosen.cost(false), skill);
                }
                effects.push(CreatedEffect {
                    effect: x.def.id,
                    magnitude,
                    area: x.area,
                    duration: x.duration,
                });
            }
        }
        let (charge, uses) = if weapon {
            let full = SOUL_CHARGE[usize::from(soul - 1)] as f32;
            let charge = self
                .crafting_perk(ep::MOD_SOUL_GEM_ENCHANTING, full, None, None)
                .max(0.0);
            let uses = if cost > 0.0 {
                (charge / cost).floor()
            } else {
                f32::from(u16::MAX)
            };
            if uses < 1.0 {
                return Err(EnchantBlock::Gem);
            }
            (charge as u32, uses.min(u32::MAX as f32) as u32)
        } else {
            (0, 0)
        };
        // The slider runs over the strongest effect's magnitude, from 1.
        let slider = (top >= 1.0).then(|| (1, top.min(u32::MAX as f32) as u32));
        Ok(EnchantPlan {
            weapon,
            effects,
            charge,
            cost,
            uses,
            slider,
        })
    }

    /// Uses up `gem` (a reusable one empties): its best trapped soul,
    /// else one filled in the load order.
    fn spend_gem(&mut self, holder: GlobalFormId, gem: GlobalFormId) {
        let g = self.soul_gem(gem);
        if g.is_some_and(|g| g.soul == 0) {
            let reusable = g.is_some_and(|g| g.reusable);
            self.empty_best(holder, gem);
            if !reusable {
                self.remove_item(holder, gem, 1);
                self.crafting.popped.clear();
            }
            return;
        }
        self.remove_item(holder, gem, 1);
        self.crafting.popped.clear();
        if let Some(SoulGem {
            reusable: true,
            linked: Some(empty),
            ..
        }) = g
        {
            self.give(holder, empty, 1, Move::default());
        }
    }

    /// Enchants one of the player's `item` (see [`State::enchant_plan`]);
    /// `name` is what the player called it (empty: the base's name).
    /// Returns the new item.
    pub fn enchant(
        &mut self,
        item: GlobalFormId,
        enchantments: &[GlobalFormId],
        gem: GlobalFormId,
        power: f32,
        name: &str,
    ) -> Result<GlobalFormId, EnchantBlock> {
        let plan = self.enchant_plan(item, enchantments, gem, power)?;
        if self.crafting.items.len() >= MAX_CREATED
            || self.crafting.enchantments.len() >= MAX_CREATED
        {
            return Err(EnchantBlock::Enchantments);
        }
        let p = self.player;
        let base_value = self.item_info(item).map_or(0, |i| i.value.max(0));
        let ench = self.new_created_id();
        self.crafting.enchantments.insert(
            ench,
            CreatedEnchantment {
                id: ench,
                weapon: plan.weapon,
                effects: plan.effects.clone(),
                cost: plan.cost,
                charge: plan.charge,
            },
        );
        let worth: f32 = match self.magic_item(ench) {
            Some(m) => m.effects.iter().map(|e: &ItemEffect| e.cost(false)).sum(),
            None => 0.0,
        };
        let id = self.new_created_id();
        self.crafting.items.insert(
            id,
            CreatedItem {
                id,
                base: item,
                enchantment: ench,
                charge: plan.charge,
                name: clean_name(name),
                value: base_value.saturating_add(worth.clamp(0.0, 1e9) as i32),
            },
        );
        // The improvement stays with the item.
        self.crafting.popped.clear();
        // A stolen one stays stolen (UESP "Skyrim:Smithing"). Those not
        // stolen leave first, so it is one only when all are.
        let stolen = self.inventory(p).stolen_count(item) >= self.item_count(p, item);
        self.remove_item(p, item, 1);
        let quality = self.crafting.popped.pop().map(|c| c.quality);
        self.crafting.popped.clear();
        self.spend_gem(p, gem);
        let how = Move {
            stolen: u32::from(stolen),
            ..Move::default()
        };
        self.give(p, id, 1, how);
        if let Some(q) = quality {
            self.add_temper(p, id, q);
        }
        self.increment_stat("Magic Items Made", 1);
        self.advance_skill(p, ENCHANTING, 1.0);
        Ok(id)
    }

    /// The charge `holder`'s `weapon` holds when full; 0 for one without
    /// an enchantment.
    pub fn full_charge(&mut self, weapon: GlobalFormId) -> u32 {
        self.item_info(weapon)
            .filter(|i| i.kind == ItemType::Weapon && i.enchantment.is_some())
            .map_or(0, |i| u32::from(i.charge))
    }

    /// The player's weapons with less than their full charge
    /// (`sNoChargeItems` when none).
    pub fn rechargeable(&mut self) -> Vec<GlobalFormId> {
        let p = self.player;
        let inv = self.inventory(p);
        inv.items
            .keys()
            .copied()
            .filter(|&w| {
                let full = self.full_charge(w) as f32;
                full > 0.0 && self.most_used(p, w).is_some()
            })
            .collect()
    }

    /// Recharges `holder`'s `weapon` with one filled `gem`, the most used
    /// of its copies (TODO(unverified): the original recharges the one
    /// chosen); returns the charge given.
    pub fn recharge(&mut self, weapon: GlobalFormId, gem: GlobalFormId) -> Option<f32> {
        let p = self.player;
        let soul = self.soul_in(gem);
        let full = self.full_charge(weapon) as f32;
        if soul == 0 || full <= 0.0 || self.item_count(p, gem) == 0 {
            return None;
        }
        let (place, used) = self.most_used(p, weapon)?;
        let amount = self
            .crafting_perk(
                ep::MOD_SOUL_GEM_RECHARGE,
                SOUL_CHARGE[usize::from(soul - 1)] as f32,
                Some(weapon),
                None,
            )
            .max(0.0);
        let given = amount.min(used);
        let left = used - given;
        self.set_used(p, weapon, place, left);
        self.spend_gem(p, gem);
        // UESP "Skyrim:Statistics" (an excerpt of a web search): only
        // recharging counts.
        self.increment_stat("Soul Gems Used", 1);
        let s = self.crafting_settings();
        self.advance_skill(p, ENCHANTING, s.recharge_skill_mult * amount);
        Some(given)
    }

    /// The soul `actor` has: its size (1 petty .. 5 grand) and whether it
    /// is black.
    pub fn soul_of(&mut self, actor: GlobalFormId) -> (u8, bool) {
        let npc = GlobalFormId::new(0, KW_ACTOR_TYPE_NPC);
        if self.has_keyword(actor, npc) {
            return (5, true);
        }
        let level = self.actor_level(actor).unwrap_or(1);
        let s = self.crafting_settings().soul_levels;
        let size = 1 + s.iter().filter(|&&l| level >= l).count() as u8;
        (size.min(5), false)
    }

    /// `actor` died: an effect of the Soul Trap archetype on it fills a
    /// gem of its caster (vanilla's own Soul Trap is a script effect
    /// that calls [`State::trap_soul`]).
    pub(crate) fn soul_trap(&mut self, actor: GlobalFormId) {
        let casters: Vec<GlobalFormId> = self
            .active_effects(actor)
            .iter()
            .filter_map(|e| Some((e.effect, e.caster?)))
            .collect::<Vec<_>>()
            .into_iter()
            .filter(|&(e, _)| {
                self.magic_effect(e)
                    .is_some_and(|d| d.archetype == archetype::SOUL_TRAP)
            })
            .map(|(_, c)| c)
            .collect();
        if let Some(&caster) = casters.first() {
            self.trap_soul(caster, actor);
        }
    }

    /// `Actor.TrapSoul`: `caster` traps the soul of `victim` in the
    /// smallest empty gem it carries that holds it; whether one did. A
    /// body gives one soul: once trapped, no other gem takes it.
    pub fn trap_soul(&mut self, caster: GlobalFormId, victim: GlobalFormId) -> bool {
        if self.crafting.souls_taken.contains(&victim) {
            return false;
        }
        let (size, black) = self.soul_of(victim);
        let inv = self.inventory(caster);
        let mut best: Option<(bool, u8, SoulGem)> = None;
        for &f in inv.items.keys() {
            let Some(g) = self.soul_gem(f) else {
                continue;
            };
            let filled = self.tempered(caster, f).len();
            let empty = inv.items[&f] as usize > filled;
            if g.soul != 0 || !empty || g.capacity < size || (black && !g.black) {
                continue;
            }
            // Smallest first, black gems last for creatures.
            let key = (g.black, g.capacity, g);
            if best.is_none_or(|b| (key.0, key.1) < (b.0, b.1)) {
                best = Some(key);
            }
        }
        let Some((_, _, gem)) = best else {
            return false;
        };
        self.add_temper(caster, gem.id, u16::from(size));
        let taken = &mut self.crafting.souls_taken;
        if taken.len() >= MAX_CREATED {
            taken.pop_first();
        }
        taken.insert(victim);
        if caster == self.player {
            self.increment_stat("Souls Trapped", 1);
            self.crafting_event(CraftingEvent::SoulCaptured { gem: gem.id });
        }
        true
    }
}

impl crate::Runtime {
    pub fn known_enchantments(&self) -> Vec<GlobalFormId> {
        lock(&self.shared).known_enchantments()
    }
    pub fn can_disenchant(&self, item: GlobalFormId) -> Result<GlobalFormId, EnchantBlock> {
        lock(&self.shared).can_disenchant(item)
    }
    /// `State::disenchant`.
    pub fn disenchant(&mut self, item: GlobalFormId) -> Result<GlobalFormId, EnchantBlock> {
        lock(&self.shared).disenchant(item)
    }
    pub fn enchantment_for_weapons(&self, ench: GlobalFormId) -> Option<bool> {
        lock(&self.shared).enchantment_for_weapons(ench)
    }
    pub fn enchantment_fits(&self, ench: GlobalFormId, item: GlobalFormId) -> bool {
        lock(&self.shared).enchantment_fits(ench, item)
    }
    pub fn soul_in(&self, gem: GlobalFormId) -> u8 {
        lock(&self.shared).soul_in(gem)
    }
    pub fn enchantments_allowed(&self) -> usize {
        lock(&self.shared).enchantments_allowed()
    }
    /// `State::enchant_plan`.
    pub fn enchant_plan(
        &self,
        item: GlobalFormId,
        enchantments: &[GlobalFormId],
        gem: GlobalFormId,
        power: f32,
    ) -> Result<EnchantPlan, EnchantBlock> {
        lock(&self.shared).enchant_plan(item, enchantments, gem, power)
    }
    /// `State::enchant`.
    pub fn enchant(
        &mut self,
        item: GlobalFormId,
        enchantments: &[GlobalFormId],
        gem: GlobalFormId,
        power: f32,
        name: &str,
    ) -> Result<GlobalFormId, EnchantBlock> {
        lock(&self.shared).enchant(item, enchantments, gem, power, name)
    }
    pub fn full_charge(&self, weapon: GlobalFormId) -> u32 {
        lock(&self.shared).full_charge(weapon)
    }
    pub fn rechargeable(&self) -> Vec<GlobalFormId> {
        lock(&self.shared).rechargeable()
    }
    /// `State::recharge`.
    pub fn recharge(&mut self, weapon: GlobalFormId, gem: GlobalFormId) -> Option<f32> {
        lock(&self.shared).recharge(weapon, gem)
    }
    /// `State::soul_of`.
    pub fn soul_of(&self, actor: GlobalFormId) -> (u8, bool) {
        lock(&self.shared).soul_of(actor)
    }
    /// `State::trap_soul`.
    pub fn trap_soul(&mut self, caster: GlobalFormId, victim: GlobalFormId) -> bool {
        lock(&self.shared).trap_soul(caster, victim)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// UESP: about 25.29% more at skill 100; the charge per hit falls
    /// with the skill and is gone at 200.
    #[test]
    fn skill_multiplier_and_charge_cost_follow_uesp() {
        assert!((skill_mult(100.0) - 1.2529).abs() < 1e-3);
        assert!((skill_mult(15.0) - 1.0003).abs() < 1e-3);
        let low = charge_per_use(10.0, 15.0);
        let high = charge_per_use(10.0, 100.0);
        assert!((low - 3.0 * 10.0 * (1.0 - 0.075f32.sqrt())).abs() < 1e-3);
        assert!(high < low);
        assert!(charge_per_use(10.0, 500.0) > 0.0, "clamped below 200");
    }
}
