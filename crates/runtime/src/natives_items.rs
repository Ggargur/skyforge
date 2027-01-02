//! Natives of inventories and items (`inventory.rs`, `items.rs`).
//!
//! An item argument may be a base item, a leveled item list (rolled, as
//! the original does for `AddItem`), a form list (each of its forms, as
//! the CK wiki says for `AddItem`, `RemoveItem` and `GetItemCount`), or a
//! reference: that very one, which `AddItem` takes from where it lies or
//! is held, `RemoveItem` takes out and `GetItemCount` looks for (the CK
//! wiki's pages of the three).
//!
//! What each hand holds is the inventory's hands, or what the game
//! equipped an NPC with ([`crate::inventory`]).
//!
//! `RemoveAllItems` moves stolen items as anyone's own unless
//! `abKeepOwnership` (CK wiki "RemoveAllItems - ObjectReference"; an
//! item's only ownership here is its stolen mark). Quest
//! objects stay unless `abRemoveQuestItems` ([`crate::quest_objects`]).

use sky_loadorder::GlobalFormId;
use sky_papyrus::{NativeCall, Value};
use sky_records::RecordView;

use crate::inventory::Move;
use crate::natives::{Native, boolean, form_arg, int, this_ref};
use crate::state::State;

type Res = Result<Value, String>;

/// Items of a form list, at most this many.
const MAX_LIST: usize = 1024;

/// Biped slot of a shield (39).
const SHIELD_SLOT: u32 = 39;

fn count_arg(c: &NativeCall<'_>, i: usize) -> u32 {
    u32::try_from(int(c, i, 1)).unwrap_or(0)
}

/// The base items `form` stands for (a form list's forms), with the
/// count each is for.
pub(crate) fn items_of(st: &mut State, form: GlobalFormId) -> Vec<GlobalFormId> {
    if st.form_type(form) == "FormList" {
        let mut v = st.form_list(form).unwrap_or_default();
        v.truncate(MAX_LIST);
        v
    } else {
        vec![form]
    }
}

pub(crate) fn ref_value(st: &mut State, r: Option<GlobalFormId>) -> Value {
    r.map_or(Value::None, |r| st.form_value(r))
}

/// `AddItem(akItemToAdd, aiCount = 1, abSilent = false)`.
fn add_item(st: &mut State, c: &NativeCall<'_>) -> Res {
    let holder = this_ref(st, c)?;
    let Some(form) = form_arg(c, 0) else {
        return Ok(Value::None);
    };
    st.script_add_item(holder, form, count_arg(c, 1), boolean(c, 2, false));
    Ok(Value::None)
}

impl State {
    /// `AddItem`'s rule, the console's `additem` too: `holder` gets
    /// `count` of `form` (a reference goes in itself, a form list gives
    /// each of its forms, a leveled list is rolled), and the player is
    /// told unless `silent`.
    pub(crate) fn script_add_item(
        &mut self,
        holder: GlobalFormId,
        form: GlobalFormId,
        count: u32,
        silent: bool,
    ) {
        self.fill_inventory(holder);
        let player = self.player;
        // A reference: that very reference goes in.
        if self.form_type(form) == "ObjectReference" || self.reference(form).is_some() {
            if let Some(p) = self.move_reference(form, holder)
                && holder == player
                && !silent
            {
                self.note_item(p.form, p.count, true);
            }
            return;
        }
        for item in items_of(self, form) {
            let given = if self.form_type(item) == "LeveledItem" {
                let seed = self.next_random();
                let level = self.player_level();
                self.roll_items(&[(item, count.min(i32::MAX as u32) as i32)], level, seed)
            } else {
                vec![(item, count)]
            };
            for (f, n) in given {
                let added = self.give(holder, f, n, Move::default());
                if holder == player && !silent {
                    self.note_item(f, added, true);
                }
            }
        }
    }
}

/// `RemoveItem(akItemToRemove, aiCount = 1, abSilent = false,
/// akOtherContainer = None)`.
fn remove_item(st: &mut State, c: &NativeCall<'_>) -> Res {
    let holder = this_ref(st, c)?;
    let Some(form) = form_arg(c, 0) else {
        return Ok(Value::None);
    };
    let count = count_arg(c, 1);
    let silent = boolean(c, 2, false);
    let other = form_arg(c, 3).filter(|&o| st.reference(o).is_some());
    st.fill_inventory(holder);
    if let Some(o) = other {
        st.fill_inventory(o);
    }
    let player = st.player;
    if st.form_type(form) == "ObjectReference" || st.reference(form).is_some() {
        if let Some(base) = st.reference(form).and_then(|r| r.base) {
            let moved = remove_reference(st, holder, form, other);
            if !silent && holder == player {
                st.note_item(base, moved, false);
            } else if !silent && other == Some(player) {
                st.note_item(base, moved, true);
            }
        }
        return Ok(Value::None);
    }
    for item in items_of(st, form) {
        let moved = match other {
            Some(o) => st.transfer(holder, o, item, count),
            None => st.remove_item(holder, item, count),
        };
        if !silent {
            if holder == player {
                st.note_item(item, moved, false);
            } else if other == Some(player) {
                st.note_item(item, moved, true);
            }
        }
    }
    Ok(Value::None)
}

/// `RemoveItem` naming the reference `r`: if `holder` has it, it goes to
/// `other`, or is deleted (CK wiki "RemoveItem - ObjectReference"). How
/// many items left `holder`.
/// TODO(unverified): one item, whatever `aiCount` says.
fn remove_reference(
    st: &mut State,
    holder: GlobalFormId,
    r: GlobalFormId,
    other: Option<GlobalFormId>,
) -> u32 {
    if st.inventories.held.get(&r) != Some(&holder) {
        return 0;
    }
    match other {
        Some(o) => st.move_reference(r, o).map_or(0, |p| p.count),
        None => st.take_out(r, false).unwrap_or(0),
    }
}

/// `GetItemCount(akItem)`.
fn get_item_count(st: &mut State, c: &NativeCall<'_>) -> Res {
    let holder = this_ref(st, c)?;
    let Some(form) = form_arg(c, 0) else {
        return Ok(Value::Int(0));
    };
    // A read moves nothing in: it decides no level (see
    // [`sky_world::leveling`]).
    let n = if st.reference(form).is_some() {
        u64::from(st.holds_reference(holder, form))
    } else {
        st.count_in(holder, form)
    };
    Ok(Value::Int(n.min(i32::MAX as u64) as i32))
}

/// `Actor.GetGoldAmount()`: the `Gold001` it carries.
fn get_gold_amount(st: &mut State, c: &NativeCall<'_>) -> Res {
    let holder = this_ref(st, c)?;
    let gold = st.gold_form();
    let n = st.count_in(holder, gold);
    Ok(Value::Int(n.min(i32::MAX as u64) as i32))
}

/// `RemoveAllItems(akTransferTo = None, abKeepOwnership = false,
/// abRemoveQuestItems = false)`.
fn remove_all_items(st: &mut State, c: &NativeCall<'_>) -> Res {
    let holder = this_ref(st, c)?;
    let to = form_arg(c, 0).filter(|&o| st.reference(o).is_some());
    let keep_ownership = boolean(c, 1, false);
    st.fill_inventory(holder);
    if let Some(o) = to {
        st.fill_inventory(o);
    }
    // Quest objects stay unless `abRemoveQuestItems` (CK wiki
    // "RemoveAllItems - ObjectReference").
    let quest_items = boolean(c, 2, false);
    // A bound weapon ends; moved, it would outlast its spell.
    st.sheathe_bound(holder);
    let inv = st.inventory(holder);
    for (&f, &n) in &inv.items {
        let n = if quest_items { n } else { inv.unbound(f, n) };
        match to {
            Some(o) => st.transfer_marked(holder, o, f, n, keep_ownership),
            None => st.remove_item(holder, f, n),
        };
    }
    Ok(Value::None)
}

/// `DropObject(akObject, aiCount = 1)`: the reference dropped.
fn drop_object(st: &mut State, c: &NativeCall<'_>) -> Res {
    let holder = this_ref(st, c)?;
    let Some(form) = form_arg(c, 0) else {
        return Ok(Value::None);
    };
    st.fill_inventory(holder);
    let r = st.drop_item(holder, form, count_arg(c, 1));
    st.made.extend(r);
    Ok(ref_value(st, r))
}

/// `PlaceAtMe(akFormToPlace, aiCount = 1, abForcePersist = false,
/// abInitiallyDisabled = false)`.
fn place_at_me(st: &mut State, c: &NativeCall<'_>) -> Res {
    let at = this_ref(st, c)?;
    let Some(form) = form_arg(c, 0) else {
        return Ok(Value::None);
    };
    let r = st.place_at(form, at, count_arg(c, 1).max(1), boolean(c, 3, false));
    st.made.extend(r);
    Ok(ref_value(st, r))
}

fn this_actor(st: &mut State, c: &NativeCall<'_>) -> Result<GlobalFormId, String> {
    let id = this_ref(st, c)?;
    if st.is_actor(id) {
        Ok(id)
    } else {
        Err(format!("{id:?} is not an actor"))
    }
}

/// `EquipItem(akItem, abPreventRemoval = false, abSilent = false)`: an
/// item the actor does not have is given first; a potion or food is
/// consumed (CK wiki). Nothing else that cannot be worn or held is
/// marked equipped.
fn equip_item(st: &mut State, c: &NativeCall<'_>) -> Res {
    use sky_world::items::ItemType;
    let actor = this_actor(st, c)?;
    let Some(form) = form_arg(c, 0) else {
        return Ok(Value::None);
    };
    let Some(kind) = st.item_info(form).map(|i| i.kind) else {
        return Ok(Value::None);
    };
    st.fill_inventory(actor);
    if st.item_count(actor, form) == 0 {
        st.give(actor, form, 1, Move::default());
    }
    match kind {
        ItemType::Weapon | ItemType::Armor | ItemType::Ammo | ItemType::Light => {}
        ItemType::Potion | ItemType::Food => {
            if let Some(m) = st.magic_item(form) {
                st.apply_magic(crate::magic::Cast {
                    item: &m,
                    target: actor,
                    caster: Some(actor),
                    seconds: None,
                    splash: false,
                });
            }
            st.remove_item(actor, form, 1);
            return Ok(Value::None);
        }
        _ => return Ok(Value::None),
    }
    if st.set_equipped(actor, form, true) {
        st.request_equip(actor, form, true);
    }
    Ok(Value::None)
}

/// `UnequipItem(akItem, abPreventEquip = false, abSilent = false)`.
fn unequip_item(st: &mut State, c: &NativeCall<'_>) -> Res {
    let actor = this_actor(st, c)?;
    if let Some(form) = form_arg(c, 0) {
        let worn: Vec<GlobalFormId> = st.equipped_as(actor, form).collect();
        for f in worn {
            st.set_equipped(actor, f, false);
            st.request_equip(actor, f, false);
        }
    }
    Ok(Value::None)
}

/// `IsEquipped(akItem)`.
fn is_equipped(st: &mut State, c: &NativeCall<'_>) -> Res {
    let actor = this_actor(st, c)?;
    let Some(form) = form_arg(c, 0) else {
        return Ok(Value::Bool(false));
    };
    Ok(Value::Bool(
        items_of(st, form)
            .iter()
            .any(|&f| st.is_item_equipped(actor, f)),
    ))
}

/// `GetEquippedWeapon(abLeftHand = false)`: the weapon in that hand.
fn get_equipped_weapon(st: &mut State, c: &NativeCall<'_>) -> Res {
    use crate::inventory::{HAND_LEFT, HAND_RIGHT};
    let actor = this_actor(st, c)?;
    let hand = if boolean(c, 0, false) {
        HAND_LEFT
    } else {
        HAND_RIGHT
    };
    let w = st.hands_of(actor)[hand].filter(|&f| st.form_type(f) == "Weapon");
    Ok(ref_value(st, w))
}

/// `GetEquippedItemType(aiHand)`: 0 the left hand, 1 the right
/// ([`State::equipped_item_type`]).
fn get_equipped_item_type(st: &mut State, c: &NativeCall<'_>) -> Res {
    let actor = this_actor(st, c)?;
    let hand = usize::try_from(int(c, 0, 1)).unwrap_or(usize::MAX);
    Ok(Value::Int(st.equipped_item_type(actor, hand)))
}

/// The biped slots (bit `n` is slot `30 + n`) of armor `form`.
pub(crate) fn armor_slots(st: &State, form: GlobalFormId) -> u32 {
    let record = st.base_item(form);
    st.world
        .with_record(record, |info, body| {
            (info.signature.0 == *b"ARMO")
                .then(|| sky_records::Armo::decode(body, info.localized).ok())
                .flatten()
                .and_then(|a| a.body)
                .map_or(0, |b| b.slots)
        })
        .and_then(Result::ok)
        .unwrap_or(0)
}

fn equipped_armor_in(st: &mut State, actor: GlobalFormId, slot: u32) -> Option<GlobalFormId> {
    let bit = 1u32.checked_shl(slot.checked_sub(30)?)?;
    let equipped: Vec<GlobalFormId> = st.inventory(actor).equipped.into_iter().collect();
    equipped
        .into_iter()
        .find(|&f| st.form_type(f) == "Armor" && armor_slots(st, f) & bit != 0)
}

/// `GetEquippedArmorInSlot(aiSlot)`.
fn get_equipped_armor_in_slot(st: &mut State, c: &NativeCall<'_>) -> Res {
    let actor = this_actor(st, c)?;
    let slot = u32::try_from(int(c, 0, 0)).unwrap_or(0);
    let a = equipped_armor_in(st, actor, slot);
    Ok(ref_value(st, a))
}

/// `GetEquippedShield()`.
fn get_equipped_shield(st: &mut State, c: &NativeCall<'_>) -> Res {
    let actor = this_actor(st, c)?;
    let a = equipped_armor_in(st, actor, SHIELD_SLOT);
    Ok(ref_value(st, a))
}

/// `GetWarmthRating()` ([`crate::survival`]).
fn get_warmth_rating(st: &mut State, c: &NativeCall<'_>) -> Res {
    let actor = this_actor(st, c)?;
    Ok(Value::Float(st.warmth_rating(actor)))
}

/// `IsOverEncumbered()`: whether what the actor carries weighs more than
/// its `CarryWeight`.
fn is_over_encumbered(st: &mut State, c: &NativeCall<'_>) -> Res {
    let actor = this_actor(st, c)?;
    Ok(Value::Bool(st.is_over_encumbered(actor)))
}

/// `ShowBarterMenu()`: the game opens the barter menu on the actor
/// ([`crate::barter`]); scripts go on at once.
fn show_barter_menu(st: &mut State, c: &NativeCall<'_>) -> Res {
    let actor = this_actor(st, c)?;
    st.request_barter(actor);
    Ok(Value::None)
}

pub(crate) fn function(class: &str, name: &str) -> Option<Native> {
    Some(match (class, name) {
        ("ObjectReference", "AddItem") => add_item,
        ("ObjectReference", "RemoveItem") => remove_item,
        ("ObjectReference", "GetItemCount") => get_item_count,
        ("ObjectReference", "RemoveAllItems") => remove_all_items,
        ("ObjectReference", "DropObject") => drop_object,
        ("ObjectReference", "PlaceAtMe") => place_at_me,
        ("Actor", "GetGoldAmount") => get_gold_amount,
        ("Actor", "EquipItem") => equip_item,
        ("Actor", "UnequipItem") => unequip_item,
        ("Actor", "IsEquipped") => is_equipped,
        ("Actor", "GetEquippedWeapon") => get_equipped_weapon,
        ("Actor", "GetEquippedItemType") => get_equipped_item_type,
        ("Actor", "GetEquippedArmorInSlot") => get_equipped_armor_in_slot,
        ("Actor", "GetEquippedShield") => get_equipped_shield,
        ("Actor", "GetWarmthRating") => get_warmth_rating,
        ("Actor", "IsOverEncumbered") => is_over_encumbered,
        ("Actor", "ShowBarterMenu") => show_barter_menu,
        _ => return crate::speech::function(class, name),
    })
}
