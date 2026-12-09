//! A synthetic plugin for barter tests here and downstream (feature
//! `testutil`): gold, a few items with vendor keywords, a merchant and a
//! fence with their factions and chests, the barter game settings, the
//! Speech skill's learning values and a Haggling-like perk.
//!
//! Every id is in `Barter.esm`, plugin 0 of [`barter_world`]; the gold is
//! `Gold001`'s id (0xF), as the runtime looks for it in the player's
//! plugin.

use std::sync::Arc;

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;

use crate::perk_fixture::{ctda, entry, keywords, perk};
use crate::testutil::world_of;
use crate::{Result, World};

pub const GOLD: u32 = 0xF;
pub const KW_WEAPON: u32 = 0x900;
pub const KW_POTION: u32 = 0x901;
/// A weapon worth 100, keyword [`KW_WEAPON`].
pub const SWORD: u32 = 0x810;
/// A potion worth 20, keyword [`KW_POTION`].
pub const POTION: u32 = 0x812;
/// A misc item worth 50 with no keyword.
pub const GEM: u32 = 0x813;
/// [`KW_WEAPON`] and [`KW_POTION`].
pub const LIST: u32 = 0x920;
/// The merchant's chest: 500 gold, two swords, three potions.
pub const CHEST: u32 = 0x930;
/// Buys and sells the [`LIST`] keywords, nothing stolen.
pub const MERCHANT_FACTION: u32 = 0x940;
/// Buys anything not in [`LIST`] (so gems), stolen or not.
pub const FENCE_FACTION: u32 = 0x941;
/// Not a vendor.
pub const OTHER_FACTION: u32 = 0x942;
pub const MERCHANT: u32 = 0x950;
pub const FENCE: u32 = 0x951;
/// Buy prices × 0.8, sell prices × 1.25.
pub const HAGGLING: u32 = 0x960;
/// Buy prices × 0.5 from a vendor (the entry point's second tab) in
/// [`OTHER_FACTION`], like Allure's conditions on the vendor's sex.
pub const CHARMER: u32 = 0x961;
pub const ROOM: u32 = 0xB00;
pub const MERCHANT_CHEST: u32 = 0xA10;
pub const FENCE_CHEST: u32 = 0xA11;
pub const MERCHANT_REF: u32 = 0xA20;
pub const FENCE_REF: u32 = 0xA21;

/// Entry points (xEdit's enumeration) and the multiply function.
const EP_MOD_BUY_PRICES: u8 = 8;
const EP_MOD_SELL_PRICES: u8 = 60;
const FN_MULTIPLY: u8 = 3;
/// `GetInFaction`.
const GET_IN_FACTION: u16 = 71;

/// The global id of a `Barter.esm` local id.
pub fn bid(local: u32) -> GlobalFormId {
    GlobalFormId::new(0, local)
}

fn le(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn vw(value: u32, weight: f32) -> Vec<u8> {
    [value.to_le_bytes(), weight.to_le_bytes()].concat()
}

fn rec(sig: &[u8; 4], id: u32, edid: &str, rest: &[Vec<u8>]) -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr(edid));
    b.extend(sub(b"FULL", &zstr(edid)));
    for r in rest {
        b.extend(r);
    }
    record(sig, 0, id, &b)
}

fn setting(id: u32, name: &str, data: [u8; 4]) -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr(name));
    b.extend(sub(b"DATA", &data));
    record(b"GMST", 0, id, &b)
}

/// A vendor faction: `VEND` [`LIST`], `VENC` `chest`, all day.
fn vendor_faction(id: u32, edid: &str, chest: u32, stolen: bool, invert: bool) -> Vec<u8> {
    let mut venv = Vec::new();
    for v in [0u16, 24, 0, 0] {
        venv.extend(v.to_le_bytes());
    }
    venv.extend([u8::from(stolen), u8::from(invert), 0, 0]);
    rec(
        b"FACT",
        id,
        edid,
        &[
            sub(b"DATA", &0x4000u32.to_le_bytes()),
            sub(b"VEND", &LIST.to_le_bytes()),
            sub(b"VENC", &chest.to_le_bytes()),
            sub(b"VENV", &venv),
        ],
    )
}

fn placed(id: u32, base: u32, actor: bool) -> Vec<u8> {
    let mut b = sub(b"NAME", &base.to_le_bytes());
    b.extend(sub(b"DATA", &[0u8; 24]));
    record(if actor { b"ACHR" } else { b"REFR" }, 0, id, &b)
}

/// `Barter.esm`'s bytes.
pub fn barter_plugin() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    f.extend(group(
        *b"GMST",
        0,
        &[
            setting(0x700, "fBarterMin", 2.0f32.to_le_bytes()),
            setting(0x701, "fBarterMax", 3.3f32.to_le_bytes()),
            setting(0x702, "iDaysToRespawnVendor", 2i32.to_le_bytes()),
            setting(0x703, "fSkillUseCurve", 1.95f32.to_le_bytes()),
        ]
        .concat(),
    ));
    let kw = |id: u32, name: &str| record(b"KYWD", 0, id, &sub(b"EDID", &zstr(name)));
    f.extend(group(
        *b"KYWD",
        0,
        &[
            kw(KW_WEAPON, "VendorItemWeapon"),
            kw(KW_POTION, "VendorItemPotion"),
        ]
        .concat(),
    ));
    let mut avsk = Vec::new();
    for v in [0.36f32, 0.0, 2.0, 0.0] {
        avsk.extend(v.to_le_bytes());
    }
    f.extend(group(
        *b"AVIF",
        0,
        &record(
            b"AVIF",
            0,
            0x461,
            &[sub(b"EDID", &zstr("AVSpeechcraft")), sub(b"AVSK", &avsk)].concat(),
        ),
    ));
    let mut weap_data = vw(100, 9.0);
    weap_data.extend(7u16.to_le_bytes());
    let mut dnam = vec![1u8, 0, 0, 0];
    dnam.extend([0u8; 96]);
    f.extend(group(
        *b"WEAP",
        0,
        &rec(
            b"WEAP",
            SWORD,
            "IronSword",
            &[
                keywords(&[KW_WEAPON]),
                sub(b"DATA", &weap_data),
                sub(b"DNAM", &dnam),
            ],
        ),
    ));
    let mut enit = 20u32.to_le_bytes().to_vec();
    enit.extend(0u32.to_le_bytes());
    enit.extend([0u8; 12]);
    f.extend(group(
        *b"ALCH",
        0,
        &rec(
            b"ALCH",
            POTION,
            "Potion",
            &[
                keywords(&[KW_POTION]),
                sub(b"DATA", &0.5f32.to_le_bytes()),
                sub(b"ENIT", &enit),
            ],
        ),
    ));
    f.extend(group(
        *b"MISC",
        0,
        &[
            rec(b"MISC", GOLD, "Gold001", &[sub(b"DATA", &vw(1, 0.0))]),
            rec(b"MISC", GEM, "Gem", &[sub(b"DATA", &vw(50, 0.1))]),
        ]
        .concat(),
    ));
    f.extend(group(
        *b"FLST",
        0,
        &record(
            b"FLST",
            0,
            LIST,
            &[
                sub(b"EDID", &zstr("VendorItemsTest")),
                sub(b"LNAM", &le(&[KW_WEAPON])),
                sub(b"LNAM", &le(&[KW_POTION])),
            ]
            .concat(),
        ),
    ));
    let mut cont_data = vec![0u8];
    cont_data.extend(0.0f32.to_le_bytes());
    f.extend(group(
        *b"CONT",
        0,
        &rec(
            b"CONT",
            CHEST,
            "MerchantChest",
            &[
                sub(b"CNTO", &le(&[GOLD, 500])),
                sub(b"CNTO", &le(&[SWORD, 2])),
                sub(b"CNTO", &le(&[POTION, 3])),
                sub(b"DATA", &cont_data),
            ],
        ),
    ));
    f.extend(group(
        *b"FACT",
        0,
        &[
            vendor_faction(
                MERCHANT_FACTION,
                "ServicesMerchant",
                MERCHANT_CHEST,
                false,
                false,
            ),
            vendor_faction(FENCE_FACTION, "ServicesFence", FENCE_CHEST, true, true),
            rec(
                b"FACT",
                OTHER_FACTION,
                "TownFaction",
                &[sub(b"DATA", &0u32.to_le_bytes())],
            ),
        ]
        .concat(),
    ));
    f.extend(group(
        *b"NPC_",
        0,
        &[
            rec(b"NPC_", MERCHANT, "Merchant", &[]),
            rec(b"NPC_", FENCE, "Fence", &[]),
        ]
        .concat(),
    ));
    f.extend(group(
        *b"PERK",
        0,
        &[
            perk(
                HAGGLING,
                "Haggling",
                true,
                &[
                    entry(EP_MOD_BUY_PRICES, FN_MULTIPLY, 0, 0.8, &[]),
                    entry(EP_MOD_SELL_PRICES, FN_MULTIPLY, 0, 1.25, &[]),
                ],
            ),
            perk(
                CHARMER,
                "Charmer",
                true,
                &[entry(
                    EP_MOD_BUY_PRICES,
                    FN_MULTIPLY,
                    0,
                    0.5,
                    &[(1, ctda(false, 1.0, GET_IN_FACTION, OTHER_FACTION))],
                )],
            ),
        ]
        .concat(),
    ));
    let refs = [
        placed(MERCHANT_CHEST, CHEST, false),
        placed(FENCE_CHEST, CHEST, false),
        placed(MERCHANT_REF, MERCHANT, true),
        placed(FENCE_REF, FENCE, true),
    ]
    .concat();
    let body = [
        sub(b"EDID", &zstr("Shop")),
        sub(b"FULL", &zstr("Shop")),
        sub(b"DATA", &[1, 0]),
    ]
    .concat();
    let mut cell = record(b"CELL", 0, ROOM, &body);
    let label = ROOM.to_le_bytes();
    cell.extend(group(label, 6, &group(label, 9, &refs)));
    f.extend(group(
        *b"CELL",
        0,
        &group([0; 4], 2, &group([0; 4], 3, &cell)),
    ));
    f
}

/// [`barter_plugin`] alone, as `Barter.esm`.
pub fn barter_world() -> Result<Arc<World<'static>>> {
    world_of(vec![("Barter.esm", barter_plugin())])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_items_read_with_their_values() {
        let w = barter_world().expect("world");
        assert_eq!(w.item_info(bid(SWORD)).map(|i| i.value), Some(100));
        assert_eq!(w.item_info(bid(POTION)).map(|i| i.value), Some(20));
        assert_eq!(w.item_info(bid(GOLD)).map(|i| i.value), Some(1));
        assert_eq!(w.container_info(bid(CHEST)).map(|c| c.items.len()), Some(3));
        assert_eq!(
            crate::settings::float_settings(&w, &["fBarterMax"]),
            [Some(3.3)]
        );
    }
}
