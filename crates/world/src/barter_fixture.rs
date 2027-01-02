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
/// A vendor faction serving from 8 to 20 in [`ROOM`] (`PLVD` in a cell).
pub const SHOP_FACTION: u32 = 0x943;
/// A vendor faction serving through midnight, 22 to 6, within 100 units
/// of [`FENCE_REF`] (`PLVD` near a reference, the radius in `VENV`).
pub const NIGHT_FACTION: u32 = 0x944;
/// A vendor faction serving all day, in a cell that does not exist.
pub const ELSEWHERE_FACTION: u32 = 0x945;
/// Serves anywhere, 8 to 20 (no vendor location).
pub const ROAMING_FACTION: u32 = 0x946;
/// Doubles what the player's scariness is when it intimidates
/// ("Mod Player Intimidation", like the Intimidation perk).
pub const INTIMIDATOR: u32 = 0x962;
/// Halves what a bribe costs ("Mod Bribe Amount").
pub const BRIBER: u32 = 0x963;
/// A trainer of Archery up to 50 (a Journeyman: its `CLAS` teaches skill
/// 2 with a maximum of 50).
pub const ARCHERY_TRAINER: u32 = 0x980;
/// A trainer of Smithing up to 90 (a Master: skill 4, maximum 90).
pub const SMITHING_TRAINER: u32 = 0x981;
/// A class that trains nothing (a maximum of 0).
pub const PLAIN_CLASS: u32 = 0x972;
/// An actor of the plain class.
pub const PLAIN_ACTOR: u32 = 0x982;
/// A global (100) that stands for [`BONUS_GOLD`]'s chance none, like the
/// Master Trader perk's global.
pub const BONUS_GLOBAL: u32 = 0x990;
/// A leveled list of 1000 gold whose chance none is [`BONUS_GLOBAL`].
pub const BONUS_GOLD: u32 = 0x991;
/// A chest holding [`BONUS_GOLD`], placed twice ([`BONUS_REF_A`],
/// [`BONUS_REF_B`]) so a test can fill it under two values of the
/// global.
pub const BONUS_CHEST: u32 = 0x992;
pub const BONUS_REF_A: u32 = 0xA30;
pub const BONUS_REF_B: u32 = 0xA31;
/// A package whose flags say it offers services (`PKDT` 0x1), and one
/// whose do not.
pub const SERVICES_PACKAGE: u32 = 0x9A0;
pub const PLAIN_PACKAGE: u32 = 0x9A1;
/// The game hour global's id in the player's plugin, 0 to 24.
pub const GAME_HOUR: u32 = 0x38;
pub const ROOM: u32 = 0xB00;
pub const MERCHANT_CHEST: u32 = 0xA10;
pub const FENCE_CHEST: u32 = 0xA11;
pub const MERCHANT_REF: u32 = 0xA20;
pub const FENCE_REF: u32 = 0xA21;
/// 50 units from [`FENCE_REF`].
pub const NEARBY_REF: u32 = 0xA22;
/// 500 units from [`FENCE_REF`].
pub const FAR_REF: u32 = 0xA23;
/// The placed [`ARCHERY_TRAINER`], [`SMITHING_TRAINER`] and
/// [`PLAIN_ACTOR`].
pub const ARCHERY_TRAINER_REF: u32 = 0xA24;
pub const SMITHING_TRAINER_REF: u32 = 0xA25;
pub const PLAIN_ACTOR_REF: u32 = 0xA26;

/// Entry points (xEdit's enumeration) and the multiply function.
const EP_MOD_BUY_PRICES: u8 = 8;
const EP_MOD_SELL_PRICES: u8 = 60;
const EP_MOD_PLAYER_INTIMIDATION: u8 = 43;
const EP_MOD_BRIBE_AMOUNT: u8 = 46;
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

/// One node of the Speech tree: `perk` (0: the root) and the node it
/// leads to.
fn speech_node(index: u32, perk: u32, child: Option<u32>) -> Vec<u8> {
    let mut b = sub(b"PNAM", &perk.to_le_bytes());
    b.extend(sub(b"INAM", &index.to_le_bytes()));
    if let Some(c) = child {
        b.extend(sub(b"CNAM", &c.to_le_bytes()));
    }
    b
}

fn placed(id: u32, base: u32, actor: bool) -> Vec<u8> {
    placed_at(id, base, actor, 0.0)
}

/// [`placed`] `x` units along the X axis.
fn placed_at(id: u32, base: u32, actor: bool, x: f32) -> Vec<u8> {
    let mut b = sub(b"NAME", &base.to_le_bytes());
    let mut data = x.to_le_bytes().to_vec();
    data.extend([0u8; 20]);
    b.extend(sub(b"DATA", &data));
    record(if actor { b"ACHR" } else { b"REFR" }, 0, id, &b)
}

/// A vendor faction with hours and a vendor location (`PLVD`: a type, a
/// form and a radius), no chest.
fn serving_faction(
    id: u32,
    edid: &str,
    hours: (u16, u16),
    radius: u16,
    place: Option<(u32, u32)>,
) -> Vec<u8> {
    let mut venv = Vec::new();
    for v in [hours.0, hours.1, radius, 0] {
        venv.extend(v.to_le_bytes());
    }
    venv.extend([0u8; 4]);
    let mut rest = vec![sub(b"DATA", &0x4000u32.to_le_bytes()), sub(b"VENV", &venv)];
    if let Some((kind, value)) = place {
        rest.push(sub(b"PLVD", &le(&[kind, value, 0])));
    }
    rec(b"FACT", id, edid, &rest)
}

/// `Barter.esm`'s bytes.
/// A plugin after [`barter_plugin`] that sets
/// `iTrainingNumAllowedPerLevel` (an engine setting the base game does
/// not store) to `allowed`.
pub fn training_allowed_plugin(allowed: i32) -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    f.extend(group(
        *b"GMST",
        0,
        &setting(0x713, "iTrainingNumAllowedPerLevel", allowed.to_le_bytes()),
    ));
    f
}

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
            // Speech attempts: round numbers the tests can work out.
            setting(0x704, "fBribeCostCurve", 1.0f32.to_le_bytes()),
            setting(0x705, "fBribeScale", 1.0f32.to_le_bytes()),
            setting(0x706, "fBribeSpeechcraftMult", 0.1f32.to_le_bytes()),
            setting(0x707, "fBribeMoralityMult", 1.0f32.to_le_bytes()),
            setting(0x708, "fBribeNPCLevelMult", 2.0f32.to_le_bytes()),
            setting(0x709, "fIntimidateSpeechcraftCurve", 1.0f32.to_le_bytes()),
            setting(
                0x70A,
                "fIntimidateConfidenceMultCowardly",
                1.0f32.to_le_bytes(),
            ),
            setting(
                0x70B,
                "fIntimidateConfidenceMultCautious",
                2.0f32.to_le_bytes(),
            ),
            setting(
                0x70C,
                "fIntimidateConfidenceMultAverage",
                3.0f32.to_le_bytes(),
            ),
            setting(
                0x70D,
                "fIntimidateConfidenceMultBrave",
                4.0f32.to_le_bytes(),
            ),
            setting(
                0x70E,
                "fIntimidateConfidenceMultFoolhardy",
                5.0f32.to_le_bytes(),
            ),
            // Training: the cost of a level is 10 gold per skill level,
            // three times that from 50 and five times from 75.
            setting(0x710, "fTrainingMultCost", 10.0f32.to_le_bytes()),
            setting(0x711, "iTrainingExpertCost", 3i32.to_le_bytes()),
            setting(0x712, "iTrainingMasterCost", 5i32.to_le_bytes()),
        ]
        .concat(),
    ));
    let mut hour = sub(b"EDID", &zstr("GameHour"));
    hour.extend(sub(b"FNAM", b"f"));
    hour.extend(sub(b"FLTV", &12.0f32.to_le_bytes()));
    let mut bonus = sub(b"EDID", &zstr("PerkBonusGlobal"));
    bonus.extend(sub(b"FNAM", b"f"));
    bonus.extend(sub(b"FLTV", &100.0f32.to_le_bytes()));
    f.extend(group(
        *b"GLOB",
        0,
        &[
            record(b"GLOB", 0, GAME_HOUR, &hour),
            record(b"GLOB", 0, BONUS_GLOBAL, &bonus),
        ]
        .concat(),
    ));
    let mut lvlo = 1u16.to_le_bytes().to_vec();
    lvlo.extend([0, 0]);
    lvlo.extend(GOLD.to_le_bytes());
    lvlo.extend(1000u16.to_le_bytes());
    lvlo.extend([0, 0]);
    f.extend(group(
        *b"LVLI",
        0,
        &rec(
            b"LVLI",
            BONUS_GOLD,
            "VendorGoldBonus",
            &[
                sub(b"LVLD", &[0]),
                sub(b"LVLG", &BONUS_GLOBAL.to_le_bytes()),
                sub(b"LVLF", &[0]),
                sub(b"LLCT", &[1]),
                sub(b"LVLO", &lvlo),
            ],
        ),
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
            &[
                sub(b"EDID", &zstr("AVSpeechcraft")),
                sub(b"AVSK", &avsk),
                // The perk tree: node 0 the root, 1 Haggling under it, 2
                // Charmer under Haggling.
                speech_node(0, 0, Some(1)),
                speech_node(1, HAGGLING, Some(2)),
                speech_node(2, CHARMER, None),
            ]
            .concat(),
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
        &[
            rec(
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
            rec(
                b"CONT",
                BONUS_CHEST,
                "BonusChest",
                &[
                    sub(b"CNTO", &le(&[BONUS_GOLD, 1])),
                    sub(b"DATA", &cont_data),
                ],
            ),
        ]
        .concat(),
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
            serving_faction(SHOP_FACTION, "ServicesShop", (8, 20), 0, Some((1, ROOM))),
            serving_faction(
                NIGHT_FACTION,
                "ServicesNight",
                (22, 6),
                100,
                Some((0, FENCE_REF)),
            ),
            serving_faction(
                ELSEWHERE_FACTION,
                "ServicesElsewhere",
                (0, 24),
                0,
                Some((1, 0xB01)),
            ),
            serving_faction(ROAMING_FACTION, "ServicesRoaming", (8, 20), 0, None),
            rec(
                b"FACT",
                OTHER_FACTION,
                "TownFaction",
                &[sub(b"DATA", &0u32.to_le_bytes())],
            ),
        ]
        .concat(),
    ));
    let class = |id: u32, edid: &str, teaches: i8, max: u8| {
        let mut d = vec![0u8; 36];
        d[4] = teaches as u8;
        d[5] = max;
        rec(b"CLAS", id, edid, &[sub(b"DATA", &d)])
    };
    f.extend(group(
        *b"CLAS",
        0,
        &[
            class(0x970, "TrainerArcheryJourneyman", 2, 50),
            class(0x971, "TrainerSmithingMaster", 4, 90),
            // What every other class has: skill 0 and no maximum.
            class(PLAIN_CLASS, "Citizen", 0, 0),
        ]
        .concat(),
    ));
    let classed = |id: u32, edid: &str, class: u32| {
        rec(b"NPC_", id, edid, &[sub(b"CNAM", &class.to_le_bytes())])
    };
    f.extend(group(
        *b"NPC_",
        0,
        &[
            rec(b"NPC_", MERCHANT, "Merchant", &[]),
            rec(b"NPC_", FENCE, "Fence", &[]),
            classed(ARCHERY_TRAINER, "ArcheryTrainer", 0x970),
            classed(SMITHING_TRAINER, "SmithingTrainer", 0x971),
            classed(PLAIN_ACTOR, "PlainActor", PLAIN_CLASS),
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
                INTIMIDATOR,
                "Intimidator",
                true,
                &[entry(EP_MOD_PLAYER_INTIMIDATION, FN_MULTIPLY, 0, 2.0, &[])],
            ),
            perk(
                BRIBER,
                "Briber",
                true,
                &[entry(EP_MOD_BRIBE_AMOUNT, FN_MULTIPLY, 0, 0.5, &[])],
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
    let package = |id: u32, edid: &str, flags: u32| {
        let mut d = flags.to_le_bytes().to_vec();
        d.extend([18, 0, 0, 0, 0, 0, 0, 0]);
        rec(b"PACK", id, edid, &[sub(b"PKDT", &d)])
    };
    f.extend(group(
        *b"PACK",
        0,
        &[
            package(SERVICES_PACKAGE, "Services", 1),
            package(PLAIN_PACKAGE, "Plain", 0),
        ]
        .concat(),
    ));
    let refs = [
        placed(MERCHANT_CHEST, CHEST, false),
        placed(FENCE_CHEST, CHEST, false),
        placed(BONUS_REF_A, BONUS_CHEST, false),
        placed(BONUS_REF_B, BONUS_CHEST, false),
        placed(MERCHANT_REF, MERCHANT, true),
        placed(FENCE_REF, FENCE, true),
        placed_at(NEARBY_REF, MERCHANT, true, 50.0),
        placed_at(FAR_REF, MERCHANT, true, 500.0),
        placed(ARCHERY_TRAINER_REF, ARCHERY_TRAINER, true),
        placed(SMITHING_TRAINER_REF, SMITHING_TRAINER, true),
        placed(PLAIN_ACTOR_REF, PLAIN_ACTOR, true),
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
