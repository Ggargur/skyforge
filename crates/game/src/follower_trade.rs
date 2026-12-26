//! Trading with a follower (`Actor.OpenInventory` on a teammate): the
//! rules of the container menu on it, and what it wears after.
//!
//! - Nothing of a teammate's is theft.
//! - Its starting armor, the default outfit's, stays with it, and it is
//!   not given a second of a piece of it (`sTeammateCantTakeOutfit`,
//!   `sTeammateCantGiveOutfit`). TODO(unverified): that the original
//!   counts as these exactly the outfit's forms.
//! - It is not given what would take it over its `CarryWeight`
//!   (`sTeammateOverencumbered` after its name). TODO(unverified): over,
//!   not at; the whole stack is refused. The value starts at its race's
//!   starting carry weight.
//! - The menu is the container menu in its `bNPCMode` ("Give", no "Take
//!   All"; [`sky_ui::item_menu`]). TODO(unverified): that the original
//!   uses that mode for a teammate.
//! - A script's outfit ([`sky_runtime::outfits`]) is its starting armor
//!   from then on, and is worn before anything else it carries.
//! - Traded once, it wears the best of what it carries: the armor, melee
//!   weapon, bow and arrows the port picks for an NPC from its record
//!   ([`sky_world::actors`], [`sky_world::actor_stats`]), asked of what it
//!   carries now. A script's `EquipItem` does not change that pick.

use std::collections::BTreeSet;

use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_world::World;
use sky_world::actor_stats::{pick_left_weapon, pick_ranged, pick_weapon};
use sky_world::actors::{ActorRecords, Form, NpcInfo};

use crate::combat::Gear;
use crate::crafting::MadeRecords;
use crate::inventory::gear_of;
use crate::items::{DEFAULT_CARRY_WEIGHT, ItemCatalog, carried_weight};
use crate::names::Names;

/// Why the menu did not give or take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    TakeOutfit,
    GiveOutfit,
    Overencumbered,
}

fn outfit(world: &World<'_>, rt: &Runtime, actor: GlobalFormId) -> Vec<GlobalFormId> {
    if let Some(pieces) = rt.outfit_pieces(actor) {
        return pieces.into_iter().map(|(f, _)| f).collect();
    }
    rt.base_of(actor)
        .map_or_else(Vec::new, |base| world.npc_outfit(base, actor))
}

fn is_armor(world: &World<'_>, form: GlobalFormId) -> bool {
    matches!(ActorRecords::form(world, form), Some(Form::Armor(_)))
}

/// Why `actor` does not hand `form` over.
pub fn refuses_take(
    world: &World<'_>,
    rt: &Runtime,
    actor: GlobalFormId,
    form: GlobalFormId,
) -> Option<Refusal> {
    (is_armor(world, form) && outfit(world, rt, actor).contains(&form))
        .then_some(Refusal::TakeOutfit)
}

/// Why `actor` does not accept `count` of the player's `form`.
pub fn refuses_give(
    world: &World<'_>,
    names: Option<&Names>,
    catalog: &mut ItemCatalog,
    rt: &Runtime,
    actor: GlobalFormId,
    (form, count): (GlobalFormId, u32),
) -> Option<Refusal> {
    // One the player enchanted is still a piece of it.
    let record = rt.base_item(form);
    if is_armor(world, record) && outfit(world, rt, actor).contains(&record) {
        return Some(Refusal::GiveOutfit);
    }
    let weight = catalog
        .get(world, names, form)
        .map_or(0.0, |i| i.info.weight);
    let carried = carried_weight(catalog, world, names, &rt.inventory(actor));
    // A save from before the race's was read has none: the player's.
    let max = rt
        .actor_value(actor, "carryweight")
        .filter(|w| *w > 0.0)
        .unwrap_or(DEFAULT_CARRY_WEIGHT);
    // Weightless things are always taken.
    (weight > 0.0 && carried + weight * count as f32 > max).then_some(Refusal::Overencumbered)
}

/// What `actor` wears and holds of what it carries. `dual`: whether it
/// holds a second weapon in its left hand.
pub fn best_gear(world: &World<'_>, rt: &Runtime, actor: GlobalFormId, dual: bool) -> Gear {
    best_gear_with(world, rt, actor, dual, &[])
}

/// [`best_gear`] as if `actor` still carried one of each of `also`.
pub(crate) fn best_gear_with(
    world: &World<'_>,
    rt: &Runtime,
    actor: GlobalFormId,
    dual: bool,
    also: &[GlobalFormId],
) -> Gear {
    let made = MadeRecords::new(world, rt, actor);
    let mut inv = rt.inventory(actor);
    for &form in also {
        inv.items.entry(form).or_insert(1);
    }
    // What its record gives that is not playable, which is never moved into
    // its inventory, stays on it.
    let pieces = rt.outfit_pieces(actor);
    if let Some(base) = rt.base_of(actor) {
        let record = match &pieces {
            Some(p) => [world.npc_carried(base, actor), p.clone()].concat(),
            None => world.npc_items(base, actor),
        };
        for (f, n) in record {
            if rt.item_info(f).is_some_and(|i| !i.playable) {
                inv.items.entry(f).or_insert(n);
            }
        }
    }
    let stock = NpcInfo {
        inventory: inv
            .items
            .iter()
            .map(|(&f, &n)| (f, i32::try_from(n).unwrap_or(i32::MAX)))
            .collect(),
        ..NpcInfo::default()
    };
    let mut armors: Vec<_> = inv
        .items
        .keys()
        .filter_map(|&f| match made.form(f) {
            Some(Form::Armor(a)) => Some((f, a)),
            _ => None,
        })
        .collect();
    // A script's outfit is worn before anything better it carries, until
    // the player trades with it again.
    let first: Vec<_> = pieces
        .filter(|_| !rt.is_dressed(actor))
        .map_or_else(Vec::new, |p| p.into_iter().map(|(f, _)| f).collect());
    armors.sort_by_key(|(f, a)| std::cmp::Reverse((first.contains(f), a.rating, a.value)));
    let mut slots = 0;
    inv.equipped.clear();
    for (form, a) in &armors {
        if a.slots & slots == 0 {
            slots |= a.slots;
            inv.equipped.insert(*form);
        }
    }
    let mut gear = gear_of(&made, &inv);
    gear.weapon = pick_weapon(&made, &stock, u64::from(actor.local_id()));
    gear.left = gear
        .weapon
        .as_ref()
        .filter(|_| dual)
        .and_then(|w| pick_left_weapon(&made, &stock, u64::from(actor.local_id()), w));
    (gear.ranged, gear.ammo) = pick_ranged(&made, &stock, u64::from(actor.local_id())).unzip();
    gear
}

/// The records of the armor in `gear`: of what was made at play, what it
/// was made from.
pub fn armor_records(rt: &Runtime, gear: &Gear) -> Vec<GlobalFormId> {
    let forms = gear.armor.iter().filter_map(|a| a.form);
    forms.map(|f| rt.base_item(f)).collect()
}

/// Marks what `actor` wears as worn in its inventory.
pub fn wear(world: &World<'_>, rt: &mut Runtime, actor: GlobalFormId) {
    let gear = best_gear(world, rt, actor, false);
    let held = gear.weapon.as_ref().or(gear.ranged.as_ref());
    let worn: BTreeSet<GlobalFormId> = gear
        .armor
        .iter()
        .filter_map(|a| a.form)
        .chain(held.map(|w| w.form))
        .chain(gear.ammo.as_ref().map(|a| a.form))
        .collect();
    let now = rt.inventory(actor).equipped;
    for &form in now.difference(&worn) {
        rt.set_equipped(actor, form, false);
    }
    for &form in worn.difference(&now) {
        rt.set_equipped(actor, form, true);
    }
}
