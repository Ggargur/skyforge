//! What the player carries: equipping from the inventory, and the gear
//! it fights with.
//!
//! The runtime keeps the counts and the set of equipped forms
//! ([`sky_runtime::inventory`]); what an item is and what equipping it
//! takes off is decided here, from the records:
//!
//! - A weapon takes the place of the weapon in hand. One held in both
//!   hands (two-handed, bow, crossbow) also takes off the shield.
//! - A shield (an `ARMO` on biped slot 39) takes off a weapon held in both
//!   hands.
//! - Armor takes off whatever else covers one of its biped slots.
//! - Ammunition takes the place of the ammunition equipped.
//!
//! The equipped forms are saved with the game, and the gear is worked out
//! from them again after a load ([`gear_of`]).
//!
//! Not done: the left hand (dual wielding, spells, torches), enchantments
//! and what armor adds beyond its rating.

use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_runtime::inventory::Inventory;
use sky_world::actors::{ActorRecords, EquippedAmmo, EquippedWeapon, Form, SHIELD_SLOT, WornArmor};

use crate::combat::Gear;

/// Why an item was not equipped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EquipError {
    /// The holder has none of it.
    NotCarried,
    /// Not a weapon, armor or ammunition.
    NotEquippable,
}

impl std::fmt::Display for EquipError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            EquipError::NotCarried => "not carried",
            EquipError::NotEquippable => "not something to equip",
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
}

fn slot_of(db: &impl ActorRecords, form: GlobalFormId) -> Option<Slot> {
    match db.form(form)? {
        Form::Weapon(w) => Some(Slot::Weapon {
            both_hands: w.two_handed(),
        }),
        Form::Armor(a) => Some(Slot::Armor(a.slots)),
        Form::Ammo(_) => Some(Slot::Ammo),
        _ => None,
    }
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
        let clash = match (new, old) {
            (Slot::Weapon { .. }, Slot::Weapon { .. }) | (Slot::Ammo, Slot::Ammo) => true,
            (Slot::Armor(a), Slot::Armor(b)) => a & b != 0,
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

/// Equips `form` on `holder` from its inventory; returns what that took
/// off.
pub fn equip(
    db: &impl ActorRecords,
    rt: &mut Runtime,
    holder: GlobalFormId,
    form: GlobalFormId,
) -> Result<Vec<GlobalFormId>, EquipError> {
    let off = displaced(db, &rt.inventory(holder), form)?;
    for &o in &off {
        rt.set_equipped(holder, o, false);
    }
    if !rt.set_equipped(holder, form, true) {
        return Err(EquipError::NotCarried);
    }
    Ok(off)
}

/// Takes `form` off `holder`; false when it was not equipped.
pub fn unequip(rt: &mut Runtime, holder: GlobalFormId, form: GlobalFormId) -> bool {
    rt.inventory(holder).equipped.contains(&form) && rt.set_equipped(holder, form, false)
}

/// The gear of what `inv` has equipped. An equipped form that is no
/// longer a weapon, armor or ammunition counts for nothing; of two
/// weapons (a save from elsewhere) the first by form is held.
pub fn gear_of(db: &impl ActorRecords, inv: &Inventory) -> Gear {
    let mut gear = Gear::default();
    let mut worn_slots = 0;
    for &form in &inv.equipped {
        if !inv.items.contains_key(&form) {
            continue;
        }
        match db.form(form) {
            Some(Form::Weapon(info)) => {
                if gear.weapon.is_some() || gear.ranged.is_some() {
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
        }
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
