//! What an NPC is drawn with out of counted leveled lists.

use sky_loadorder::GlobalFormId;
use sky_records::lists::LVL_USE_ALL;

use super::{carried, pick_ranged};
use crate::actors::{ActorRecords, AmmoInfo, Form, NpcInfo, WeaponInfo};
use crate::items::{LVL_EACH_ITEM, LeveledItems, resolve_items};

fn id(n: u32) -> GlobalFormId {
    GlobalFormId::new(0, n)
}

const BOW: u32 = 0x10;
const ARROW: u32 = 0x11;
/// The arrows, 25 % none, rolled for each one asked for.
const ARROWS: u32 = 0x20;
/// A bow and twenty of those.
const GEAR: u32 = 0x21;

/// The shape of `CWSoldierImperialGear`.
struct Guard;

impl ActorRecords for Guard {
    fn form(&self, of: GlobalFormId) -> Option<Form> {
        match of.0 {
            x if x == id(BOW).0 => Some(Form::Weapon(WeaponInfo {
                animation_type: 7,
                ..WeaponInfo::default()
            })),
            x if x == id(ARROW).0 => Some(Form::Ammo(AmmoInfo::default())),
            _ => None,
        }
    }

    fn leveled_items(&self, of: GlobalFormId) -> Option<LeveledItems> {
        let list = |flags, chance_none, entries| LeveledItems {
            flags,
            chance_none,
            chance_none_global: None,
            entries,
        };
        match of.0 {
            x if x == id(ARROWS).0 => Some(list(LVL_EACH_ITEM, 25, vec![(1, id(ARROW), 1)])),
            x if x == id(GEAR).0 => Some(list(
                LVL_USE_ALL,
                0,
                vec![(1, id(BOW), 1), (1, id(ARROWS), 20)],
            )),
            _ => None,
        }
    }
}

#[test]
fn one_whose_arrows_are_rolled_for_each_has_them_with_his_bow() {
    let stock = NpcInfo {
        inventory: vec![(id(GEAR), 1)],
        ..NpcInfo::default()
    };
    // Every seed, also those whose first roll of the arrows is none.
    for seed in 0..64 {
        let items = resolve_items(&|i| Guard.leveled_items(i), &stock.inventory, 1, seed);
        let has = items.iter().any(|&(f, _)| f == id(ARROW));
        assert!(has, "{seed}: twenty rolls all none");
        assert!(pick_ranged(&Guard, &stock, seed).is_some(), "{seed}");
        assert_eq!(carried(&Guard, &stock, seed).len(), 3, "a bow, two arrows");
    }
}
