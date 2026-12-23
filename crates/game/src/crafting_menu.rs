//! The crafting menu at a bench: what it lists and what choosing does,
//! through the rules of [`sky_runtime::smithing`],
//! [`sky_runtime::alchemy`] and [`sky_runtime::enchanting`].
//!
//! Activating a forge, grindstone, workbench, alchemy lab or arcane
//! enchanter opens the vanilla menu ([`sky_ui::CraftingMenu`]) on a
//! [`CraftingSession`]. Each change (an item made, a pick) builds the
//! menu's lists again from the runtime.
//!
//! # The benches
//!
//! - **Forge** (and tanning rack, smelter): the bench's recipes the
//!   player may make or has a part of, by material (the made item's
//!   material keyword; TODO(unverified): the vanilla category names and
//!   order). E makes the highlighted one when all its parts are carried.
//! - **Grindstone, workbench**: the player's items the bench improves,
//!   one category. The card shows the item at the level it would reach.
//!   E improves it; when it cannot be, the HUD says why
//!   (`sLackRequiredToImprove`, `sLackRequiredSkillToImprove`,
//!   `sLackRequiredPerkToImproveMagical`).
//! - **Alchemy lab**: the ingredients carried, under "Ingredients" and
//!   under each effect known of them (partitioned categories, an
//!   ingredient in up to four). E picks or drops one (three at most);
//!   with a potion to make, the card shows it and R mixes one.
//! - **Arcane enchanter**: four categories: items to disenchant (the
//!   enchanted weapons and apparel whose enchantment is not known), items
//!   to enchant, the known enchantments that fit the picked item, and the
//!   filled soul gems. E disenchants, or picks (one item, one gem, as
//!   many enchantments as allowed). R enchants: a weapon first asks for the
//!   strength of its effects on a slider (the strongest effect's magnitude,
//!   and what a hit then costs of the gem's charge), then both kinds ask
//!   for the item's name (it starts as the base's). Disenchanting asks
//!   `sConfirmDisenchant` first, and leaving with picks made asks
//!   `sQuitAlchemy` or `sQuitEnchanting`, through the message box (the
//!   `ConfirmMessage` frame of `craftingmenu.swf`, whose compiled
//!   ActionScript was read, has no one to answer to).
//!   TODO(unverified): that the craft button shows once everything is
//!   picked even when the gem is too small (`sSoulGemTooSmall` then), the
//!   default name, the name's length, and the meter's scale of the slider's
//!   card (`usedCharge`: the share of the gem's charge a hit uses).

use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_runtime::crafting::{ALCHEMY, CreatedEffect, ENCHANTING, Recipe, SMITHING};
use sky_runtime::enchanting::{EnchantBlock, MAX_NAME_CHARS, clean_name, slider_power};
use sky_runtime::smithing::TemperBlock;
use sky_ui::crafting_menu::{ALL_PARTITIONS, CardExtra};
use sky_ui::{
    CraftingCategory, CraftingEvent, CraftingItem, CraftingKind, CraftingView, ItemCard, ItemKind,
    MessageAnswer, Requirement,
};
use sky_world::World;
use sky_world::items::ItemType;

use crate::crafting::Bench;
use crate::items::{CatalogItem, ItemCatalog, ui_kind};
use crate::names::Names;

/// The game settings the menu shows.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuTexts {
    /// `sCraft`, `sWeaponSmithing`, `sArmorSmithing`, `sEnchanting`,
    /// `sAlchemy`: the title, by [`Bench::title_setting`].
    pub titles: [String; 5],
    /// `sConstructibleMenuDescription`, `sSmithingMenuDescription`,
    /// `sEnchantMenuDescription`, `sAlchemyMenuDescription`.
    pub descriptions: [String; 4],
    /// `sRequirements`.
    pub requirements: String,
    /// `sCreate`, `sCraft`, `sImprovement`: the buttons.
    pub create: String,
    pub craft: String,
    pub improve: String,
    /// `sIngredients`.
    pub ingredients: String,
    /// `sDisenchant`, `sItem`, `sEnchantment`, `sSoulGem`.
    pub enchant_categories: [String; 4],
    /// `sLackRequiredToCreate`, `sLackRequiredToImprove`,
    /// `sLackRequiredSkillToImprove`, `sLackRequiredPerkToImproveMagical`.
    pub lack_create: String,
    pub lack_improve: String,
    pub lack_skill: String,
    pub lack_perk: String,
    /// `sEnchantArmorIncompatible`, `sEnchantmentKnown`.
    pub incompatible: String,
    pub known: String,
    /// `sConfirmDisenchant`, `sQuitAlchemy`, `sQuitEnchanting`,
    /// `sSoulGemTooSmall`: the confirmations and what a gem too small
    /// says.
    pub confirm_disenchant: String,
    pub quit_alchemy: String,
    pub quit_enchanting: String,
    pub gem_too_small: String,
    /// `sYes` and `sNo`: the confirmations' buttons.
    pub yes: String,
    pub no: String,
    /// The skills' names (`AVSmithing`, `AVAlchemy`, `AVEnchanting`).
    pub skills: [String; 3],
}

const SETTINGS: [&str; 23] = [
    "sCraft",
    "sWeaponSmithing",
    "sArmorSmithing",
    "sEnchanting",
    "sAlchemy",
    "sConstructibleMenuDescription",
    "sSmithingMenuDescription",
    "sEnchantMenuDescription",
    "sAlchemyMenuDescription",
    "sRequirements",
    "sCreate",
    "sCraft",
    "sImprovement",
    "sIngredients",
    "sDisenchant",
    "sItem",
    "sEnchantment",
    "sSoulGem",
    "sLackRequiredToCreate",
    "sLackRequiredToImprove",
    "sLackRequiredSkillToImprove",
    "sLackRequiredPerkToImproveMagical",
    "sEnchantArmorIncompatible",
];

/// The setting read after [`SETTINGS`]: the enchantment already known.
const KNOWN_SETTING: &str = "sEnchantmentKnown";

/// The settings read after [`KNOWN_SETTING`].
const MORE_SETTINGS: [&str; 6] = [
    "sConfirmDisenchant",
    "sQuitAlchemy",
    "sQuitEnchanting",
    "sSoulGemTooSmall",
    "sYes",
    "sNo",
];

impl Default for MenuTexts {
    fn default() -> MenuTexts {
        let s = |t: &str| t.to_string();
        MenuTexts {
            titles: ["Craft", "Smithing", "Smithing", "Enchanting", "Alchemy"].map(s),
            descriptions: [
                "Select items to craft",
                "Select an item to improve",
                "Select an item, an enchantment and a soul gem",
                "Select ingredients",
            ]
            .map(s),
            requirements: s("Requirements"),
            create: s("Create"),
            craft: s("Craft"),
            improve: s("Improve"),
            ingredients: s("Ingredients"),
            enchant_categories: ["Disenchant", "Item", "Enchantment", "Soul Gem"].map(s),
            lack_create: s("You lack the required items to create this."),
            lack_improve: s("You lack the required items to improve this."),
            lack_skill: s("You lack the skill to improve this item any further."),
            lack_perk: s("You lack the perk to improve magical items."),
            incompatible: s("That enchantment cannot be applied to this item."),
            known: s("You already know this enchantment."),
            confirm_disenchant: s(
                "Are you sure you want to destroy this item and learn its effects?",
            ),
            quit_alchemy: s("Quit alchemy?"),
            quit_enchanting: s("Quit enchanting?"),
            gem_too_small: s("No soul gem large enough."),
            yes: s("Yes"),
            no: s("No"),
            skills: ["Smithing", "Alchemy", "Enchanting"].map(s),
        }
    }
}

impl MenuTexts {
    /// The texts in the order of [`SETTINGS`], then the known
    /// enchantment's ([`KNOWN_SETTING`]), then [`MORE_SETTINGS`].
    fn slots(&mut self) -> Vec<&mut String> {
        let [a, b, c, d, e] = &mut self.titles;
        let [f, g, h, i] = &mut self.descriptions;
        let [j, k, l, m] = &mut self.enchant_categories;
        vec![
            a,
            b,
            c,
            d,
            e,
            f,
            g,
            h,
            i,
            &mut self.requirements,
            &mut self.create,
            &mut self.craft,
            &mut self.improve,
            &mut self.ingredients,
            j,
            k,
            l,
            m,
            &mut self.lack_create,
            &mut self.lack_improve,
            &mut self.lack_skill,
            &mut self.lack_perk,
            &mut self.incompatible,
            &mut self.known,
            &mut self.confirm_disenchant,
            &mut self.quit_alchemy,
            &mut self.quit_enchanting,
            &mut self.gem_too_small,
            &mut self.yes,
            &mut self.no,
        ]
    }

    /// The texts from the load order (the defaults are the English ones
    /// when a setting is missing).
    pub fn read(world: &World<'_>, names: Option<&Names>) -> MenuTexts {
        let mut t = MenuTexts::default();
        let Some(names) = names else {
            return t;
        };
        let mut keys: Vec<&str> = SETTINGS.to_vec();
        keys.push(KNOWN_SETTING);
        keys.extend(MORE_SETTINGS);
        let found = names.setting_texts(world, &keys);
        let slots = t.slots();
        debug_assert_eq!(slots.len(), keys.len());
        for (slot, text) in slots.into_iter().zip(found) {
            if let Some(text) = text.filter(|s| !s.trim().is_empty()) {
                *slot = text;
            }
        }
        let skills = names.actor_value_names(world, &["AVSmithing", "AVAlchemy", "AVEnchanting"]);
        for (slot, text) in t.skills.iter_mut().zip(skills) {
            if let Some(text) = text.filter(|s| !s.is_empty()) {
                *slot = text;
            }
        }
        t
    }
}

/// The menu's kind for a bench.
pub fn menu_kind(bench: Bench) -> CraftingKind {
    match bench {
        Bench::CreateObject => CraftingKind::Construct,
        Bench::SmithingWeapon | Bench::SmithingArmor => CraftingKind::Smithing,
        Bench::Enchanting => CraftingKind::Enchanting,
        Bench::Alchemy => CraftingKind::Alchemy,
    }
}

/// The enchanter's categories (bits).
const DISENCHANT: u32 = 1;
const ITEM: u32 = 2;
const ENCHANTMENT: u32 = 4;
const SOUL_GEM: u32 = 8;

/// What a line of the menu stands for.
#[derive(Debug, Clone, PartialEq)]
enum Line {
    Recipe(Arc<Recipe>),
    Improve(GlobalFormId),
    Ingredient(GlobalFormId),
    Disenchant(GlobalFormId),
    Item(GlobalFormId),
    Enchantment(GlobalFormId),
    Gem(GlobalFormId),
}

/// Where enchanting is between the craft button and the new item.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Flow {
    /// Picking.
    Picking,
    /// The strength slider is up, over `min..=max` magnitudes.
    Slider { max: u32 },
    /// The name box is up.
    Naming,
}

/// What a confirmation the player was asked decides.
#[derive(Debug, Clone, PartialEq)]
enum Confirm {
    Disenchant(GlobalFormId),
    Leave,
}

/// What the session asks the menu or the message box for next.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// The strength slider, `current` of `min..=max`.
    Slider { min: u32, max: u32, current: u32 },
    /// The name box, starting at `text`.
    Name { text: String, max_chars: u32 },
    /// A yes or no in the message box.
    Confirm { text: String },
}

/// The game's side of an open crafting menu.
#[derive(Debug, Clone)]
pub struct CraftingSession {
    pub bench: Bench,
    /// The bench's keywords: its recipes'.
    pub keywords: Vec<GlobalFormId>,
    /// The lines of the last view, by item id.
    lines: Vec<Line>,
    /// Alchemy: the ingredients picked.
    ingredients: Vec<GlobalFormId>,
    /// Enchanting: the item, the enchantments and the gem picked.
    item: Option<GlobalFormId>,
    enchantments: Vec<GlobalFormId>,
    gem: Option<GlobalFormId>,
    flow: Flow,
    /// A weapon's strength: the share of the strongest magnitude the
    /// slider is at (0 to 1).
    power: f32,
    /// What the session wants shown next ([`CraftingSession::take_ask`]).
    ask: Option<Ask>,
    /// The confirmation shown and what a yes does; its text is the
    /// message box's request.
    prompt: Option<(String, Confirm)>,
}

/// What the session needs of the game.
pub struct CraftContext<'a> {
    pub rt: &'a mut Runtime,
    pub world: &'a World<'static>,
    pub names: Option<&'a Names>,
    pub catalog: &'a mut ItemCatalog,
    pub texts: &'a MenuTexts,
}

impl CraftContext<'_> {
    fn item(&mut self, id: GlobalFormId) -> Option<Arc<CatalogItem>> {
        self.catalog.sync_made(self.world, self.names, self.rt);
        self.catalog.get(self.world, self.names, id)
    }

    fn name(&mut self, id: GlobalFormId) -> String {
        match self.item(id) {
            Some(i) => i.name.clone(),
            None => self
                .names
                .and_then(|n| n.full(self.world, id))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| format!("{:08X}", id.local_id())),
        }
    }

    fn count(&self, id: GlobalFormId) -> u32 {
        self.rt.item_count(self.rt.player(), id)
    }
}

/// The card of `item` (its kind's).
fn card_of(item: &CatalogItem) -> ItemCard {
    let i = &item.info;
    ItemCard {
        value: i.value,
        weight: i.weight,
        damage: i.damage,
        armor: i.armor,
        skill: crate::items::armor_skill(i.armor_type).into(),
        ..ItemCard::default()
    }
}

/// A line for `count` of `item`.
fn line_of(item: &CatalogItem, count: u32, filter: u32) -> CraftingItem {
    CraftingItem {
        id: 0,
        name: item.name.clone(),
        count,
        kind: ui_kind(item.info.kind),
        filter,
        enabled: true,
        chosen: false,
        card: card_of(item),
        requirements: Vec::new(),
        extra: CardExtra::None,
    }
}

/// The forge's material categories, in order: the keywords' editor ids
/// (after `WeapMaterial`, `ArmorMaterial`, `DLC1`, `DLC2`) and names.
/// TODO(unverified): the vanilla names and order.
const MATERIALS: [(&[&str], &str); 18] = [
    (&["Iron", "IronBanded"], "IRON"),
    (&["Steel"], "STEEL"),
    (
        &[
            "Imperial",
            "ImperialLight",
            "ImperialHeavy",
            "ImperialStudded",
        ],
        "IMPERIAL",
    ),
    (&["Leather", "Hide", "Studded", "Stormcloak"], "LEATHER"),
    (&["Elven", "ElvenGilded"], "ELVEN"),
    (&["SteelPlate", "Scaled"], "ADVANCED"),
    (&["Glass"], "GLASS"),
    (&["Dwarven"], "DWARVEN"),
    (&["Orcish"], "ORCISH"),
    (&["Ebony"], "EBONY"),
    (&["Daedric"], "DAEDRIC"),
    (&["Dragonplate", "Dragonscale", "Dragonbone"], "DRAGON"),
    (&["Silver"], "SILVER"),
    (&["BonemoldHeavy", "Bonemold"], "BONEMOLD"),
    (&["Chitin", "ChitinLight", "ChitinHeavy"], "CHITIN"),
    (&["Nordic", "NordicHeavy"], "NORDIC"),
    (&["Stalhrim", "StalhrimHeavy", "StalhrimLight"], "STALHRIM"),
    (&["Draugr"], "DRAUGR"),
];

/// The material of a keyword's editor id, as an index into the forge's
/// material categories.
pub fn material_of(edid: &str) -> Option<usize> {
    let mut s = edid;
    for p in ["DLC1", "DLC2"] {
        s = s.strip_prefix(p).unwrap_or(s);
    }
    let s = ["WeapMaterial", "WeaponMaterial", "ArmorMaterial"]
        .iter()
        .find_map(|p| s.strip_prefix(p))?;
    MATERIALS
        .iter()
        .position(|(names, _)| names.iter().any(|n| n.eq_ignore_ascii_case(s)))
}

/// The text of each of `effects`: its `DNAM` with `<mag>`, `<dur>` and
/// `<area>` filled in, one after another.
pub fn effects_text(world: &World<'_>, names: Option<&Names>, effects: &[CreatedEffect]) -> String {
    use sky_records::{LString, RecordView, magic::Mgef};
    let mut out = Vec::new();
    for e in effects {
        let text = world
            .with_record(e.effect, |info, body| {
                Some(
                    match Mgef::decode(body, info.localized).ok()?.description? {
                        LString::Inline(t) => t.to_string(),
                        LString::Id { id, table } => names?.table_text(info.plugin, id, table)?,
                    },
                )
            })
            .and_then(|r| r.ok().flatten());
        let Some(text) = text else { continue };
        let num = |n: f32| format!("{}", n.round() as i64);
        let filled = text
            .replace("<mag>", &num(e.magnitude))
            .replace("<dur>", &e.duration.to_string())
            .replace("<area>", &e.area.to_string());
        let filled = filled.trim();
        if !filled.is_empty() {
            out.push(filled.to_string());
        }
    }
    out.join(" ")
}

impl CraftingSession {
    pub fn new(bench: Bench, keywords: Vec<GlobalFormId>) -> CraftingSession {
        CraftingSession {
            bench,
            keywords,
            lines: Vec::new(),
            ingredients: Vec::new(),
            item: None,
            enchantments: Vec::new(),
            gem: None,
            flow: Flow::Picking,
            power: 1.0,
            ask: None,
            prompt: None,
        }
    }

    pub fn kind(&self) -> CraftingKind {
        menu_kind(self.bench)
    }

    /// The ingredients picked (alchemy).
    pub fn picked_ingredients(&self) -> &[GlobalFormId] {
        &self.ingredients
    }

    /// The item, enchantments and gem picked (enchanting).
    pub fn picked_enchanting(
        &self,
    ) -> (Option<GlobalFormId>, &[GlobalFormId], Option<GlobalFormId>) {
        (self.item, &self.enchantments, self.gem)
    }

    /// What the menu shows now.
    pub fn view(&mut self, cx: &mut CraftContext<'_>) -> CraftingView {
        let t = cx.texts;
        let me = cx.rt.player();
        let (title, description, skill) = match self.bench {
            Bench::CreateObject => (&t.titles[0], &t.descriptions[0], 0),
            Bench::SmithingWeapon => (&t.titles[1], &t.descriptions[1], 0),
            Bench::SmithingArmor => (&t.titles[2], &t.descriptions[1], 0),
            Bench::Enchanting => (&t.titles[3], &t.descriptions[2], 2),
            Bench::Alchemy => (&t.titles[4], &t.descriptions[3], 1),
        };
        let skill_key = [SMITHING, ALCHEMY, ENCHANTING][skill];
        let level = cx
            .rt
            .actor_value(me, skill_key)
            .map_or(15, |v| v.clamp(0.0, 100.0) as u32);
        let percent = cx.rt.skill_progress(skill_key) * 100.0;
        let mut view = CraftingView {
            title: title.clone(),
            description: description.clone(),
            requirements_title: t.requirements.clone(),
            skill: Some((t.skills[skill].clone(), level, percent)),
            buttons: [String::new(), "$Exit".into(), String::new(), String::new()],
            ..CraftingView::default()
        };
        let lines = match self.bench {
            Bench::CreateObject => self.construct(cx, &mut view),
            Bench::SmithingWeapon | Bench::SmithingArmor => self.improve(cx, &mut view),
            Bench::Alchemy => self.alchemy(cx, &mut view),
            Bench::Enchanting => self.enchanter(cx, &mut view),
        };
        for (i, it) in view.items.iter_mut().enumerate() {
            it.id = i as u64;
        }
        self.lines = lines;
        view
    }

    fn construct(&mut self, cx: &mut CraftContext<'_>, view: &mut CraftingView) -> Vec<Line> {
        view.buttons[0] = cx.texts.create.clone();
        let recipes = cx.rt.smithing_recipes(&self.keywords);
        let mut rows = Vec::new();
        for r in recipes {
            let Some(item) = cx.item(r.created) else {
                continue;
            };
            let material = item
                .info
                .keywords
                .iter()
                .filter_map(|&k| cx.world.edid_of(k))
                .find_map(|e| material_of(&e));
            let mut line = line_of(&item, r.count, 0);
            line.enabled = cx.rt.has_components(&r);
            line.requirements = r
                .components
                .iter()
                .map(|&(f, n)| Requirement {
                    name: cx.name(f),
                    needed: n,
                    have: cx.count(f),
                })
                .collect();
            rows.push((material.unwrap_or(MATERIALS.len()), line, r));
        }
        rows.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.name.cmp(&b.1.name)));
        // A category for each material present, "Misc" last.
        let mut used: Vec<usize> = rows.iter().map(|r| r.0).collect();
        used.dedup();
        for (bit, &m) in used.iter().enumerate() {
            let text = MATERIALS.get(m).map_or("MISC", |x| x.1);
            view.categories.push(CraftingCategory {
                text: text.into(),
                flag: 1 << bit.min(31),
            });
        }
        let mut lines = Vec::new();
        for (m, mut line, r) in rows {
            let bit = used.iter().position(|&u| u == m).unwrap_or(0);
            line.filter = 1 << bit.min(31);
            view.items.push(line);
            lines.push(Line::Recipe(r));
        }
        lines
    }

    fn improve(&mut self, cx: &mut CraftContext<'_>, view: &mut CraftingView) -> Vec<Line> {
        view.buttons[0] = cx.texts.improve.clone();
        let me = cx.rt.player();
        let inv = cx.rt.inventory(me);
        let weapons = self.bench == Bench::SmithingWeapon;
        view.categories.push(CraftingCategory {
            text: if weapons { "$Weapons" } else { "$Apparel" }.into(),
            flag: 1,
        });
        let mut rows = Vec::new();
        for f in cx.rt.temper_items(&self.keywords) {
            let Some(item) = cx.item(f) else { continue };
            if !item.info.playable {
                continue;
            }
            let now = inv.tempered.get(&f).copied().unwrap_or(0);
            let texts = cx.catalog.crafting_texts(cx.world, cx.names).clone();
            let record = cx.rt.base_item(f);
            let shown = crate::items::improved(cx.world, &texts, record, &item, now);
            let mut line = line_of(&shown, inv.items.get(&f).copied().unwrap_or(1), 1);
            let reach = cx.rt.can_temper(&self.keywords, f);
            line.enabled = reach.is_ok();
            let q = cx.rt.temper_quality(f).max(now);
            let after = crate::items::improved(cx.world, &texts, record, &item, q);
            line.card = card_of(&after);
            if let Some(r) = cx.rt.temper_recipe(&self.keywords, f) {
                line.requirements = r
                    .components
                    .iter()
                    .map(|&(c, n)| Requirement {
                        name: cx.name(c),
                        needed: n,
                        have: cx.count(c),
                    })
                    .collect();
            }
            rows.push((line, f));
        }
        rows.sort_by(|a, b| a.0.name.cmp(&b.0.name));
        let mut lines = Vec::new();
        for (line, f) in rows {
            view.items.push(line);
            lines.push(Line::Improve(f));
        }
        lines
    }

    fn alchemy(&mut self, cx: &mut CraftContext<'_>, view: &mut CraftingView) -> Vec<Line> {
        view.partitioned = true;
        view.buttons[0] = "$Select".into();
        view.buttons[3] = cx.texts.craft.clone();
        let me = cx.rt.player();
        let inv = cx.rt.inventory(me);
        self.ingredients.retain(|f| inv.items.contains_key(f));
        // The ingredients and the effects known of them.
        let mut rows = Vec::new();
        let mut effects: Vec<(String, GlobalFormId)> = Vec::new();
        for (&f, &n) in &inv.items {
            let Some(ingr) = cx.rt.ingredient(f) else {
                continue;
            };
            let Some(item) = cx.item(f) else { continue };
            let known = cx.rt.known_effects(f);
            let mut names = Vec::new();
            let mut ids = Vec::new();
            for (i, e) in ingr.effects.iter().enumerate().take(4) {
                if known & (1 << i) != 0 {
                    let name = cx
                        .names
                        .and_then(|nm| nm.full(cx.world, e.effect))
                        .unwrap_or_default();
                    if !effects.iter().any(|(_, id)| *id == e.effect) {
                        effects.push((name.clone(), e.effect));
                    }
                    names.push(name);
                    ids.push(Some(e.effect));
                } else {
                    names.push(String::new());
                    ids.push(None);
                }
            }
            let mut line = line_of(&item, n, 0);
            line.chosen = self.ingredients.contains(&f);
            line.extra = CardExtra::Ingredient {
                effects: names,
                count: ingr.effects.len().min(4) as u32,
            };
            rows.push((line, f, ids));
        }
        effects.sort();
        effects.truncate(254);
        view.categories.push(CraftingCategory {
            text: cx.texts.ingredients.clone(),
            flag: ALL_PARTITIONS,
        });
        for (i, (name, _)) in effects.iter().enumerate() {
            view.categories.push(CraftingCategory {
                text: name.clone(),
                flag: i as u32 + 1,
            });
        }
        rows.sort_by(|a, b| a.0.name.cmp(&b.0.name));
        let mut lines = Vec::new();
        for (mut line, f, ids) in rows {
            let mut filter = 0u32;
            let mut byte = 0;
            for id in ids.into_iter().flatten() {
                if let Some(p) = effects.iter().position(|(_, e)| *e == id) {
                    filter |= (p as u32 + 1) << (8 * byte);
                    byte += 1;
                }
            }
            line.filter = filter;
            view.items.push(line);
            lines.push(Line::Ingredient(f));
        }
        view.can_craft = cx.rt.mix_plan(&self.ingredients).is_some();
        lines
    }

    fn enchanter(&mut self, cx: &mut CraftContext<'_>, view: &mut CraftingView) -> Vec<Line> {
        view.buttons[0] = "$Select".into();
        view.buttons[3] = cx.texts.craft.clone();
        let me = cx.rt.player();
        let inv = cx.rt.inventory(me);
        let carried = |f: &GlobalFormId| inv.items.contains_key(f);
        self.item = self.item.filter(carried);
        self.gem = self.gem.filter(|g| carried(g) && cx.rt.soul_in(*g) > 0);
        for (i, text) in cx.texts.enchant_categories.iter().enumerate() {
            view.categories.push(CraftingCategory {
                text: text.clone(),
                flag: 1 << i,
            });
        }
        let mut rows: Vec<(u32, CraftingItem, Line)> = Vec::new();
        for (&f, &n) in &inv.items {
            let Some(item) = cx.item(f) else { continue };
            if !item.info.playable {
                continue;
            }
            match item.info.kind {
                ItemType::Weapon | ItemType::Armor => {
                    let enchanted = cx.rt.item_enchantment(f).is_some();
                    if enchanted {
                        if cx.rt.can_disenchant(f).is_ok() {
                            rows.push((
                                DISENCHANT,
                                line_of(&item, n, DISENCHANT),
                                Line::Disenchant(f),
                            ));
                        }
                    } else if cx.rt.enchant_plan(f, &[], GlobalFormId::NULL, 1.0)
                        != Err(EnchantBlock::Disallowed)
                    {
                        let mut line = line_of(&item, n, ITEM);
                        line.chosen = self.item == Some(f);
                        rows.push((ITEM, line, Line::Item(f)));
                    }
                }
                ItemType::SoulGem if cx.rt.soul_in(f) > 0 => {
                    let mut line = line_of(&item, n, SOUL_GEM);
                    line.chosen = self.gem == Some(f);
                    rows.push((SOUL_GEM, line, Line::Gem(f)));
                }
                _ => {}
            }
        }
        if let Some(item) = self.item {
            self.enchantments
                .retain(|&e| cx.rt.enchantment_fits(e, item));
        }
        for e in cx.rt.known_enchantments() {
            if self.item.is_some_and(|i| !cx.rt.enchantment_fits(e, i)) {
                continue;
            }
            let name = cx
                .names
                .and_then(|n| n.full(cx.world, e))
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| format!("{:08X}", e.local_id()));
            let mut line = CraftingItem {
                id: 0,
                name,
                count: 1,
                kind: ItemKind::Misc,
                filter: ENCHANTMENT,
                enabled: true,
                chosen: self.enchantments.contains(&e),
                card: ItemCard::default(),
                requirements: Vec::new(),
                extra: CardExtra::Enchanting { soul: None },
            };
            line.card.effects = String::new();
            rows.push((ENCHANTMENT, line, Line::Enchantment(e)));
        }
        rows.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.name.cmp(&b.1.name)));
        let mut lines = Vec::new();
        for (_, line, l) in rows {
            view.items.push(line);
            lines.push(l);
        }
        // The button shows once everything is picked; a gem too small is
        // told when it is pressed (`sSoulGemTooSmall`).
        view.can_craft = self.plan(cx).is_some()
            || (self.picked_all() && self.plan_error(cx) == Some(EnchantBlock::Gem));
        lines
    }

    fn picked_all(&self) -> bool {
        self.item.is_some() && self.gem.is_some() && !self.enchantments.is_empty()
    }

    fn plan(&self, cx: &mut CraftContext<'_>) -> Option<sky_runtime::enchanting::EnchantPlan> {
        let (item, gem) = (self.item?, self.gem?);
        cx.rt
            .enchant_plan(item, &self.enchantments, gem, self.power)
            .ok()
    }

    /// Why the picks make nothing.
    fn plan_error(&self, cx: &mut CraftContext<'_>) -> Option<EnchantBlock> {
        let (item, gem) = (self.item?, self.gem?);
        cx.rt
            .enchant_plan(item, &self.enchantments, gem, self.power)
            .err()
    }

    /// Whether leaving would lose picks (alchemy's ingredients, the
    /// enchanter's item, enchantments or gem).
    pub fn has_picks(&self) -> bool {
        match self.bench {
            Bench::Alchemy => !self.ingredients.is_empty(),
            Bench::Enchanting => {
                self.item.is_some() || self.gem.is_some() || !self.enchantments.is_empty()
            }
            _ => false,
        }
    }

    /// What the session wants shown next, once.
    pub fn take_ask(&mut self) -> Option<Ask> {
        self.ask.take()
    }

    /// Whether the strength slider or the name box is up: the picks
    /// stay as they are.
    pub fn busy(&self) -> bool {
        self.flow != Flow::Picking
    }

    /// What the card shows in place of the highlighted line: the potion
    /// the picked ingredients make, the item the enchanter would make.
    pub fn result(&self, cx: &mut CraftContext<'_>) -> Option<CraftingItem> {
        match self.bench {
            Bench::Alchemy => {
                let plan = cx.rt.mix_plan(&self.ingredients)?;
                let name = cx
                    .names
                    .and_then(|n| n.full(cx.world, plan.name_effect))
                    .unwrap_or_default();
                let texts = cx.catalog.crafting_texts(cx.world, cx.names);
                let prefix = if plan.poison {
                    &texts.poison_prefix
                } else {
                    &texts.potion_prefix
                };
                Some(CraftingItem {
                    id: u64::MAX,
                    name: format!("{prefix}{name}"),
                    count: plan.count,
                    kind: if plan.poison {
                        ItemKind::Poison
                    } else {
                        ItemKind::Potion
                    },
                    filter: 0,
                    enabled: true,
                    chosen: false,
                    card: ItemCard {
                        value: i32::try_from(plan.value).unwrap_or(i32::MAX),
                        weight: 0.5,
                        effects: effects_text(cx.world, cx.names, &plan.effects),
                        ..ItemCard::default()
                    },
                    requirements: Vec::new(),
                    extra: CardExtra::None,
                })
            }
            Bench::Enchanting => {
                let plan = self.plan(cx)?;
                let item = cx.item(self.item?)?;
                let mut line = line_of(&item, 1, 0);
                line.id = u64::MAX;
                line.card.effects = effects_text(cx.world, cx.names, &plan.effects);
                line.extra = match self.flow {
                    Flow::Slider { .. } => CardExtra::EnchantingSlider {
                        used_percent: if plan.charge > 0 {
                            plan.cost / plan.charge as f32 * 100.0
                        } else {
                            0.0
                        },
                        charges: plan.uses,
                    },
                    _ => CardExtra::Enchanting { soul: None },
                };
                Some(line)
            }
            _ => None,
        }
    }

    /// Does what `e` asks; returns what the HUD should say.
    pub fn handle(&mut self, e: CraftingEvent, cx: &mut CraftContext<'_>) -> Vec<String> {
        let mut out = Vec::new();
        match e {
            CraftingEvent::Choose { id } => {
                let Some(line) = self.lines.get(id as usize).cloned() else {
                    return out;
                };
                self.choose(line, cx, &mut out);
            }
            CraftingEvent::Craft => match self.bench {
                Bench::Alchemy => {
                    if cx.rt.mix(&self.ingredients).is_some() {
                        self.ingredients.clear();
                    }
                }
                Bench::Enchanting => self.begin_enchant(cx, &mut out),
                _ => {}
            },
            CraftingEvent::SliderChanged { value } => {
                if let Flow::Slider { max } = self.flow {
                    self.power = slider_power(value, max);
                }
            }
            CraftingEvent::SliderClosed { kept, value } => {
                if let Flow::Slider { max } = self.flow {
                    if kept {
                        self.power = slider_power(value, max);
                        self.begin_naming(cx);
                    } else {
                        self.flow = Flow::Picking;
                        self.power = 1.0;
                    }
                }
            }
            CraftingEvent::Named { name } => {
                if self.flow == Flow::Naming {
                    self.flow = Flow::Picking;
                    if let Some(name) = name {
                        self.finish_enchant(&name, cx, &mut out);
                    }
                }
            }
            CraftingEvent::Leave => {
                let text = match self.bench {
                    Bench::Alchemy => cx.texts.quit_alchemy.clone(),
                    _ => cx.texts.quit_enchanting.clone(),
                };
                self.confirm(text, Confirm::Leave);
            }
            CraftingEvent::Highlight { .. } | CraftingEvent::Aux | CraftingEvent::Closed => {}
        }
        out
    }

    /// Asks `text` of the player; a yes does `what`.
    fn confirm(&mut self, text: String, what: Confirm) {
        self.prompt = Some((text.clone(), what));
        self.ask = Some(Ask::Confirm { text });
    }

    /// The craft button at the enchanter: a weapon asks for its strength
    /// first, then the name; a gem too small is told.
    fn begin_enchant(&mut self, cx: &mut CraftContext<'_>, out: &mut Vec<String>) {
        if !self.picked_all() || self.flow != Flow::Picking {
            return;
        }
        self.power = 1.0;
        match self.plan_error(cx) {
            None => {}
            Some(EnchantBlock::Gem) => {
                out.push(cx.texts.gem_too_small.clone());
                return;
            }
            Some(EnchantBlock::Incompatible) => {
                out.push(cx.texts.incompatible.clone());
                return;
            }
            Some(_) => return,
        }
        let Some(plan) = self.plan(cx) else { return };
        match plan.slider {
            Some((min, max)) => {
                self.flow = Flow::Slider { max };
                self.ask = Some(Ask::Slider {
                    min,
                    max,
                    current: max,
                });
            }
            None => self.begin_naming(cx),
        }
    }

    fn begin_naming(&mut self, cx: &mut CraftContext<'_>) {
        let Some(item) = self.item else {
            self.flow = Flow::Picking;
            return;
        };
        self.flow = Flow::Naming;
        // TODO(unverified): the name starts as the base item's.
        let text = cx.name(item);
        self.ask = Some(Ask::Name {
            text,
            max_chars: MAX_NAME_CHARS as u32,
        });
    }

    /// The name was given: enchants.
    fn finish_enchant(&mut self, typed: &str, cx: &mut CraftContext<'_>, out: &mut Vec<String>) {
        let (Some(item), Some(gem)) = (self.item, self.gem) else {
            return;
        };
        // The base's own name stays the base's (an empty name), so that it
        // follows the item rather than copying its text.
        let typed = clean_name(typed);
        let name = if typed == cx.name(item) { "" } else { &typed };
        match cx
            .rt
            .enchant(item, &self.enchantments, gem, self.power, name)
        {
            Ok(_) => {
                self.item = None;
                self.enchantments.clear();
                self.gem = None;
                self.power = 1.0;
            }
            Err(EnchantBlock::Incompatible) => out.push(cx.texts.incompatible.clone()),
            Err(EnchantBlock::Gem) => out.push(cx.texts.gem_too_small.clone()),
            Err(_) => {}
        }
    }

    /// The player's answer to a confirmation the session asked (in the
    /// message box). Whether the answer was this session's; what the HUD
    /// should say, and whether the menu should close, go in `done`.
    pub fn answer(&mut self, a: &MessageAnswer, cx: &mut CraftContext<'_>) -> Answered {
        let mut done = Answered::default();
        let Some((_, what)) = self.prompt.take_if(|(t, _)| *t == a.request.text) else {
            return done;
        };
        done.mine = true;
        if a.button != 0 {
            return done;
        }
        match what {
            Confirm::Leave => done.close = true,
            Confirm::Disenchant(f) => {
                if let Err(EnchantBlock::Known) = cx.rt.disenchant(f) {
                    done.notes.push(cx.texts.known.clone());
                }
            }
        }
        done
    }

    /// Whether a message box text is a confirmation of this session's.
    pub fn asked(&self, text: &str) -> bool {
        self.prompt.as_ref().is_some_and(|(t, _)| t == text)
    }

    fn choose(&mut self, line: Line, cx: &mut CraftContext<'_>, out: &mut Vec<String>) {
        match line {
            Line::Recipe(r) => {
                if cx.rt.craft(&r) == 0 {
                    out.push(cx.texts.lack_create.clone());
                }
            }
            Line::Improve(f) => match cx.rt.can_temper(&self.keywords, f) {
                Ok(_) => {
                    cx.rt.temper(&self.keywords, f);
                }
                Err(TemperBlock::Components | TemperBlock::NoRecipe) => {
                    out.push(cx.texts.lack_improve.clone())
                }
                Err(TemperBlock::Skill) => out.push(cx.texts.lack_skill.clone()),
                Err(TemperBlock::Enchanted) => out.push(cx.texts.lack_perk.clone()),
            },
            Line::Ingredient(f) => {
                if let Some(i) = self.ingredients.iter().position(|&x| x == f) {
                    self.ingredients.remove(i);
                } else if self.ingredients.len() < 3 {
                    self.ingredients.push(f);
                }
            }
            Line::Disenchant(f) => {
                // Asks first (`sConfirmDisenchant`): a yes disenchants it.
                if self.prompt.is_none() && cx.rt.can_disenchant(f).is_ok() {
                    self.confirm(cx.texts.confirm_disenchant.clone(), Confirm::Disenchant(f));
                } else if let Err(EnchantBlock::Known) = cx.rt.can_disenchant(f) {
                    out.push(cx.texts.known.clone());
                }
            }
            Line::Item(f) => {
                self.item = if self.item == Some(f) { None } else { Some(f) };
            }
            Line::Enchantment(e) => {
                if let Some(i) = self.enchantments.iter().position(|&x| x == e) {
                    self.enchantments.remove(i);
                } else if self.enchantments.len() < cx.rt.enchantments_allowed() {
                    self.enchantments.push(e);
                }
            }
            Line::Gem(g) => {
                self.gem = if self.gem == Some(g) { None } else { Some(g) };
            }
        }
    }
}

/// What an answer to a confirmation of the session did.
#[derive(Debug, Default, PartialEq)]
pub struct Answered {
    /// It was the session's confirmation.
    pub mine: bool,
    /// What the HUD should say.
    pub notes: Vec<String>,
    /// The menu should close.
    pub close: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn material_keywords_name_the_forge_categories() {
        let name = |e: &str| material_of(e).map(|i| MATERIALS[i].1);
        assert_eq!(name("WeapMaterialIron"), Some("IRON"));
        assert_eq!(name("ArmorMaterialIronBanded"), Some("IRON"));
        assert_eq!(name("ArmorMaterialSteelPlate"), Some("ADVANCED"));
        assert_eq!(name("DLC1WeapMaterialDragonbone"), Some("DRAGON"));
        assert_eq!(name("DLC2ArmorMaterialBonemoldHeavy"), Some("BONEMOLD"));
        assert_eq!(name("DLC2WeaponMaterialStalhrim"), Some("STALHRIM"));
        assert_eq!(name("VendorItemWeapon"), None);
        assert_eq!(name("ArmorMaterialUnknownThing"), None);
    }

    #[test]
    fn each_bench_opens_its_menu() {
        assert_eq!(menu_kind(Bench::CreateObject), CraftingKind::Construct);
        assert_eq!(menu_kind(Bench::SmithingWeapon), CraftingKind::Smithing);
        assert_eq!(menu_kind(Bench::SmithingArmor), CraftingKind::Smithing);
        assert_eq!(menu_kind(Bench::Alchemy), CraftingKind::Alchemy);
        assert_eq!(menu_kind(Bench::Enchanting), CraftingKind::Enchanting);
    }

    #[test]
    fn every_menu_text_has_its_setting() {
        let mut t = MenuTexts::default();
        assert_eq!(t.slots().len(), SETTINGS.len() + 1 + MORE_SETTINGS.len());
    }
}
