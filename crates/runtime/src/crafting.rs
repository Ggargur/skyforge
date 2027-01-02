//! Crafting: smithing ([`crate::smithing`]), alchemy
//! ([`crate::alchemy`]) and enchanting ([`crate::enchanting`]), and what
//! they share: the forms they make, what the player learned, the
//! improvements on items, and the save.
//!
//! # Forms made at play
//!
//! A potion the player mixes, an enchantment it makes and the item that
//! carries it are new forms, as in the game, with ids from the same
//! counter as references made at play (`CREATED_PLUGIN`, saved as such):
//!
//! - [`CreatedPotion`]: its effects, magnitudes and durations, potion or
//!   poison, the effect that names it and its value. Mixing what makes
//!   the same potion again gives the same form, so they stack.
//! - [`CreatedEnchantment`]: the effects at the strength made, a
//!   weapon's charge and what a hit costs.
//! - [`CreatedItem`]: the item enchanted, its enchantment, charge, name
//!   and value.
//!
//! [`Runtime::magic_item`](crate::Runtime::magic_item) answers for the potions and enchantments, and
//! [`Runtime::item_info`](crate::Runtime::item_info) for all three, so that the inventory, the menus,
//! drinking, fighting and the barter menu take them as any other.
//!
//! # Improvements
//!
//! An improved (tempered) weapon or armor keeps its form; the quality
//! level ([`crate::smithing`]) and the charge used of its enchantment are
//! kept together per copy ([`crate::copies`]) and go where the copy goes.
//! A soul trapped in an empty soul gem is kept the same way, its soul
//! size (1 petty .. 5 grand) as the level ([`crate::enchanting`]):
//! soul gems are never improved.
//! TODO(unverified): the original lists the copies apart in the inventory.
//!
//! # Worn enchantments
//!
//! Apparel with a constant effect enchantment (from its `EITM` or made)
//! puts it on the wearer while worn: equipping and unequipping sync it.
//!
//! # The save
//!
//! [`CraftingSnapshot`]: the effects known of each ingredient, the
//! enchantments known, the forms made, the improvements and the worn
//! enchantments applied.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use sky_conditions::{Cond, Crafting};
use sky_loadorder::GlobalFormId;
use sky_records::RecordView;
use sky_records::items::{Ingr, SLGM_HOLDS_NPC, Slgm};
use sky_world::items::{ItemInfo, ItemType};

use crate::copies::ItemCopy;
use crate::magic::{CREATED_ITEM_WEIGHT, ItemEffect, MagicItem, MagicKind};
use crate::natives::lock;
use crate::state::State;

/// The skills, by canonical actor value name.
pub const SMITHING: &str = "smithing";
pub const ALCHEMY: &str = "alchemy";
pub const ENCHANTING: &str = "enchanting";

/// At most this many forms made of each kind, improvements and known
/// entries are kept (and read from a save).
pub const MAX_CREATED: usize = 65_536;

/// A game setting the crafting skills read.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CraftingSettings {
    /// `fAlchemyIngredientInitMult` (4).
    pub ingredient_init_mult: f32,
    /// `fAlchemySkillFactor` (1.5).
    pub alchemy_skill_factor: f32,
    /// `fDisenchantSkillUse` (0.0025).
    pub disenchant_skill_use: f32,
    /// `fSkillUsageRechargeMult` (0.0002).
    pub recharge_skill_mult: f32,
    /// `iLesserSoulActorLevel`, `iCommonSoulActorLevel`,
    /// `iGreaterSoulActorLevel`, `iGrandSoulActorLevel` (4, 16, 28, 38).
    pub soul_levels: [i32; 4],
}

impl Default for CraftingSettings {
    fn default() -> CraftingSettings {
        CraftingSettings {
            ingredient_init_mult: 4.0,
            alchemy_skill_factor: 1.5,
            disenchant_skill_use: 0.0025,
            recharge_skill_mult: 0.0002,
            soul_levels: [4, 16, 28, 38],
        }
    }
}

impl CraftingSettings {
    pub fn from_world(world: &sky_world::World<'_>) -> CraftingSettings {
        let d = CraftingSettings::default();
        let names = [
            "fAlchemyIngredientInitMult",
            "fAlchemySkillFactor",
            "fDisenchantSkillUse",
            "fSkillUsageRechargeMult",
            "iLesserSoulActorLevel",
            "iCommonSoulActorLevel",
            "iGreaterSoulActorLevel",
            "iGrandSoulActorLevel",
        ];
        let raw = sky_world::settings::raw_settings(world, &names);
        let f = |i: usize, d: f32| {
            raw[i]
                .map(f32::from_le_bytes)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(d)
        };
        let n = |i: usize, d: i32| raw[i].map(i32::from_le_bytes).unwrap_or(d);
        CraftingSettings {
            ingredient_init_mult: f(0, d.ingredient_init_mult),
            alchemy_skill_factor: f(1, d.alchemy_skill_factor),
            disenchant_skill_use: f(2, d.disenchant_skill_use),
            recharge_skill_mult: f(3, d.recharge_skill_mult),
            soul_levels: std::array::from_fn(|i| n(4 + i, d.soul_levels[i])),
        }
    }
}

/// One effect of a form made at play.
#[derive(Debug, Clone, PartialEq)]
pub struct CreatedEffect {
    pub effect: GlobalFormId,
    pub magnitude: f32,
    /// Feet.
    pub area: u32,
    /// Seconds.
    pub duration: u32,
}

/// A potion or poison the player mixed.
#[derive(Debug, Clone, PartialEq)]
pub struct CreatedPotion {
    pub id: GlobalFormId,
    pub poison: bool,
    /// The costliest effect: it names the potion ("Potion of ...").
    pub name_effect: GlobalFormId,
    pub value: u32,
    /// Costliest first.
    pub effects: Vec<CreatedEffect>,
}

/// An enchantment the player made.
#[derive(Debug, Clone, PartialEq)]
pub struct CreatedEnchantment {
    pub id: GlobalFormId,
    /// A weapon's (fire and forget, on touch) rather than apparel's
    /// (constant, on self).
    pub weapon: bool,
    pub effects: Vec<CreatedEffect>,
    /// What one hit costs of the charge (weapons).
    pub cost: f32,
    /// The charge a weapon holds when full.
    pub charge: u32,
}

/// An item the player enchanted.
#[derive(Debug, Clone, PartialEq)]
pub struct CreatedItem {
    pub id: GlobalFormId,
    /// The weapon or armor it was.
    pub base: GlobalFormId,
    pub enchantment: GlobalFormId,
    /// The charge it holds when full (weapons).
    pub charge: u32,
    /// The name the player gave it (empty: the base's).
    pub name: String,
    pub value: i32,
}

/// What happened that the player is told of.
#[derive(Debug, Clone, PartialEq)]
pub enum CraftingEvent {
    /// Eating or mixing showed an effect of an ingredient
    /// (`sDiscoveredIngredientEffectEating` when eaten).
    EffectLearned {
        ingredient: GlobalFormId,
        effect: GlobalFormId,
        eaten: bool,
    },
    /// Disenchanting taught an enchantment (`sEnchantmentsLearned`).
    EnchantmentLearned {
        enchantment: GlobalFormId,
        item: GlobalFormId,
    },
    /// A soul filled a gem (`sSoulCaptured`).
    SoulCaptured { gem: GlobalFormId },
}

/// What a save keeps of crafting.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CraftingSnapshot {
    /// Ingredients and the effects known of each (bit `i` the `i`th),
    /// sorted.
    pub known_effects: Vec<(GlobalFormId, u8)>,
    /// Enchantments learned, sorted.
    pub known_enchantments: Vec<GlobalFormId>,
    /// By id.
    pub potions: Vec<CreatedPotion>,
    pub enchantments: Vec<CreatedEnchantment>,
    pub items: Vec<CreatedItem>,
    /// Holder, form, the quality levels of its improved items (best
    /// first).
    /// first). Read from a save from before `copies`; a new one holds
    /// none.
    pub tempered: Vec<(GlobalFormId, GlobalFormId, Vec<u16>)>,
    /// Holder, form, its copies by place ([`crate::copies`]).
    pub copies: Vec<(GlobalFormId, GlobalFormId, Vec<ItemCopy>)>,
    /// The worn enchantments applied to an actor, sorted.
    pub worn: Vec<(GlobalFormId, Vec<GlobalFormId>)>,
}

/// A constructible object (`COBJ`), resolved.
#[derive(Debug, Clone, PartialEq)]
pub struct Recipe {
    pub id: GlobalFormId,
    pub edid: String,
    pub components: Vec<(GlobalFormId, u32)>,
    pub conditions: Vec<Cond>,
    /// What it makes, or (at a grindstone or workbench) improves.
    pub created: GlobalFormId,
    /// The workbench keyword.
    pub workbench: GlobalFormId,
    /// How many it makes.
    pub count: u32,
}

/// One effect of an ingredient.
#[derive(Debug, Clone, PartialEq)]
pub struct IngredientEffect {
    pub effect: GlobalFormId,
    pub magnitude: f32,
    pub area: u32,
    pub duration: u32,
}

/// An ingredient (`INGR`), reduced.
#[derive(Debug, Clone, PartialEq)]
pub struct Ingredient {
    pub id: GlobalFormId,
    pub value: i32,
    /// Up to four, in file order.
    pub effects: Vec<IngredientEffect>,
}

/// A soul gem (`SLGM`), reduced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SoulGem {
    pub id: GlobalFormId,
    /// The soul in it: 0 none, 1 petty to 5 grand.
    pub soul: u8,
    /// The largest it holds: 1 petty to 5 grand.
    pub capacity: u8,
    /// `NAM0`: the gem it becomes when filled (an empty gem), or empty
    /// (a filled reusable gem).
    pub linked: Option<GlobalFormId>,
    /// It holds the souls of people (a black soul gem).
    pub black: bool,
    /// It is not used up (Azura's Star): it empties instead.
    pub reusable: bool,
}

/// `SoulGemReusable` keyword (`Skyrim.esm`).
pub const KW_REUSABLE_SOUL_GEM: u32 = 0x000E_D2F1;
/// `ActorTypeNPC` keyword (`Skyrim.esm`): people, whose souls are
/// black.
pub const KW_ACTOR_TYPE_NPC: u32 = 0x0001_3794;

/// Soul sizes' charge (UESP "Skyrim:Enchanting Effects"), petty to
/// grand.
pub const SOUL_CHARGE: [u32; 5] = [250, 500, 1000, 2000, 3000];

/// Everything crafting keeps.
#[derive(Default)]
pub(crate) struct CraftingData {
    settings: Option<CraftingSettings>,
    /// Every `COBJ`, read once.
    recipes: Option<Arc<Vec<Arc<Recipe>>>>,
    ingredients: HashMap<GlobalFormId, Option<Arc<Ingredient>>>,
    gems: HashMap<GlobalFormId, Option<SoulGem>>,
    pub(crate) known_effects: BTreeMap<GlobalFormId, u8>,
    pub(crate) known_enchantments: BTreeSet<GlobalFormId>,
    pub(crate) potions: BTreeMap<GlobalFormId, CreatedPotion>,
    pub(crate) enchantments: BTreeMap<GlobalFormId, CreatedEnchantment>,
    pub(crate) items: BTreeMap<GlobalFormId, CreatedItem>,
    pub(crate) copies: BTreeMap<(GlobalFormId, GlobalFormId), Vec<ItemCopy>>,
    /// The copies that just left a holder (moved with their items by
    /// `transfer`).
    pub(crate) popped: Vec<ItemCopy>,
    pub(crate) worn: BTreeMap<GlobalFormId, Vec<GlobalFormId>>,
    /// The dead whose soul was trapped: one body gives one soul (until
    /// it lives again).
    pub(crate) souls_taken: BTreeSet<GlobalFormId>,
    /// What a crafting perk entry point is asked about now.
    pub(crate) ep: Option<Crafting>,
    events: Vec<CraftingEvent>,
    /// Changes whenever a form is made or a save restored.
    revision: u64,
}

impl CraftingData {
    /// Every field is named: one added later fails to compile until it
    /// is saved or marked as not needing it.
    pub(crate) fn snapshot(&self) -> CraftingSnapshot {
        let CraftingData {
            // Read again on demand.
            settings: _,
            recipes: _,
            ingredients: _,
            gems: _,
            known_effects,
            known_enchantments,
            potions,
            enchantments,
            items,
            copies,
            // Within a call.
            popped: _,
            worn,
            // TODO(unverified): not saved; a body trapped before a load
            // can be trapped again after it.
            souls_taken: _,
            ep: _,
            // Messages of the frame the save was made in are not replayed.
            events: _,
            revision: _,
        } = self;
        CraftingSnapshot {
            known_effects: known_effects.iter().map(|(&k, &v)| (k, v)).collect(),
            known_enchantments: known_enchantments.iter().copied().collect(),
            potions: potions.values().cloned().collect(),
            enchantments: enchantments.values().cloned().collect(),
            items: items.values().cloned().collect(),
            tempered: Vec::new(),
            copies: copies
                .iter()
                .map(|(&(h, f), c)| (h, f, c.clone()))
                .collect(),
            worn: worn.iter().map(|(&a, l)| (a, l.clone())).collect(),
        }
    }
}

impl State {
    // ------------------------------------------------------- settings

    pub fn crafting_settings(&mut self) -> CraftingSettings {
        if let Some(s) = self.crafting.settings {
            return s;
        }
        let s = CraftingSettings::from_world(&self.world);
        self.crafting.settings = Some(s);
        s
    }

    pub(crate) fn restore_crafting(
        &mut self,
        s: &CraftingSnapshot,
        charges: &[(GlobalFormId, GlobalFormId, f32)],
    ) {
        self.restore_copies(&s.copies, &s.tempered, charges);
        let c = &mut self.crafting;
        c.known_effects = s.known_effects.iter().copied().collect();
        c.known_enchantments = s.known_enchantments.iter().copied().collect();
        c.potions = s.potions.iter().map(|p| (p.id, p.clone())).collect();
        c.enchantments = s.enchantments.iter().map(|e| (e.id, e.clone())).collect();
        // An item is made from a record of the load order, never from
        // another made form.
        c.items = s
            .items
            .iter()
            .filter(|i| i.base.plugin_index() != crate::conditions::CREATED_PLUGIN)
            .map(|i| {
                // A name from a save is held to what the menu lets the
                // player type: no control characters, no length past it.
                let name = crate::enchanting::clean_name(&i.name);
                (i.id, CreatedItem { name, ..i.clone() })
            })
            .collect();
        c.worn = s.worn.iter().cloned().collect();
        c.popped.clear();
        c.souls_taken.clear();
        c.ep = None;
        c.events.clear();
        c.revision += 1;
        // Made forms are never in the load order: their cached reads go.
        let made: Vec<GlobalFormId> = c
            .potions
            .keys()
            .chain(c.enchantments.keys())
            .copied()
            .collect();
        self.magic.forget_items(&made);
        // The counter of made ids stays past them.
        let top = self
            .crafting
            .potions
            .keys()
            .chain(self.crafting.enchantments.keys())
            .chain(self.crafting.items.keys())
            .map(|g| g.local_id())
            .max()
            .unwrap_or(0);
        self.lookups.created = self.lookups.created.max(top);
    }

    /// A new id for a form made at play.
    pub(crate) fn new_created_id(&mut self) -> GlobalFormId {
        self.crafting.revision += 1;
        self.lookups.created = self.lookups.created.saturating_add(1);
        GlobalFormId::new(crate::conditions::CREATED_PLUGIN, self.lookups.created)
    }

    /// What crafting has to tell the player, oldest first.
    pub fn take_crafting_events(&mut self) -> Vec<CraftingEvent> {
        std::mem::take(&mut self.crafting.events)
    }

    pub(crate) fn crafting_event(&mut self, e: CraftingEvent) {
        if self.crafting.events.len() < 256 {
            self.crafting.events.push(e);
        }
    }

    /// The player's level in `skill` now (with what fortifies it).
    pub(crate) fn player_skill(&mut self, skill: &str) -> f32 {
        let p = self.player;
        self.av_get(p, skill).unwrap_or(15.0).max(0.0)
    }

    /// `value` after the player's perks on a crafting entry point, asked
    /// about `about` (the conditions' crafting functions read it).
    pub(crate) fn crafting_perk(
        &mut self,
        entry_point: u8,
        value: f32,
        tab: Option<GlobalFormId>,
        about: Option<Crafting>,
    ) -> f32 {
        let before = std::mem::replace(&mut self.crafting.ep, about);
        let p = self.player;
        let v = self.perk_value(p, entry_point, value, [tab, None]);
        self.crafting.ep = before;
        v
    }

    // ------------------------------------------------------- items

    /// The item `id` is: one made at play, else the load order's.
    pub fn item_info(&self, id: GlobalFormId) -> Option<ItemInfo> {
        let c = &self.crafting;
        if let Some(p) = c.potions.get(&id) {
            return Some(ItemInfo {
                kind: if p.poison {
                    ItemType::Poison
                } else {
                    ItemType::Potion
                },
                value: i32::try_from(p.value).unwrap_or(i32::MAX),
                weight: CREATED_ITEM_WEIGHT,
                damage: None,
                armor: None,
                armor_type: None,
                playable: true,
                edid: String::new(),
                enchantment: None,
                charge: 0,
                keywords: Vec::new(),
            });
        }
        if let Some(i) = c.items.get(&id) {
            let mut info = self.world.item_info(i.base)?;
            info.value = i.value;
            info.enchantment = Some(i.enchantment);
            info.charge = u16::try_from(i.charge).unwrap_or(u16::MAX);
            return Some(info);
        }
        self.world.item_info(id)
    }

    /// The record an item is drawn and worn as: the base of an item
    /// enchanted at play, else itself.
    pub fn base_item(&self, id: GlobalFormId) -> GlobalFormId {
        self.crafting.items.get(&id).map_or(id, |i| i.base)
    }

    /// The item made at play `id`.
    pub fn created_item(&self, id: GlobalFormId) -> Option<&CreatedItem> {
        self.crafting.items.get(&id)
    }

    /// The potion made at play `id`.
    pub fn created_potion(&self, id: GlobalFormId) -> Option<&CreatedPotion> {
        self.crafting.potions.get(&id)
    }

    /// The enchantment made at play `id`.
    pub fn created_enchantment(&self, id: GlobalFormId) -> Option<&CreatedEnchantment> {
        self.crafting.enchantments.get(&id)
    }

    /// A potion or enchantment made at play, as a magic item.
    pub(crate) fn created_magic_item(&mut self, id: GlobalFormId) -> Option<MagicItem> {
        let (kind, effects, weapon, cost, charge) = if let Some(p) = self.crafting.potions.get(&id)
        {
            let kind = if p.poison {
                MagicKind::Poison
            } else {
                MagicKind::Potion
            };
            (kind, p.effects.clone(), false, 0.0, 0.0)
        } else {
            let e = self.crafting.enchantments.get(&id)?;
            (
                MagicKind::Enchantment,
                e.effects.clone(),
                e.weapon,
                e.cost,
                e.charge as f32,
            )
        };
        let mut item = MagicItem::blank(id, kind);
        if kind == MagicKind::Enchantment {
            use sky_records::magic::{casting, delivery};
            item.manual_cost = true;
            item.stored_cost = cost;
            item.charge = charge;
            if weapon {
                item.casting = casting::FIRE_AND_FORGET;
                item.delivery = delivery::CONTACT;
            } else {
                item.casting = casting::CONSTANT_EFFECT;
                item.delivery = delivery::SELF;
            }
        } else {
            item.manual_cost = true;
            if kind == MagicKind::Poison {
                item.flags = sky_records::magic::ALCH_POISON;
            }
        }
        for e in effects {
            let Some(def) = self.magic_effect(e.effect) else {
                continue;
            };
            item.effects.push(ItemEffect {
                def,
                magnitude: e.magnitude,
                area: e.area,
                duration: e.duration,
                conditions: Vec::new(),
            });
        }
        Some(item)
    }

    /// The enchantment `item` carries (its `EITM`, or the one made).
    pub fn item_enchantment(&self, item: GlobalFormId) -> Option<GlobalFormId> {
        self.item_info(item).and_then(|i| i.enchantment)
    }

    // --------------------------------------------------- worn magic

    /// The worn enchantments of `actor` once more: what ended its effects
    /// (death, `Reset`) left them listed as on.
    pub(crate) fn put_worn_again(&mut self, actor: GlobalFormId) {
        for e in self.crafting.worn.remove(&actor).unwrap_or_default() {
            self.dispel_spell(actor, e);
        }
        self.sync_worn_enchantments(actor);
    }

    /// Puts on `actor` the enchantments of the apparel it wears, and
    /// takes off those of what it no longer wears.
    pub fn sync_worn_enchantments(&mut self, actor: GlobalFormId) {
        let inv = self.inventory(actor);
        let mut now = Vec::new();
        for &form in &inv.equipped {
            let Some(info) = self.item_info(form) else {
                continue;
            };
            if info.kind != ItemType::Armor {
                continue;
            }
            if let Some(e) = info.enchantment
                && self
                    .magic_item(e)
                    .is_some_and(|m| m.casting == sky_records::magic::casting::CONSTANT_EFFECT)
            {
                now.push(e);
            }
        }
        now.sort_unstable();
        let before = self.crafting.worn.get(&actor).cloned().unwrap_or_default();
        if before == now {
            return;
        }
        // Each item counts: one effect of their summed magnitude (UESP
        // "Skyrim:Magic Items").
        let count = |l: &[GlobalFormId], e| l.iter().filter(|&&x| x == e).count();
        for &e in &before {
            if count(&before, e) != count(&now, e) {
                self.dispel_spell(actor, e);
            }
        }
        for (i, &e) in now.iter().enumerate() {
            let worn = count(&now, e);
            if (i == 0 || now[i - 1] != e)
                && count(&before, e) != worn
                && let Some(mut item) = self.magic_item(e)
            {
                if worn > 1 {
                    for effect in &mut Arc::make_mut(&mut item).effects {
                        effect.magnitude *= worn as f32;
                    }
                }
                self.apply_magic(crate::magic::Cast {
                    item: &item,
                    target: actor,
                    caster: Some(actor),
                    seconds: None,
                    splash: false,
                });
            }
        }
        if now.is_empty() {
            self.crafting.worn.remove(&actor);
        } else if self.crafting.worn.len() < MAX_CREATED || self.crafting.worn.contains_key(&actor)
        {
            self.crafting.worn.insert(actor, now);
        }
    }

    // --------------------------------------------------- records

    /// Every `COBJ` of the load order.
    pub fn recipes(&mut self) -> Arc<Vec<Arc<Recipe>>> {
        if let Some(r) = &self.crafting.recipes {
            return r.clone();
        }
        let world = self.world.clone();
        let order = world.load_order();
        let mut out = Vec::new();
        for id in world.ids_with_signature(*b"COBJ") {
            let r = world.with_record(id, |info, body| {
                let res = |f: sky_records::FormRef| {
                    f.resolve(order, info.plugin)
                        .ok()
                        .filter(|g| *g != GlobalFormId::NULL)
                };
                let c = sky_records::Cobj::decode(body, info.localized).ok()?;
                Some(Recipe {
                    id,
                    edid: c.edid.to_string(),
                    components: c
                        .components
                        .iter()
                        .filter_map(|&(f, n)| Some((res(f)?, u32::try_from(n).ok()?)))
                        .filter(|c| c.1 > 0)
                        .collect(),
                    conditions: c.conditions.iter().map(|x| Cond::resolve(x, res)).collect(),
                    created: res(c.created?)?,
                    workbench: res(c.workbench?)?,
                    count: u32::from(c.made()),
                })
            });
            if let Some(Ok(Some(r))) = r {
                out.push(Arc::new(r));
            }
        }
        let out = Arc::new(out);
        self.crafting.recipes = Some(out.clone());
        out
    }

    /// The ingredient `id`; None for anything else.
    pub fn ingredient(&mut self, id: GlobalFormId) -> Option<Arc<Ingredient>> {
        if let Some(i) = self.crafting.ingredients.get(&id) {
            return i.clone();
        }
        let world = self.world.clone();
        let order = world.load_order();
        let i = world
            .with_record(id, |info, body| {
                if info.signature.0 != *b"INGR" {
                    return None;
                }
                let g = Ingr::decode(body, info.localized).ok()?;
                let res = |f: sky_records::FormRef| {
                    f.resolve(order, info.plugin)
                        .ok()
                        .filter(|g| *g != GlobalFormId::NULL)
                };
                let finite = |x: f32| if x.is_finite() { x.max(0.0) } else { 0.0 };
                Some(Ingredient {
                    id,
                    value: g.data.map_or(0, |d| d.value),
                    effects: g
                        .effects
                        .iter()
                        .filter_map(|e| {
                            Some(IngredientEffect {
                                effect: res(e.effect)?,
                                magnitude: finite(e.magnitude),
                                area: e.area,
                                duration: e.duration,
                            })
                        })
                        .take(4)
                        .collect(),
                })
            })
            .and_then(|r| r.ok().flatten())
            .map(Arc::new);
        if self.crafting.ingredients.len() < MAX_CREATED {
            self.crafting.ingredients.insert(id, i.clone());
        }
        i
    }

    /// The soul gem `id`; None for anything else.
    pub fn soul_gem(&mut self, id: GlobalFormId) -> Option<SoulGem> {
        if let Some(g) = self.crafting.gems.get(&id) {
            return *g;
        }
        let world = self.world.clone();
        let order = world.load_order();
        let reusable = GlobalFormId::new(0, KW_REUSABLE_SOUL_GEM);
        let g = world
            .with_record(id, |info, body| {
                if info.signature.0 != *b"SLGM" {
                    return None;
                }
                let g = Slgm::decode(body, info.localized).ok()?;
                let res = |f: sky_records::FormRef| {
                    f.resolve(order, info.plugin)
                        .ok()
                        .filter(|g| *g != GlobalFormId::NULL)
                };
                let keywords: Vec<GlobalFormId> =
                    g.keywords.forms.iter().filter_map(|&k| res(k)).collect();
                let capacity = g.capacity.unwrap_or(0).min(5);
                Some(SoulGem {
                    id,
                    soul: g.soul.unwrap_or(0).min(5),
                    capacity,
                    linked: g.linked.and_then(res),
                    black: info.flags & SLGM_HOLDS_NPC != 0,
                    reusable: keywords.contains(&reusable),
                })
            })
            .and_then(|r| r.ok().flatten());
        if self.crafting.gems.len() < MAX_CREATED {
            self.crafting.gems.insert(id, g);
        }
        g
    }
}

impl crate::Runtime {
    pub fn crafting_settings(&self) -> CraftingSettings {
        lock(&self.shared).crafting_settings()
    }
    /// What crafting has to tell the player (`State::take_crafting_events`).
    pub fn take_crafting_events(&mut self) -> Vec<CraftingEvent> {
        lock(&self.shared).take_crafting_events()
    }
    /// The item `id` is (`State::item_info`).
    pub fn item_info(&self, id: GlobalFormId) -> Option<ItemInfo> {
        lock(&self.shared).item_info(id)
    }
    /// `State::base_item`.
    pub fn base_item(&self, id: GlobalFormId) -> GlobalFormId {
        lock(&self.shared).base_item(id)
    }
    pub fn created_item(&self, id: GlobalFormId) -> Option<CreatedItem> {
        lock(&self.shared).created_item(id).cloned()
    }
    pub fn created_potion(&self, id: GlobalFormId) -> Option<CreatedPotion> {
        lock(&self.shared).created_potion(id).cloned()
    }
    pub fn created_enchantment(&self, id: GlobalFormId) -> Option<CreatedEnchantment> {
        lock(&self.shared).created_enchantment(id).cloned()
    }
    pub fn item_enchantment(&self, item: GlobalFormId) -> Option<GlobalFormId> {
        lock(&self.shared).item_enchantment(item)
    }
    pub fn tempered(&self, holder: GlobalFormId, form: GlobalFormId) -> Vec<u16> {
        lock(&self.shared).tempered(holder, form)
    }
    pub fn best_temper(&self, holder: GlobalFormId, form: GlobalFormId) -> u16 {
        lock(&self.shared).best_temper(holder, form)
    }
    pub fn sync_worn_enchantments(&mut self, actor: GlobalFormId) {
        lock(&self.shared).sync_worn_enchantments(actor)
    }
    pub fn recipes(&self) -> Arc<Vec<Arc<Recipe>>> {
        lock(&self.shared).recipes()
    }
    pub fn ingredient(&self, id: GlobalFormId) -> Option<Arc<Ingredient>> {
        lock(&self.shared).ingredient(id)
    }
    pub fn soul_gem(&self, id: GlobalFormId) -> Option<SoulGem> {
        lock(&self.shared).soul_gem(id)
    }
    /// Changes whenever a form is made or a save restored.
    pub fn crafting_revision(&self) -> u64 {
        lock(&self.shared).crafting.revision
    }
    /// Every item made at play.
    pub fn created_items(&self) -> Vec<CreatedItem> {
        lock(&self.shared)
            .crafting
            .items
            .values()
            .cloned()
            .collect()
    }
    /// Every potion made at play.
    pub fn created_potions(&self) -> Vec<CreatedPotion> {
        lock(&self.shared)
            .crafting
            .potions
            .values()
            .cloned()
            .collect()
    }
}
