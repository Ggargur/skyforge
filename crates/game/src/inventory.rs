//! What the player carries: equipping from the inventory, and the gear
//! it fights with.
//!
//! The runtime keeps the counts and the set of equipped forms
//! ([`sky_runtime::inventory`]); what an item is and what equipping it
//! takes off is decided here, from the records:
//!
//! - A weapon takes the place of the weapon in the right hand. One held
//!   in both hands (two-handed, bow, crossbow) also takes off the shield
//!   and what the left hand holds.
//! - A one-handed weapon (sword, dagger, war axe, mace) can go in the left
//!   hand ([`equip_left`]): it takes the place of the shield and of a
//!   weapon held in both hands. The same weapon in both hands needs two
//!   of it.
//! - A shield (an `ARMO` on biped slot 39) takes off a weapon held in both
//!   hands and the left hand's weapon.
//! - Armor takes off whatever else covers one of its biped slots.
//! - Ammunition takes the place of the ammunition equipped.
//! - A torch (a `LIGH` that can be carried) goes in the left hand: it
//!   takes the place of the shield, of the left hand's weapon or spell and
//!   of a weapon held in both hands (its light and burning down are the
//!   session's, `session/torch.rs`).
//!
//! The equipped forms are saved with the game, and the gear is worked out
//! from them again after a load ([`gear_of`]).
//!
//! Which hand holds a weapon is kept with the inventory
//! ([`Inventory::hands`]).
//!
//! Not done: enchantments and what armor adds beyond its rating.

use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_runtime::inventory::{HAND_LEFT, HAND_RIGHT, Inventory};
use sky_world::actors::{ActorRecords, EquippedAmmo, EquippedWeapon, Form, SHIELD_SLOT, WornArmor};

use crate::combat::Gear;

/// Why an item was not equipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EquipError {
    /// The holder has none of it.
    NotCarried,
    /// Not a weapon, armor or ammunition.
    NotEquippable,
    /// Not something the left hand holds (see [`equip_left`]).
    NotOneHanded,
}

impl std::fmt::Display for EquipError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            EquipError::NotCarried => "not carried",
            EquipError::NotEquippable => "not something to equip",
            EquipError::NotOneHanded => "not a one-handed weapon",
        })
    }
}

/// What kind of thing an equippable form is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Slot {
    /// A weapon; whether it takes both hands.
    Weapon {
        both_hands: bool,
    },
    /// Armor on these biped slots.
    Armor(u32),
    Ammo,
    Torch,
}

fn slot_of(db: &impl ActorRecords, form: GlobalFormId) -> Option<Slot> {
    match db.form(form) {
        Some(Form::Weapon(w)) => Some(Slot::Weapon {
            both_hands: w.two_handed(),
        }),
        Some(Form::Armor(a)) => Some(Slot::Armor(a.slots)),
        Some(Form::Ammo(_)) => Some(Slot::Ammo),
        _ => None,
    }
    .or_else(|| db.carried_light(form).then_some(Slot::Torch))
}

/// The equipped forms that equipping `form` takes off (see the module
/// docs).
pub fn displaced(
    db: &impl ActorRecords,
    inv: &Inventory,
    form: GlobalFormId,
) -> Result<Vec<GlobalFormId>, EquipError> {
    if !inv.items.contains_key(&form) {
        return Err(EquipError::NotCarried);
    }
    let new = slot_of(db, form).ok_or(EquipError::NotEquippable)?;
    let mut off = Vec::new();
    for &other in &inv.equipped {
        if other == form {
            continue;
        }
        let Some(old) = slot_of(db, other) else {
            // No longer something to wear (its plugin changed): off.
            off.push(other);
            continue;
        };
        let left_only = inv.hands[HAND_LEFT] == Some(other) && inv.hands[HAND_RIGHT] != Some(other);
        let clash = match (new, old) {
            // The left hand's weapon stays beside a one-handed one.
            (Slot::Weapon { both_hands }, Slot::Weapon { .. }) => both_hands || !left_only,
            (Slot::Ammo, Slot::Ammo) | (Slot::Torch, Slot::Torch) => true,
            (Slot::Weapon { both_hands }, Slot::Torch) => both_hands,
            (Slot::Torch, Slot::Weapon { both_hands }) => both_hands || left_only,
            (Slot::Torch, Slot::Armor(s)) | (Slot::Armor(s), Slot::Torch) => s & SHIELD_SLOT != 0,
            (Slot::Armor(a), Slot::Armor(b)) => a & b != 0,
            (Slot::Armor(s), Slot::Weapon { .. }) if inv.hands[HAND_LEFT] == Some(other) => {
                s & SHIELD_SLOT != 0
            }
            (Slot::Weapon { both_hands }, Slot::Armor(s))
            | (Slot::Armor(s), Slot::Weapon { both_hands }) => both_hands && s & SHIELD_SLOT != 0,
            _ => false,
        };
        if clash {
            off.push(other);
        }
    }
    Ok(off)
}

/// Equips `form` on `holder` from its inventory (a weapon in the right
/// hand, a torch in the left); returns what that took off.
pub fn equip(
    db: &impl ActorRecords,
    rt: &mut Runtime,
    holder: GlobalFormId,
    form: GlobalFormId,
) -> Result<Vec<GlobalFormId>, EquipError> {
    let inv = rt.inventory(holder);
    let mut off = displaced(db, &inv, form)?;
    let new = slot_of(db, form);
    let weapon = matches!(new, Some(Slot::Weapon { .. }));
    let torch = new == Some(Slot::Torch);
    // Another's torch goes in its left hand and takes nothing off for
    // good: its shield is back once the torch is put away
    // (TODO(unverified): the original's AI picks its gear anew).
    if torch && holder != rt.player() {
        off.clear();
    }
    if weapon && inv.hands[HAND_LEFT] == Some(form) && inv.items.get(&form) < Some(&2) {
        // The one there is moves to the right hand.
        rt.set_hand(holder, HAND_LEFT, None);
    }
    let shield = matches!(new, Some(Slot::Armor(s)) if s & SHIELD_SLOT != 0);
    for &o in &off {
        if shield && inv.hands[HAND_LEFT] == Some(o) && slot_of(db, o) != Some(Slot::Torch) {
            // Out of the left hand only.
            rt.set_hand(holder, HAND_LEFT, None);
        } else {
            take_off(rt, holder, o);
        }
    }
    let on = if torch {
        clear_spell_hand(rt, holder, HAND_LEFT);
        keep_right_hand(db, rt, holder, form);
        // Put on anew, it burns its whole time (UESP "Skyrim:Torch"); only
        // the player's burns.
        if holder == rt.player() && !inv.equipped.contains(&form) {
            rt.rest_torch();
        }
        rt.set_hand(holder, HAND_LEFT, Some(form))
    } else if weapon {
        rt.set_hand(holder, HAND_RIGHT, Some(form))
    } else {
        rt.set_equipped(holder, form, true)
    };
    if !on {
        return Err(EquipError::NotCarried);
    }
    // NPCs choose their own ammunition.
    if weapon && holder == rt.player() {
        off.extend(arm(db, rt, holder).unwrap_or_default());
    }
    off.dedup();
    Ok(off)
}

/// Equips `item` on `holder` as `--equip` and the console's `equipitem`
/// do: one it does not have is given first (UESP "Skyrim:Console",
/// EquipItem). Returns what that took off.
pub fn equip_given(
    db: &impl ActorRecords,
    rt: &mut Runtime,
    holder: GlobalFormId,
    item: GlobalFormId,
) -> Result<Vec<GlobalFormId>, EquipError> {
    if rt.item_count(holder, item) == 0 {
        rt.add_item(holder, item, 1);
    }
    equip(db, rt, holder, item)
}

/// The weakest ammunition carried that `weapon` shoots: the least damage,
/// then the lowest form. Non-playable ammunition (an NPC's, got off an
/// arrow) is no menu's and is passed over. None for a melee weapon or with none that fits.
pub fn weakest_ammo(
    db: &impl ActorRecords,
    inv: &Inventory,
    weapon: GlobalFormId,
) -> Option<GlobalFormId> {
    let Some(Form::Weapon(w)) = db.form(weapon) else {
        return None;
    };
    inv.items
        .keys()
        .filter_map(|&f| match db.form(f) {
            Some(Form::Ammo(a)) if w.shoots(&a) && !a.non_playable => Some((f, a.damage)),
            _ => None,
        })
        .min_by(|a, b| a.1.total_cmp(&b.1).then(a.0.cmp(&b.0)))
        .map(|(f, _)| f)
}

/// With a bow or crossbow equipped and no ammunition that fits it on,
/// puts on the weakest that does (UESP "Archery": the original does so
/// when a bow is equipped; "Conjuration Spells": and when the bound
/// bow's arrows are spent). Ammunition that fits stays: it was chosen.
/// What it took off, or `None` when nothing was put on.
pub fn arm(
    db: &impl ActorRecords,
    rt: &mut Runtime,
    holder: GlobalFormId,
) -> Option<Vec<GlobalFormId>> {
    let inv = rt.inventory(holder);
    let gear = gear_of(db, &inv);
    let bow = gear.ranged.as_ref().filter(|_| !gear.can_shoot())?;
    let ammo = weakest_ammo(db, &inv, bow.form)?;
    equip(db, rt, holder, ammo).ok()
}

/// Equips the one-handed weapon `form` in `holder`'s left hand; returns
/// what that took off: a shield, a weapon held in both hands, what the
/// left hand held, and the right hand's when there is one of `form` and
/// the right holds it.
pub fn equip_left(
    db: &impl ActorRecords,
    rt: &mut Runtime,
    holder: GlobalFormId,
    form: GlobalFormId,
) -> Result<Vec<GlobalFormId>, EquipError> {
    let inv = rt.inventory(holder);
    let count = inv.items.get(&form).copied().unwrap_or(0);
    if count == 0 {
        return Err(EquipError::NotCarried);
    }
    let Some(Form::Weapon(w)) = db.form(form) else {
        return Err(EquipError::NotOneHanded);
    };
    if !(1..=4).contains(&w.animation_type) {
        return Err(EquipError::NotOneHanded);
    }
    let mut off = Vec::new();
    for &other in &inv.equipped {
        let in_right = inv.hands[HAND_RIGHT] == Some(other)
            || (inv.hands[HAND_RIGHT].is_none() && inv.hands[HAND_LEFT] != Some(other));
        let clash = match slot_of(db, other) {
            Some(Slot::Armor(s)) => s & SHIELD_SLOT != 0,
            Some(Slot::Weapon { both_hands }) if in_right => {
                both_hands || (other == form && count < 2)
            }
            Some(Slot::Weapon { .. }) => other != form,
            Some(Slot::Torch) => true,
            _ => false,
        };
        if clash {
            off.push(other);
        }
    }
    for &o in &off {
        take_off(rt, holder, o);
    }
    keep_right_hand(db, rt, holder, form);
    if !rt.set_hand(holder, HAND_LEFT, Some(form)) {
        return Err(EquipError::NotCarried);
    }
    Ok(off)
}

/// An older inventory's weapon in no hand is the right hand's, before
/// `left` goes in the other.
fn keep_right_hand(
    db: &impl ActorRecords,
    rt: &mut Runtime,
    holder: GlobalFormId,
    left: GlobalFormId,
) {
    let inv = rt.inventory(holder);
    let right = inv
        .equipped
        .iter()
        .copied()
        .find(|&f| f != left && matches!(slot_of(db, f), Some(Slot::Weapon { .. })));
    if let Some(r) = right.filter(|_| inv.hands[HAND_RIGHT].is_none()) {
        rt.set_hand(holder, HAND_RIGHT, Some(r));
    }
}

/// Takes out of `holder`'s `hand` the weapon, shield or torch there (a weapon
/// held in both hands leaves both), for a spell to go in; a spell held in
/// both hands leaves both.
pub fn free_hand(db: &impl ActorRecords, rt: &mut Runtime, holder: GlobalFormId, hand: usize) {
    clear_spell_hand(rt, holder, hand);
    let inv = rt.inventory(holder);
    // No gear: a torch is taken out by what it is.
    let held = inv.hands[HAND_LEFT].filter(|&f| slot_of(db, f) == Some(Slot::Torch));
    if let Some(torch) = held.filter(|_| hand == HAND_LEFT) {
        take_off(rt, holder, torch);
    }
    let gear = gear_of(db, &inv);
    free_hand_of(rt, holder, hand, &gear);
}

/// [`free_hand`]'s weapons and shield, of the `gear` already worked out.
pub fn free_hand_of(rt: &mut Runtime, holder: GlobalFormId, hand: usize, gear: &Gear) {
    let inv = rt.inventory(holder);
    let two_handed = gear
        .ranged
        .as_ref()
        .or(gear.weapon.as_ref().filter(|w| w.info.two_handed()))
        .map(|w| w.form);
    if let Some(form) = two_handed {
        take_off(rt, holder, form);
        return;
    }
    let held = if hand == HAND_LEFT {
        gear.left
            .as_ref()
            .map(|w| w.form)
            .or_else(|| gear.shield().and_then(|s| s.form))
    } else {
        gear.weapon.as_ref().map(|w| w.form)
    };
    let Some(form) = held else {
        return;
    };
    // The same weapon in both hands: out of this one only.
    let other = if hand == HAND_LEFT {
        HAND_RIGHT
    } else {
        HAND_LEFT
    };
    if inv.hands[hand] == Some(form) && inv.hands[other] == Some(form) {
        rt.set_hand(holder, hand, None);
    } else {
        take_off(rt, holder, form);
    }
}

/// Takes the spell out of `hand`, and out of the other when it is one
/// held in both.
pub fn clear_spell_hand(rt: &mut Runtime, holder: GlobalFormId, hand: usize) {
    let Some(spell) = rt.equipped_spell(holder, hand) else {
        return;
    };
    let both = rt
        .magic_item(spell)
        .is_some_and(|i| i.slot == sky_runtime::magic::SpellSlot::Both);
    if both {
        rt.equip_spell(holder, HAND_LEFT, None);
        rt.equip_spell(holder, HAND_RIGHT, None);
    } else {
        rt.equip_spell(holder, hand, None);
    }
}

/// Puts away the spells of the hands `gear` fills.
pub fn put_away_spells(rt: &mut Runtime, holder: GlobalFormId, gear: &Gear) {
    let right = gear.weapon.is_some() || gear.ranged.is_some();
    let both = gear.ranged.is_some() || gear.weapon.as_ref().is_some_and(|w| w.info.two_handed());
    if right {
        clear_spell_hand(rt, holder, HAND_RIGHT);
    }
    if both || gear.left.is_some() || gear.shield().is_some() {
        clear_spell_hand(rt, holder, HAND_LEFT);
    }
}

/// Takes `form` off, out of both hands.
fn take_off(rt: &mut Runtime, holder: GlobalFormId, form: GlobalFormId) {
    let hands = rt.inventory(holder).hands;
    for (h, held) in hands.into_iter().enumerate() {
        if held == Some(form) {
            rt.set_hand(holder, h, None);
        }
    }
    rt.set_equipped(holder, form, false);
}

/// Takes `form` off `holder` (out of both hands); false when it was not
/// equipped.
pub fn unequip(rt: &mut Runtime, holder: GlobalFormId, form: GlobalFormId) -> bool {
    if !rt.inventory(holder).equipped.contains(&form) {
        return false;
    }
    take_off(rt, holder, form);
    true
}

/// The gear of what `inv` has equipped. An equipped form that is no
/// longer a weapon, armor or ammunition counts for nothing; the left
/// hand's one-handed weapon is [`Gear::left`]; of two other weapons (a
/// save from elsewhere) the right hand's, else the first by form, is
/// held.
pub fn gear_of(db: &impl ActorRecords, inv: &Inventory) -> Gear {
    let mut gear = Gear::default();
    let mut worn_slots = 0;
    let left = inv.hands[HAND_LEFT]
        .filter(|&f| inv.hands[HAND_RIGHT] != Some(f) || inv.items.get(&f) >= Some(&2));
    // With one of a form in each hand, the left holds the second of the
    // stack.
    let both = left.is_some() && left == inv.hands[HAND_RIGHT];
    let left_form = |f| {
        if both {
            db.second_of_stack(f)
        } else {
            db.form(f)
        }
    };
    if let Some(f) = left.filter(|f| inv.equipped.contains(f))
        && let Some(Form::Weapon(info)) = left_form(f)
        && (1..=4).contains(&info.animation_type)
    {
        gear.left = Some(EquippedWeapon { form: f, info });
    }
    let right = inv.hands[HAND_RIGHT].filter(|f| inv.equipped.contains(f));
    let order = right.into_iter().chain(inv.equipped.iter().copied());
    for form in order {
        if !inv.items.contains_key(&form) {
            continue;
        }
        match db.form(form) {
            Some(Form::Weapon(info)) => {
                if gear.weapon.is_some() || gear.ranged.is_some() {
                    continue;
                }
                if left == Some(form) && right != Some(form) {
                    continue;
                }
                let w = EquippedWeapon { form, info };
                if w.info.is_ranged() {
                    gear.ranged = Some(w);
                } else {
                    gear.weapon = Some(w);
                }
            }
            Some(Form::Armor(a)) => {
                if a.slots & worn_slots != 0 {
                    continue;
                }
                worn_slots |= a.slots;
                gear.armor.push(WornArmor {
                    rating: a.rating,
                    armor_type: a.armor_type,
                    slots: a.slots,
                    weight: a.weight,
                    form: Some(form),
                });
            }
            Some(Form::Ammo(info)) => {
                if gear.ammo.is_some() {
                    continue;
                }
                let projectile = match info.projectile.and_then(|p| db.form(p)) {
                    Some(Form::Projectile(p)) => Some(p),
                    _ => None,
                };
                gear.ammo = Some(EquippedAmmo {
                    form,
                    info,
                    projectile,
                });
            }
            _ => {}
        }
    }
    // A shield beside a weapon held in both hands (a hostile save) is not
    // carried into the fight.
    let both = gear.ranged.is_some() || gear.weapon.as_ref().is_some_and(|w| w.info.two_handed());
    if both {
        gear.armor.retain(|a| !a.is_shield());
        gear.left = None;
    }
    if gear.left.is_some() {
        gear.armor.retain(|a| !a.is_shield());
    }
    gear
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use sky_world::actors::{AmmoInfo, ArmorInfo, ProjectileInfo, WeaponInfo};

    use super::*;

    struct Db(HashMap<GlobalFormId, Form>);

    impl ActorRecords for Db {
        fn form(&self, id: GlobalFormId) -> Option<Form> {
            self.0.get(&id).cloned()
        }

        fn carried_light(&self, id: GlobalFormId) -> bool {
            id == TORCH
        }
    }

    const SWORD: GlobalFormId = GlobalFormId(1);
    const AXE: GlobalFormId = GlobalFormId(2);
    const GREATSWORD: GlobalFormId = GlobalFormId(3);
    const BOW: GlobalFormId = GlobalFormId(4);
    const SHIELD: GlobalFormId = GlobalFormId(5);
    const CUIRASS: GlobalFormId = GlobalFormId(6);
    const ROBE: GlobalFormId = GlobalFormId(7);
    const HELMET: GlobalFormId = GlobalFormId(8);
    const ARROWS: GlobalFormId = GlobalFormId(9);
    const BOLTS: GlobalFormId = GlobalFormId(10);
    const GOLD: GlobalFormId = GlobalFormId(11);
    const PROJ: GlobalFormId = GlobalFormId(12);
    const TORCH: GlobalFormId = GlobalFormId(13);

    fn db() -> Db {
        let weapon = |animation_type, damage| {
            Form::Weapon(WeaponInfo {
                animation_type,
                damage,
                ..WeaponInfo::default()
            })
        };
        let armor = |slots, rating, armor_type| {
            Form::Armor(ArmorInfo {
                slots,
                rating,
                armor_type,
                ..ArmorInfo::default()
            })
        };
        Db(HashMap::from([
            (SWORD, weapon(1, 7)),
            (AXE, weapon(3, 8)),
            (GREATSWORD, weapon(5, 15)),
            (BOW, weapon(7, 6)),
            (SHIELD, armor(SHIELD_SLOT, 2000, 1)),
            (CUIRASS, armor(1 << 2, 2500, 1)),
            (ROBE, armor(1 << 2 | 1 << 7, 0, 2)),
            (HELMET, armor(1 << 1, 1500, 1)),
            (
                ARROWS,
                Form::Ammo(AmmoInfo {
                    damage: 8.0,
                    projectile: Some(PROJ),
                    ..AmmoInfo::default()
                }),
            ),
            (
                BOLTS,
                Form::Ammo(AmmoInfo {
                    damage: 10.0,
                    bolt: true,
                    ..AmmoInfo::default()
                }),
            ),
            (
                PROJ,
                Form::Projectile(ProjectileInfo {
                    speed: 3600.0,
                    ..ProjectileInfo::default()
                }),
            ),
            // Gold: a form the appearance code does not reduce.
        ]))
    }

    fn carrying(equipped: &[GlobalFormId]) -> Inventory {
        let all = [
            SWORD, AXE, GREATSWORD, BOW, SHIELD, CUIRASS, ROBE, HELMET, ARROWS, BOLTS, GOLD,
        ];
        Inventory {
            items: all.into_iter().map(|f| (f, 1)).collect(),
            equipped: equipped.iter().copied().collect(),
            stolen: Default::default(),
            tempered: Default::default(),
            hands: [None; 2],
            quest: Default::default(),
        }
    }

    #[test]
    fn a_torch_takes_the_left_hands_place() {
        let db = db();
        let mut inv = carrying(&[SWORD, SHIELD, CUIRASS]);
        inv.items.insert(TORCH, 1);
        assert_eq!(displaced(&db, &inv, TORCH), Ok(vec![SHIELD]));
        let mut inv = carrying(&[GREATSWORD]);
        inv.items.insert(TORCH, 1);
        assert_eq!(displaced(&db, &inv, TORCH), Ok(vec![GREATSWORD]));
        // And gives it up to a shield, a bow and nothing one-handed.
        inv.equipped = [TORCH].into();
        inv.hands = [Some(TORCH), None];
        assert_eq!(displaced(&db, &inv, SHIELD), Ok(vec![TORCH]));
        assert_eq!(displaced(&db, &inv, BOW), Ok(vec![TORCH]));
        assert_eq!(displaced(&db, &inv, SWORD), Ok(vec![]));
    }

    #[test]
    fn a_weapon_replaces_the_weapon_and_both_hands_drop_the_shield() {
        let db = db();
        let inv = carrying(&[SWORD, SHIELD, CUIRASS, ARROWS]);
        assert_eq!(displaced(&db, &inv, AXE), Ok(vec![SWORD]));
        assert_eq!(displaced(&db, &inv, GREATSWORD), Ok(vec![SWORD, SHIELD]));
        assert_eq!(displaced(&db, &inv, BOW), Ok(vec![SWORD, SHIELD]));
        // Again: nothing changes.
        assert_eq!(displaced(&db, &inv, SWORD), Ok(vec![]));
    }

    #[test]
    fn a_shield_drops_a_weapon_held_in_both_hands_only() {
        let db = db();
        assert_eq!(
            displaced(&db, &carrying(&[GREATSWORD]), SHIELD),
            Ok(vec![GREATSWORD])
        );
        assert_eq!(displaced(&db, &carrying(&[BOW]), SHIELD), Ok(vec![BOW]));
        assert_eq!(displaced(&db, &carrying(&[SWORD]), SHIELD), Ok(vec![]));
    }

    #[test]
    fn armor_replaces_what_shares_a_slot_and_ammunition_its_kind() {
        let db = db();
        let inv = carrying(&[CUIRASS, HELMET, SHIELD, ARROWS]);
        // The robe covers the body and more.
        assert_eq!(displaced(&db, &inv, ROBE), Ok(vec![CUIRASS]));
        assert_eq!(displaced(&db, &inv, BOLTS), Ok(vec![ARROWS]));
        assert_eq!(displaced(&db, &inv, GOLD), Err(EquipError::NotEquippable));
        let mut none = inv.clone();
        none.items.remove(&ROBE);
        assert_eq!(displaced(&db, &none, ROBE), Err(EquipError::NotCarried));
        // An equipped form that stopped being equippable comes off.
        let odd = carrying(&[GOLD]);
        assert_eq!(displaced(&db, &odd, SWORD), Ok(vec![GOLD]));
    }

    #[test]
    fn the_left_hands_weapon_stays_beside_a_one_handed_one() {
        let db = db();
        let mut inv = carrying(&[SWORD, AXE, CUIRASS]);
        inv.hands = [Some(AXE), Some(SWORD)];
        let g = gear_of(&db, &inv);
        assert_eq!(g.weapon.as_ref().map(|w| w.form), Some(SWORD));
        assert_eq!(g.left.as_ref().map(|w| w.form), Some(AXE));
        assert!(g.dual());
        // Another one-handed weapon replaces the right one only.
        assert_eq!(displaced(&db, &inv, SWORD), Ok(vec![]));
        assert_eq!(displaced(&db, &inv, GREATSWORD), Ok(vec![SWORD, AXE]));
        // A shield takes the left one off.
        assert_eq!(displaced(&db, &inv, SHIELD), Ok(vec![AXE]));
        // A save with a shield beside it: the shield is not raised.
        inv.equipped.insert(SHIELD);
        assert!(gear_of(&db, &inv).shield().is_none());
    }

    #[test]
    fn gear_follows_what_is_equipped() {
        let db = db();
        let g = gear_of(&db, &carrying(&[SWORD, SHIELD, CUIRASS, HELMET, ARROWS]));
        assert_eq!(g.weapon.as_ref().map(|w| w.form), Some(SWORD));
        assert!(g.ranged.is_none());
        assert_eq!(g.armor.len(), 3);
        assert_eq!(g.shield().map(|s| s.rating), Some(2000));
        let ammo = g.ammo.expect("arrows");
        assert_eq!(ammo.form, ARROWS);
        assert_eq!(ammo.projectile.map(|p| p.speed), Some(3600.0));

        let g = gear_of(&db, &carrying(&[BOW, BOLTS]));
        assert!(g.weapon.is_none());
        assert_eq!(g.ranged.as_ref().map(|w| w.form), Some(BOW));
        assert!(!g.can_shoot(), "bolts do not fit a bow");
        assert!(gear_of(&db, &carrying(&[BOW, ARROWS])).can_shoot());
        assert_eq!(gear_of(&db, &carrying(&[])), Gear::default());
    }

    #[test]
    fn gear_from_a_hostile_inventory_is_still_sane() {
        let db = db();
        // Two weapons, a shield beside a bow, two cuirasses, two kinds of
        // ammunition, an item it does not carry, and gold.
        let mut inv = carrying(&[
            SWORD, BOW, SHIELD, CUIRASS, ROBE, ARROWS, BOLTS, GOLD, HELMET,
        ]);
        inv.items.remove(&HELMET);
        let g = gear_of(&db, &inv);
        assert_eq!(g.weapon.as_ref().map(|w| w.form), Some(SWORD));
        assert!(g.ranged.is_none(), "one weapon in hand");
        assert_eq!(g.armor.len(), 2, "shield and one body armor: {:?}", g.armor);
        assert_eq!(g.ammo.map(|a| a.form), Some(ARROWS));
        let g = gear_of(&db, &carrying(&[BOW, SHIELD]));
        assert!(g.shield().is_none());
    }
}
