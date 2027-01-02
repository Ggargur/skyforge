//! Items between the runtime ([`sky_runtime::items`]) and the menus
//! (`sky_ui`'s inventory and container menus): what the menus list, the
//! player's figures in their bottom bar, carry weight, what the HUD says
//! of an item, and taking with theft.
//!
//! # Carry weight (UESP "Skyrim:Carry Weight")
//!
//! What the player carries weighs the sum of its items' weights; it may
//! carry its `CarryWeight` actor value ([`DEFAULT_CARRY_WEIGHT`] when the
//! runtime has none). Past that it is over-encumbered: it cannot run or
//! sprint, only walk ([`Encumbrance`]), and the HUD says so once
//! ([`OVER_ENCUMBERED`]).
//!
//! # Lists
//!
//! Gold is not listed on the player's side (the bottom bar shows it); a
//! container's gold is. Items are listed by name.
//!
//! TODO(unverified): the HUD's "added" and "removed" lines are written
//! as "Iron Sword added" and "Iron Arrow (12) added", not read from the
//! game settings that hold them (`sAddItemtoInventory`,
//! `sRemoveItemfromInventory`); books' cards show no description yet.
//!
//! The card's fields are the ones `interface/inventorymenu.swf` reads (its
//! compiled ActionScript; docs/clean-room.md, "The interface movies").

use std::collections::HashMap;
use std::sync::Arc;

use sky_loadorder::GlobalFormId;
use sky_records::magic::MGEF_HIDE_IN_UI;
use sky_runtime::Runtime;
use sky_runtime::inventory::Inventory;
use sky_ui::{EquipMark, ItemCard, ItemKind, MenuItem, PlayerInfo};
use sky_world::World;
use sky_world::items::{ItemInfo, ItemType};

use crate::magic_menu::{describe, fill_description};
use crate::names::Names;

/// What the player may carry without a `CarryWeight` actor value.
pub const DEFAULT_CARRY_WEIGHT: f32 = 300.0;

/// What the HUD says when the player becomes over-encumbered
/// (`sOverEncumbered` in the vanilla game settings).
/// TODO(unverified): read from the game setting.
pub const OVER_ENCUMBERED: &str = "You are carrying too much to be able to run.";

/// The gold form (`Gold001`, `Skyrim.esm`), as the runtime has it.
pub fn gold_of(rt: &Runtime) -> GlobalFormId {
    GlobalFormId::new(rt.player().plugin_index(), sky_runtime::crime::GOLD)
}

/// An item with its name.
#[derive(Debug, Clone, PartialEq)]
pub struct CatalogItem {
    pub info: ItemInfo,
    pub name: String,
}

/// Items' records and names, read once each: what a menu or a pickup
/// looks up again and again.
#[derive(Debug, Default)]
pub struct ItemCatalog {
    items: HashMap<GlobalFormId, Option<Arc<CatalogItem>>>,
    /// The crafting revision the made forms were read at.
    made_revision: Option<u64>,
    texts: Option<crate::crafting::CraftTexts>,
    /// What each item made at play was made from.
    made_from: HashMap<GlobalFormId, GlobalFormId>,
}

impl ItemCatalog {
    /// The item `id` is (None when it is no item); its name from `names`
    /// (the editor id without them).
    pub fn get(
        &mut self,
        world: &World<'_>,
        names: Option<&Names>,
        id: GlobalFormId,
    ) -> Option<Arc<CatalogItem>> {
        self.items
            .entry(id)
            .or_insert_with(|| {
                let info = world.item_info(id)?;
                let name = names
                    .and_then(|n| n.full(world, id))
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| info.edid.clone());
                Some(Arc::new(CatalogItem { info, name }))
            })
            .clone()
    }

    /// The record of `id`: an item made at play's base, else itself (as
    /// of the last [`ItemCatalog::sync_made`]).
    pub(crate) fn record_of(&self, id: GlobalFormId) -> GlobalFormId {
        self.made_from.get(&id).copied().unwrap_or(id)
    }

    /// The crafting texts (read once).
    pub fn crafting_texts(
        &mut self,
        world: &World<'_>,
        names: Option<&Names>,
    ) -> &crate::crafting::CraftTexts {
        self.texts
            .get_or_insert_with(|| crate::crafting::CraftTexts::read(world, names))
    }

    /// Reads again the potions and items made at play when crafting
    /// made or loaded any ([`crate::crafting::made_names`]).
    pub fn sync_made(&mut self, world: &World<'_>, names: Option<&Names>, rt: &Runtime) {
        let rev = rt.crafting_revision();
        if self.made_revision == Some(rev) {
            return;
        }
        self.made_revision = Some(rev);
        let texts = self.crafting_texts(world, names).clone();
        let made = sky_runtime::CREATED_PLUGIN;
        self.items.retain(|id, _| id.plugin_index() != made);
        self.made_from = rt.created_items().iter().map(|i| (i.id, i.base)).collect();
        for (id, name) in crate::crafting::made_names(rt, world, names, &texts) {
            if let Some(info) = rt.item_info(id) {
                self.items
                    .insert(id, Some(Arc::new(CatalogItem { info, name })));
            }
        }
    }
}

/// `item` improved to quality `q` (0 none): its name with the quality's
/// ("Iron Sword (Fine)") and its damage or armor rating with the bonus
/// ([`crate::crafting::MadeRecords`]); for a soul gem, `q` is the soul
/// trapped in it ("Grand Soul Gem (Petty)").
pub(crate) fn improved(
    world: &World<'_>,
    texts: &crate::crafting::CraftTexts,
    form: GlobalFormId,
    item: &CatalogItem,
    q: u16,
) -> CatalogItem {
    use sky_runtime::smithing::{BODY_SLOT, temper_bonus};
    use sky_world::actors::{ActorRecords, Form};
    let mut out = item.clone();
    let weapon = item.info.kind == ItemType::Weapon;
    let level = match item.info.kind {
        ItemType::Weapon | ItemType::Armor => texts.quality(q, weapon),
        ItemType::SoulGem => texts.soul(q),
        _ => None,
    };
    let Some(quality) = level else {
        return out;
    };
    out.name = format!("{} ({quality})", item.name);
    if matches!(item.info.kind, ItemType::Weapon | ItemType::Armor) {
        let v = item.info.value as f32 * sky_runtime::smithing::temper_value_mult(q);
        out.info.value = v.round() as i32;
    }
    if weapon {
        out.info.damage = item
            .info
            .damage
            .map(|d| (d + temper_bonus(q, false)).round());
    } else if item.info.kind == ItemType::Armor {
        let body = matches!(world.form(form), Some(Form::Armor(a)) if a.slots & BODY_SLOT != 0);
        out.info.armor = item.info.armor.map(|a| a + temper_bonus(q, body).ceil());
    }
    out
}

/// The menus' kind of an item.
pub fn ui_kind(t: ItemType) -> ItemKind {
    match t {
        ItemType::Weapon => ItemKind::Weapon,
        ItemType::Armor => ItemKind::Apparel,
        ItemType::Ammo => ItemKind::Ammo,
        ItemType::Potion => ItemKind::Potion,
        ItemType::Poison => ItemKind::Poison,
        ItemType::Food => ItemKind::Food,
        ItemType::Ingredient => ItemKind::Ingredient,
        ItemType::Book => ItemKind::Book,
        ItemType::Scroll => ItemKind::Scroll,
        ItemType::Key => ItemKind::Key,
        ItemType::Misc => ItemKind::Misc,
        ItemType::SoulGem => ItemKind::SoulGem,
        ItemType::Light => ItemKind::Light,
    }
}

/// The skill apparel of `armor_type` trains, as the item card names it.
/// TODO(unverified): the names are not read from the skills' records.
pub(crate) fn armor_skill(armor_type: Option<u32>) -> &'static str {
    match armor_type {
        Some(0) => "Light Armor",
        Some(1) => "Heavy Armor",
        _ => "",
    }
}

/// The plain mark of a thing worn; the player's weapons get their hand's
/// ([`crate::favorites::item_mark`]).
pub(crate) fn mark_worn(worn: bool) -> EquipMark {
    if worn {
        EquipMark::Voice
    } else {
        EquipMark::None
    }
}

/// The menu's line of `count` of `form`, carried by the player or held
/// by the container.
fn menu_item(
    form: GlobalFormId,
    item: &CatalogItem,
    count: u32,
    inv: &Inventory,
    in_container: bool,
    stealing: bool,
    favorite: bool,
) -> MenuItem {
    let i = &item.info;
    MenuItem {
        id: form.0,
        name: item.name.clone(),
        count,
        kind: ui_kind(i.kind),
        equipped: mark_worn(!in_container && inv.equipped.contains(&form)),
        favorite,
        stealing: in_container && stealing,
        in_container,
        card: ItemCard {
            value: i.value,
            weight: i.weight,
            damage: i.damage,
            armor: i.armor,
            skill: armor_skill(i.armor_type).to_string(),
            ..ItemCard::default()
        },
    }
}

/// What a menu lists of an inventory: playable items by name, the
/// player's gold left out; `stealing` marks a container's items as the
/// owner's, `favorites` the player's favourites.
#[allow(clippy::too_many_arguments)]
pub fn menu_items(
    catalog: &mut ItemCatalog,
    world: &World<'_>,
    names: Option<&Names>,
    inv: &Inventory,
    in_container: bool,
    stealing: bool,
    gold: GlobalFormId,
    favorites: &std::collections::BTreeSet<GlobalFormId>,
) -> Vec<MenuItem> {
    let mut out: Vec<MenuItem> = inv
        .items
        .iter()
        .filter(|&(&f, _)| in_container || f != gold)
        .filter_map(|(&f, &n)| {
            let mut item = catalog.get(world, names, f)?;
            if let Some(&q) = inv.tempered.get(&f) {
                let record = catalog.record_of(f);
                let texts = catalog.crafting_texts(world, names);
                item = Arc::new(improved(world, texts, record, &item, q));
            }
            item.info.playable.then(|| {
                menu_item(
                    f,
                    &item,
                    n,
                    inv,
                    in_container,
                    stealing,
                    favorites.contains(&f),
                )
            })
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    out
}

/// An ingredient's effects in order, up to the four the card shows: the
/// name and form of those the player knows, an empty name for the rest.
pub(crate) fn ingredient_effects(
    rt: &Runtime,
    world: &World<'_>,
    names: Option<&Names>,
    ingredient: GlobalFormId,
) -> Vec<(String, Option<GlobalFormId>)> {
    let Some(ingr) = rt.ingredient(ingredient) else {
        return Vec::new();
    };
    let known = rt.known_effects(ingredient);
    (ingr.effects.iter().enumerate().take(4))
        .map(|(i, e)| {
            if known & (1 << i) == 0 {
                return (String::new(), None);
            }
            let name = names.and_then(|n| n.full(world, e.effect));
            (name.unwrap_or_default(), Some(e.effect))
        })
        .collect()
}

/// Puts on each card what its item does: a potion's, food's and poison's
/// effects, an ingredient's known ones, an enchantment with a weapon's
/// charge left, the poison on the weapon in hand. `other` holds the items
/// of the menu's other side.
///
/// TODO(unverified): a scroll's card; it has the movie's book layout, so
/// its effects go where a book's description does. A potion's card has
/// room for a skill's name too, left empty. With a weapon in each hand
/// both show the poison (the runtime keeps one per actor).
pub(crate) fn describe_items(
    catalog: &mut ItemCatalog,
    rt: &Runtime,
    world: &World<'_>,
    names: Option<&Names>,
    other: Option<GlobalFormId>,
    items: &mut [MenuItem],
) {
    let me = rt.player();
    let poisoned = rt.poison_of(me).is_some();
    // An item's own description overrides what its magic says (Creation Kit
    // wiki, "Weapons", "Armor", "Magic Effect"), its base's on one enchanted
    // at play (UESP, "Skyrim:Silver", "Bugs").
    let text = |item: GlobalFormId, magic: Option<GlobalFormId>| {
        let own = names.and_then(|n| n.description(world, rt.base_item(item)));
        own.map(|t| fill_description(&rt.expand_text(&t), 0.0, 0, 0))
            .filter(|t| !t.is_empty())
            .or_else(|| Some(describe(rt, world, names, &rt.magic_item(magic?)?.effects)))
            .unwrap_or_default()
    };
    for item in items {
        let form = GlobalFormId(item.id);
        match item.kind {
            ItemKind::Ingredient => {
                item.card.ingredient_effects = ingredient_effects(rt, world, names, form)
                    .into_iter()
                    .map(|(name, _)| name)
                    .collect();
            }
            ItemKind::Potion | ItemKind::Poison | ItemKind::Food => {
                item.card.effects = text(form, Some(form));
            }
            ItemKind::Scroll => item.card.description = text(form, Some(form)),
            ItemKind::Weapon | ItemKind::Apparel | ItemKind::Ammo => {
                let weapon = item.kind == ItemKind::Weapon;
                item.card.poisoned =
                    weapon && item.equipped != EquipMark::None && !item.in_container && poisoned;
                let Some(info) = catalog.get(world, names, form) else {
                    continue;
                };
                let enchantment = info.info.enchantment;
                item.card.effects = text(form, enchantment);
                // No meter when every effect is hidden (the wiki's "Magic
                // Effect").
                let magic = enchantment.and_then(|e| rt.magic_item(e));
                let hidden = magic
                    .is_none_or(|m| (m.effects.iter()).all(|e| e.def.flags & MGEF_HIDE_IN_UI != 0));
                if weapon && !hidden && info.info.charge > 0 {
                    let holder = other.filter(|_| item.in_container).unwrap_or(me);
                    let full = f32::from(info.info.charge);
                    item.card.charge = Some(100.0 * rt.weapon_charge(holder, form, full) / full);
                }
            }
            _ => {}
        }
    }
}

/// What the items of `inv` weigh.
fn items_weight(
    catalog: &mut ItemCatalog,
    world: &World<'_>,
    names: Option<&Names>,
    inv: &Inventory,
) -> f32 {
    inv.items
        .iter()
        .filter_map(|(&f, &n)| {
            let weighed = inv.unbound(f, n) as f32;
            Some(catalog.get(world, names, f)?.info.weight * weighed)
        })
        .sum()
}

/// What `actor` carries weighs: its items, each armor piece it wears
/// after its perks on that ("Mod Armor Weight": Conditioning, Unhindered,
/// the Steed Stone, which "makes worn armor weigh nothing", UESP
/// "Skyrim:The Steed Stone").
pub fn carried_weight(
    catalog: &mut ItemCatalog,
    world: &World<'_>,
    names: Option<&Names>,
    rt: &Runtime,
    actor: GlobalFormId,
) -> f32 {
    use sky_records::perk::entry_point::MOD_ARMOR_WEIGHT;
    let inv = rt.inventory(actor);
    let mut weight = items_weight(catalog, world, names, &inv);
    for &f in &inv.equipped {
        let Some(i) = catalog.get(world, names, f) else {
            continue;
        };
        if i.info.kind == ItemType::Armor {
            let worn = i.info.weight;
            let form = Some(catalog.record_of(f));
            weight += rt.perk_value(actor, MOD_ARMOR_WEIGHT, worn, [form, None]) - worn;
        }
    }
    weight.max(0.0)
}

/// What the player may carry (see the module docs).
pub fn max_carry_weight(rt: &Runtime) -> f32 {
    rt.actor_value(rt.player(), "CarryWeight")
        .filter(|w| w.is_finite() && *w > 0.0)
        .unwrap_or(DEFAULT_CARRY_WEIGHT)
}

/// The bottom bar's figures.
pub fn player_info(
    catalog: &mut ItemCatalog,
    world: &World<'_>,
    names: Option<&Names>,
    rt: &Runtime,
) -> PlayerInfo {
    let me = rt.player();
    let inv = rt.inventory(me);
    let av = |n: &str| {
        (
            rt.actor_value(me, n).unwrap_or(100.0),
            rt.actor_value_max(me, n).unwrap_or(100.0),
        )
    };
    let mut armor = 0.0;
    let mut damage: f32 = 0.0;
    for &f in &inv.equipped {
        if let Some(mut i) = catalog.get(world, names, f) {
            if let Some(&q) = inv.tempered.get(&f) {
                let record = catalog.record_of(f);
                let texts = catalog.crafting_texts(world, names);
                i = Arc::new(improved(world, texts, record, &i, q));
            }
            armor += i.info.armor.unwrap_or(0.0);
            if i.info.kind == ItemType::Weapon {
                damage = damage.max(i.info.damage.unwrap_or(0.0));
            }
        }
    }
    PlayerInfo {
        encumbrance: carried_weight(catalog, world, names, rt, me),
        max_encumbrance: max_carry_weight(rt),
        gold: inv.items.get(&gold_of(rt)).copied().unwrap_or(0),
        armor: armor + crate::combat::damage_resist(rt, me),
        damage,
        health: av("Health"),
        magicka: av("Magicka"),
        stamina: av("Stamina"),
    }
}

/// The HUD's line for `count` of an item named `name` added or removed.
pub fn note_text(name: &str, count: u32, added: bool) -> String {
    let what = if added { "added" } else { "removed" };
    if count > 1 {
        format!("{name} ({count}) {what}")
    } else {
        format!("{name} {what}")
    }
}

/// Whether the player carries too much, with the HUD's line once when
/// that starts.
#[derive(Debug, Default)]
pub struct Encumbrance {
    over: bool,
}

impl Encumbrance {
    /// The player carries `weight` of `max`: whether it is
    /// over-encumbered, and the line to show when it just became so.
    pub fn update(&mut self, weight: f32, max: f32) -> (bool, Option<&'static str>) {
        let over = weight > max;
        let said = (over && !self.over).then_some(OVER_ENCUMBERED);
        self.over = over;
        (over, said)
    }

    pub fn is_over(&self) -> bool {
        self.over
    }
}

/// What taking from a container came to.
#[derive(Debug, Clone, PartialEq)]
pub struct Taken {
    pub form: GlobalFormId,
    pub count: u32,
    /// Whom it was stolen from, when it was stealing.
    pub owner: Option<GlobalFormId>,
}

/// The player takes up to `count` of `form` from `container` (a chest or
/// a body); stolen when someone else owns the container (and it is no
/// body).
pub fn take_from(
    rt: &mut Runtime,
    container: GlobalFormId,
    form: GlobalFormId,
    count: u32,
) -> Taken {
    let me = rt.player();
    let owner = if rt.is_dead(container) {
        None
    } else {
        rt.stolen_from(container, me)
    };
    let count = match owner {
        Some(_) => rt.transfer_stolen(container, me, form, count),
        None => rt.transfer(container, me, form, count),
    };
    Taken { form, count, owner }
}

/// The value of `count` of an item (for the theft's bounty).
pub fn value_of(item: Option<&CatalogItem>, count: u32) -> f32 {
    item.map_or(0.0, |i| i.info.value.max(0) as f32 * count as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_say_the_count_past_one() {
        assert_eq!(note_text("Iron Sword", 1, true), "Iron Sword added");
        assert_eq!(note_text("Iron Arrow", 12, true), "Iron Arrow (12) added");
        assert_eq!(note_text("Gold", 5, false), "Gold (5) removed");
    }

    #[test]
    fn over_encumbered_is_said_once_when_it_starts() {
        let mut e = Encumbrance::default();
        assert_eq!(e.update(100.0, 300.0), (false, None));
        assert_eq!(e.update(300.0, 300.0), (false, None), "at the limit");
        assert_eq!(e.update(301.0, 300.0), (true, Some(OVER_ENCUMBERED)));
        assert_eq!(e.update(350.0, 300.0), (true, None));
        assert!(e.is_over());
        assert_eq!(e.update(10.0, 300.0), (false, None));
        assert_eq!(e.update(400.0, 300.0), (true, Some(OVER_ENCUMBERED)));
    }

    #[test]
    fn menus_list_playable_items_by_name_and_weigh_them() {
        use sky_world::item_fixture::*;
        let world = items_world().expect("world");
        let mut cat = ItemCatalog::default();
        let mut inv = Inventory::default();
        for (f, n) in [(SWORD, 1), (POTION, 3), (CLAW, 1), (COIN, 40), (ARROW, 12)] {
            inv.items.insert(iid(f), n);
        }
        inv.equipped.insert(iid(SWORD));
        let none = Default::default();
        let mine = menu_items(&mut cat, &world, None, &inv, false, false, iid(COIN), &none);
        let names: Vec<&str> = mine.iter().map(|m| m.name.as_str()).collect();
        // Editor ids without string tables; the claw is not playable and
        // the gold is in the bar.
        assert_eq!(names, ["IronArrow", "IronSword", "Potion"]);
        let sword = &mine[1];
        assert!(sword.equipped != EquipMark::None && !sword.in_container);
        assert_eq!(sword.kind, ItemKind::Weapon);
        assert_eq!(sword.card.damage, Some(7.0));
        assert_eq!(sword.id, iid(SWORD).0);
        let theirs = menu_items(&mut cat, &world, None, &inv, true, true, iid(COIN), &none);
        assert_eq!(theirs.len(), 4, "a container's gold is listed");
        assert!(
            theirs
                .iter()
                .all(|m| m.in_container && m.stealing && m.equipped == EquipMark::None)
        );
        // 9 + 3 * 0.5 + 9 (the claw weighs too) + 0 + 0.
        let w = items_weight(&mut cat, &world, None, &inv);
        assert!((w - 19.5).abs() < 1e-4, "{w}");
        assert_eq!(ui_kind(ItemType::Armor), ItemKind::Apparel);
    }
}
