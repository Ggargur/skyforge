//! What a favourite does: the favourites menu's list, and equipping or
//! using one from that menu or by its hotkey. The marks and hotkeys
//! themselves are the runtime's ([`sky_runtime::favorites`]).
//!
//! # What may be marked
//!
//! Spells, powers, shouts, and the player's weapons, apparel, ammunition,
//! potions, poisons, food, scrolls and torches. The original marks no
//! books, keys, soul gems or miscellaneous items (the SKSE plugin
//! "Favorite Misc Items" exists to allow it). TODO(unverified):
//! ingredients are left out too.
//!
//! # Equipping
//!
//! The menu's left button is the right hand and its right button the
//! left, as in the other item menus; what that hand holds already is put
//! away. A hotkey puts away what is held in any hand and otherwise equips
//! to the right. A power or shout in the voice slot is taken out. Potions
//! and food are drunk or eaten, poisons go on the weapon.
//! TODO(unverified): the hand a hotkey picks, that a second weapon of a
//! kind does not go to the left hand by pressing again, and that a second
//! press takes a shout out or empties the hand of a spell (player reports
//! say it puts the spell in the other hand too).

use std::cmp::Ordering;

use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_runtime::magic::{HAND_LEFT, HAND_RIGHT};
use sky_ui::{EquipMark, FavoriteEntry};
use sky_world::World;
use sky_world::actors::{ActorRecords, Form};
use sky_world::items::{ItemSound, ItemType};

use crate::crafting::MadeRecords;
use crate::item_menus::{ItemsContext, ItemsView};
use crate::items::improved;
use crate::magic_menu;
use crate::names::Names;

/// Whether an item of this type may be marked.
pub fn favoritable(kind: ItemType) -> bool {
    matches!(
        kind,
        ItemType::Weapon
            | ItemType::Armor
            | ItemType::Ammo
            | ItemType::Potion
            | ItemType::Poison
            | ItemType::Food
            | ItemType::Scroll
            | ItemType::Light
    )
}

/// Whether the player may mark `form` now: an item of a markable type it
/// carries, or a spell, power or shout it has.
pub fn may_favorite(view: &mut ItemsView, cx: &mut ItemsContext<'_>, form: GlobalFormId) -> bool {
    let me = cx.rt.player();
    if cx.rt.item_count(me, form) > 0 {
        return view
            .catalog
            .get(cx.world, cx.names, form)
            .is_some_and(|i| favoritable(i.info.kind));
    }
    cx.rt.actor_spells(me).contains(&form) || cx.rt.actor_shouts(me).contains(&form)
}

fn two_handed(world: &World<'_>, rt: &Runtime, form: GlobalFormId) -> bool {
    let db = MadeRecords::new(world, rt, rt.player());
    matches!(db.form(form), Some(Form::Weapon(w)) if w.two_handed())
}

pub(crate) fn item_mark(
    world: &World<'_>,
    rt: &Runtime,
    form: GlobalFormId,
    kind: ItemType,
) -> EquipMark {
    // A scroll is held as a spell is.
    if kind == ItemType::Scroll {
        return magic_menu::mark(rt, form);
    }
    let inv = rt.inventory(rt.player());
    if !inv.equipped.contains(&form) {
        return EquipMark::None;
    }
    if kind == ItemType::Light {
        return EquipMark::Left;
    }
    if kind != ItemType::Weapon {
        return EquipMark::Voice;
    }
    if two_handed(world, rt, form) {
        return EquipMark::Both;
    }
    match (
        inv.hands[HAND_LEFT] == Some(form),
        inv.hands[HAND_RIGHT] == Some(form),
    ) {
        (true, true) => EquipMark::Both,
        (true, false) => EquipMark::Left,
        _ => EquipMark::Right,
    }
}

/// What the favourites menu lists, by name: the favourites the player
/// still carries or knows.
pub fn entries(
    view: &mut ItemsView,
    world: &World<'_>,
    names: Option<&Names>,
    rt: &mut Runtime,
) -> Vec<FavoriteEntry> {
    let me = rt.player();
    let favorites = rt.favorites();
    if favorites.is_empty() {
        return Vec::new();
    }
    let spells = rt.actor_spells(me);
    let shouts = rt.actor_shouts(me);
    let inv = rt.inventory(me);
    let name = |form| names.and_then(|n| n.full(world, form)).unwrap_or_default();
    let mut out = Vec::new();
    for f in favorites {
        let (text, mark) = if let Some(&count) = inv.items.get(&f.form) {
            let Some(item) = view.catalog.get(world, names, f.form) else {
                continue;
            };
            let mut text = match inv.tempered.get(&f.form) {
                Some(&q) => {
                    let record = view.catalog.record_of(f.form);
                    let texts = view.catalog.crafting_texts(world, names);
                    improved(world, texts, record, &item, q).name
                }
                None => item.name.clone(),
            };
            if count > 1 {
                text = format!("{text} ({count})");
            }
            (text, item_mark(world, rt, f.form, item.info.kind))
        } else if spells.contains(&f.form) || shouts.contains(&f.form) {
            (name(f.form), magic_menu::mark(rt, f.form))
        } else {
            continue;
        };
        out.push(FavoriteEntry {
            id: f.form.0,
            name: text,
            mark,
            hotkey: f.hotkey,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    out
}

/// Equips or uses the favourite `form`: from the menu with the button for
/// a hand (`left`), by its hotkey without one. False when it cannot be.
pub fn activate(
    view: &mut ItemsView,
    cx: &mut ItemsContext<'_>,
    form: GlobalFormId,
    hand: Option<bool>,
) -> bool {
    let me = cx.rt.player();
    if cx.rt.item_count(me, form) > 0 {
        return activate_item(view, cx, form, hand);
    }
    // A power or shout in the voice slot comes out of it.
    if cx.rt.equipped_shout(me) == Some(form) {
        return cx.rt.unequip_shout(me, form);
    }
    if hand.is_none() {
        let held = [HAND_LEFT, HAND_RIGHT].map(|h| cx.rt.equipped_spell(me, h) == Some(form));
        if held.contains(&true) {
            for (h, held) in [HAND_LEFT, HAND_RIGHT].into_iter().zip(held) {
                if held {
                    cx.rt.equip_spell(me, h, None);
                }
            }
            return true;
        }
    }
    magic_menu::choose(cx.rt, cx.world, form.0, hand == Some(true)).is_ok()
}

/// Puts on, takes off or uses the player's item `form`, and what that
/// sounds like: put on, as it is picked up; taken off, as it is put down.
// TODO(unverified): no public source says which sounds the original plays
// for equipping and taking off.
pub(crate) fn activate_item(
    view: &mut ItemsView,
    cx: &mut ItemsContext<'_>,
    form: GlobalFormId,
    hand: Option<bool>,
) -> bool {
    let worn = |rt: &sky_runtime::Runtime| {
        let inv = rt.inventory(rt.player());
        let held = inv.hands.iter().filter(|h| **h == Some(form)).count();
        usize::from(inv.equipped.contains(&form)) + held
    };
    let before = worn(cx.rt);
    let done = wield(view, cx, form, hand);
    match worn(cx.rt).cmp(&before) {
        Ordering::Greater => view.heard(form, ItemSound::PickUp),
        Ordering::Less => view.heard(form, ItemSound::PutDown),
        Ordering::Equal => {}
    }
    done
}

fn wield(
    view: &mut ItemsView,
    cx: &mut ItemsContext<'_>,
    form: GlobalFormId,
    hand: Option<bool>,
) -> bool {
    let me = cx.rt.player();
    let Some(item) = view.catalog.get(cx.world, cx.names, form) else {
        return false;
    };
    let kind = item.info.kind;
    if kind != ItemType::Weapon {
        // Apparel and ammunition are taken off or put on, the rest used.
        view.use_item(cx, form);
        return true;
    }
    let inv = cx.rt.inventory(me);
    let equipped = inv.equipped.contains(&form);
    let one_handed = !two_handed(cx.world, cx.rt, form);
    match hand {
        Some(left) if one_handed => {
            let (at, other) = if left {
                (HAND_LEFT, HAND_RIGHT)
            } else {
                (HAND_RIGHT, HAND_LEFT)
            };
            // An older inventory's weapon in no hand is the right's.
            let here = inv.hands[at] == Some(form)
                || (!left && equipped && inv.hands[other] != Some(form));
            if here {
                if inv.hands[other] == Some(form) {
                    cx.rt.set_hand(me, at, None);
                } else {
                    crate::inventory::unequip(cx.rt, me, form);
                }
                return true;
            }
        }
        _ if equipped => {
            crate::inventory::unequip(cx.rt, me, form);
            return true;
        }
        _ => {}
    }
    let db = MadeRecords::new(cx.world, cx.rt, me);
    let done = if hand == Some(true) && one_handed {
        crate::inventory::equip_left(&db, cx.rt, me, form)
    } else {
        crate::inventory::equip(&db, cx.rt, me, form)
    };
    done.is_ok()
}
