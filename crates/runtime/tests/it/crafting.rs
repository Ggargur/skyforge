//! Smithing, alchemy and enchanting in the runtime: recipes and their
//! perks, improving items, learning ingredient effects, mixing potions
//! with the alchemy perks, disenchanting, enchanting, recharging, worn
//! enchantments and the save. Synthetic records shaped after the
//! vanilla ones (one plugin without masters).
use crate::common;

use common::{call, runtime_over, world_of};
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_records::items::SLGM_HOLDS_NPC;
use sky_records::perk::entry_point as ep;
use sky_runtime::Runtime;
use sky_runtime::crafting::CraftingEvent;
use sky_runtime::enchanting::EnchantBlock;
use sky_runtime::form_handle;
use sky_runtime::magic::{HAND_LEFT, HAND_RIGHT};
use sky_runtime::smithing::TemperBlock;
use sky_world::items::ItemType;
use sky_world::perk_fixture as px;

// Keywords (no KYWD records needed).
const KW_FORGE: u32 = 0x900;
const KW_GRINDSTONE: u32 = 0x901;
const KW_WORKBENCH: u32 = 0x902;
const KW_STEEL: u32 = 0x903;
const KW_RESTORE: u32 = 0x904;
const KW_RING: u32 = 0x905;
const KW_DISALLOW: u32 = 0xC27BD;
const KW_REUSABLE: u32 = 0xED2F1;

const INGOT: u32 = 0x800;
const LEATHER: u32 = 0x801;
const SWORD: u32 = 0x810;
const FIRE_SWORD: u32 = 0x811;
const CUIRASS: u32 = 0x812;
const RING: u32 = 0x813;
const FORTIFY_RING: u32 = 0x814;
const NECKLACE: u32 = 0x81F;
const BOUND: u32 = 0x815;

const RECIPE_SWORD: u32 = 0x820;
const TEMPER_SWORD: u32 = 0x821;
const TEMPER_CUIRASS: u32 = 0x822;

const STEEL_PERK: u32 = 0x830;
const PHYSICIAN: u32 = 0x832;
const PURITY: u32 = 0x833;
const EXPERIMENTER: u32 = 0x834;
const ENCHANTER: u32 = 0x835;
const ARCANE: u32 = 0x5218E;

const RESTORE_HEALTH: u32 = 0x840;
const DAMAGE_HEALTH: u32 = 0x841;
const FORTIFY_SMITHING: u32 = 0x842;
const FIRE_DAMAGE: u32 = 0x843;
const FORTIFY_HEALTH: u32 = 0x844;

const BLUE: u32 = 0x850;
const WHEAT: u32 = 0x851;
const NIGHTSHADE: u32 = 0x852;
const MIXED: u32 = 0x853;

const ENCH_FIRE: u32 = 0x860;
const ENCH_FIRE_02: u32 = 0x861;
const ENCH_FORTIFY: u32 = 0x862;

const PETTY: u32 = 0x870;
const PETTY_FILLED: u32 = 0x871;
const GRAND_FILLED: u32 = 0x872;
const STAR: u32 = 0x873;
const STAR_EMPTY: u32 = 0x874;
const DARK_GEM: u32 = 0x875;
const PAINTED_GEM: u32 = 0x876;

const CHEST: u32 = 0x8F0;
const QUEST: u32 = 0x8E0;
const QUEST_OBJECTS: [u32; 5] = [FIRE_SWORD, SWORD, PETTY_FILLED, BLUE, LEATHER];

const POWER_MAGNITUDE: u32 = 0x0020_0000;
const POWER_DURATION: u32 = 0x0040_0000;
const HOSTILE: u32 = 0x1;
const DETRIMENTAL: u32 = 0x4;
const RECOVER: u32 = 0x2;

const AV_HEALTH: i32 = 24;
const AV_SMITHING_MOD: i32 = 100;

fn g(local: u32) -> GlobalFormId {
    GlobalFormId::new(0, local)
}

fn named(sig: &[u8; 4], id: u32, edid: &str, rest: &[Vec<u8>]) -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr(edid));
    b.extend(sub(b"FULL", &zstr(edid)));
    for r in rest {
        b.extend(r);
    }
    record(sig, 0, id, &b)
}

fn value_weight(value: u32, weight: f32) -> Vec<u8> {
    [value.to_le_bytes(), weight.to_le_bytes()].concat()
}

fn mgef(
    id: u32,
    edid: &str,
    flags: u32,
    cost: f32,
    archetype: u32,
    av: i32,
    kw: &[u32],
) -> Vec<u8> {
    let mut d = vec![0u8; 152];
    let mut put = |at: usize, b: [u8; 4]| d[at..at + 4].copy_from_slice(&b);
    put(0, flags.to_le_bytes());
    put(4, cost.to_le_bytes());
    put(12, (-1i32).to_le_bytes());
    put(16, (-1i32).to_le_bytes());
    put(64, archetype.to_le_bytes());
    put(68, av.to_le_bytes());
    put(88, (-1i32).to_le_bytes());
    let body = [
        sub(b"EDID", &zstr(edid)),
        px::keywords(kw),
        sub(b"DATA", &d),
    ]
    .concat();
    record(b"MGEF", 0, id, &body)
}

fn efit(effect: u32, magnitude: f32, duration: u32) -> Vec<u8> {
    let mut d = magnitude.to_le_bytes().to_vec();
    d.extend(0u32.to_le_bytes());
    d.extend(duration.to_le_bytes());
    [sub(b"EFID", &effect.to_le_bytes()), sub(b"EFIT", &d)].concat()
}

fn ingr(id: u32, edid: &str, effects: &[Vec<u8>]) -> Vec<u8> {
    let mut enit = 0i32.to_le_bytes().to_vec();
    enit.extend(0u32.to_le_bytes());
    named(
        b"INGR",
        id,
        edid,
        &[
            sub(b"DATA", &value_weight(2, 0.1)),
            sub(b"ENIT", &enit),
            effects.concat(),
        ],
    )
}

/// `ENIT`: cost, flags, casting, amount, delivery, type, charge time,
/// base enchantment, worn restrictions.
fn ench(id: u32, edid: &str, casting: u32, base: u32, effects: &[Vec<u8>]) -> Vec<u8> {
    let delivery = if casting == 0 { 0u32 } else { 1 };
    let mut d = 0i32.to_le_bytes().to_vec();
    d.extend(0u32.to_le_bytes());
    d.extend(casting.to_le_bytes());
    d.extend(500i32.to_le_bytes());
    d.extend(delivery.to_le_bytes());
    // Enchantment (6), not staff enchantment (12).
    d.extend(6u32.to_le_bytes());
    d.extend(0.0f32.to_le_bytes());
    d.extend(base.to_le_bytes());
    d.extend(0u32.to_le_bytes());
    let body = [
        sub(b"EDID", &zstr(edid)),
        sub(b"ENIT", &d),
        effects.concat(),
    ]
    .concat();
    record(b"ENCH", 0, id, &body)
}

fn weap(id: u32, edid: &str, kw: &[u32], enchantment: Option<u32>) -> Vec<u8> {
    let mut data = value_weight(45, 10.0);
    data.extend(8u16.to_le_bytes());
    let mut dnam = vec![1u8, 0, 0, 0];
    dnam.extend([0u8; 96]);
    let mut rest = vec![px::keywords(kw), sub(b"DATA", &data), sub(b"DNAM", &dnam)];
    if let Some(e) = enchantment {
        rest.push(sub(b"EITM", &e.to_le_bytes()));
        rest.push(sub(b"EAMT", &500u16.to_le_bytes()));
    }
    named(b"WEAP", id, edid, &rest)
}

fn armo(id: u32, edid: &str, slots: u32, kw: &[u32], enchantment: Option<u32>) -> Vec<u8> {
    let mut bod2 = slots.to_le_bytes().to_vec();
    bod2.extend(1u32.to_le_bytes());
    let mut rest = vec![
        px::keywords(kw),
        sub(b"BOD2", &bod2),
        sub(b"DATA", &value_weight(100, 20.0)),
        sub(b"DNAM", &2500i32.to_le_bytes()),
    ];
    if let Some(e) = enchantment {
        rest.push(sub(b"EITM", &e.to_le_bytes()));
    }
    named(b"ARMO", id, edid, &rest)
}

fn slgm(id: u32, edid: &str, soul: u8, capacity: u8, linked: Option<u32>, kw: &[u32]) -> Vec<u8> {
    let mut rest = vec![
        px::keywords(kw),
        sub(b"DATA", &value_weight(10, 0.5)),
        sub(b"SOUL", &[soul]),
        sub(b"SLCP", &[capacity]),
    ];
    if let Some(l) = linked {
        rest.push(sub(b"NAM0", &l.to_le_bytes()));
    }
    named(b"SLGM", id, edid, &rest)
}

/// An empty grand gem with `flags` on its record.
fn flagged_slgm(id: u32, edid: &str, flags: u32) -> Vec<u8> {
    let mut r = slgm(id, edid, 0, 5, None, &[]);
    r[8..12].copy_from_slice(&flags.to_le_bytes());
    r
}

fn cobj(
    id: u32,
    components: &[(u32, i32)],
    conds: &[Vec<u8>],
    created: u32,
    bench: u32,
) -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr(&format!("Recipe{id:X}")));
    b.extend(sub(b"COCT", &(components.len() as u32).to_le_bytes()));
    for &(f, n) in components {
        let mut d = f.to_le_bytes().to_vec();
        d.extend(n.to_le_bytes());
        b.extend(sub(b"CNTO", &d));
    }
    for c in conds {
        b.extend(c);
    }
    b.extend(sub(b"CNAM", &created.to_le_bytes()));
    b.extend(sub(b"BNAM", &bench.to_le_bytes()));
    b.extend(sub(b"NAM1", &1u16.to_le_bytes()));
    record(b"COBJ", 0, id, &b)
}

fn plugin() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    let has_perk = px::ctda(false, 1.0, px::F_HAS_PERK, STEEL_PERK);
    f.extend(group(
        *b"MGEF",
        0,
        &[
            mgef(
                RESTORE_HEALTH,
                "AlchRestoreHealth",
                POWER_MAGNITUDE,
                0.5,
                0,
                AV_HEALTH,
                &[KW_RESTORE],
            ),
            mgef(
                DAMAGE_HEALTH,
                "AlchDamageHealth",
                HOSTILE | DETRIMENTAL | POWER_MAGNITUDE,
                3.0,
                0,
                AV_HEALTH,
                &[],
            ),
            mgef(
                FORTIFY_SMITHING,
                "AlchFortifySmithing",
                RECOVER | POWER_MAGNITUDE | POWER_DURATION,
                0.75,
                0,
                AV_SMITHING_MOD,
                &[],
            ),
            mgef(
                FIRE_DAMAGE,
                "EnchFireDamageFFContact",
                HOSTILE | DETRIMENTAL,
                0.7,
                0,
                AV_HEALTH,
                &[],
            ),
            mgef(
                FORTIFY_HEALTH,
                "EnchFortifyHealthConstantSelf",
                RECOVER,
                0.8,
                0,
                AV_HEALTH,
                &[],
            ),
        ]
        .concat(),
    ));
    f.extend(group(
        *b"INGR",
        0,
        &[
            // Blue Mountain Flower and Wheat share Restore Health and
            // Fortify Smithing; Nightshade and the mix share Damage
            // Health.
            ingr(
                BLUE,
                "BlueMountainFlower",
                &[
                    efit(RESTORE_HEALTH, 5.0, 0),
                    efit(FORTIFY_SMITHING, 1.0, 30),
                ],
            ),
            ingr(
                WHEAT,
                "Wheat",
                &[
                    efit(FORTIFY_SMITHING, 1.0, 60),
                    efit(RESTORE_HEALTH, 4.0, 0),
                ],
            ),
            ingr(NIGHTSHADE, "Nightshade", &[efit(DAMAGE_HEALTH, 2.0, 0)]),
            ingr(
                MIXED,
                "Mixed",
                &[efit(DAMAGE_HEALTH, 1.0, 0), efit(RESTORE_HEALTH, 1.0, 0)],
            ),
        ]
        .concat(),
    ));
    f.extend(group(
        *b"ENCH",
        0,
        &[
            ench(
                ENCH_FIRE,
                "EnchWeaponFireDamage01",
                1,
                0,
                &[efit(FIRE_DAMAGE, 10.0, 0)],
            ),
            ench(
                ENCH_FIRE_02,
                "EnchWeaponFireDamage02",
                1,
                ENCH_FIRE,
                &[efit(FIRE_DAMAGE, 15.0, 0)],
            ),
            ench(
                ENCH_FORTIFY,
                "EnchArmorFortifyHealth01",
                0,
                0,
                &[efit(FORTIFY_HEALTH, 20.0, 0)],
            ),
        ]
        .concat(),
    ));
    f.extend(group(
        *b"MISC",
        0,
        &[
            named(
                b"MISC",
                INGOT,
                "IngotSteel",
                &[sub(b"DATA", &value_weight(20, 1.0))],
            ),
            named(
                b"MISC",
                LEATHER,
                "LeatherStrips",
                &[sub(b"DATA", &value_weight(3, 0.1))],
            ),
        ]
        .concat(),
    ));
    f.extend(group(
        *b"WEAP",
        0,
        &[
            weap(SWORD, "SteelSword", &[KW_STEEL], None),
            weap(
                FIRE_SWORD,
                "SteelSwordFire",
                &[KW_STEEL],
                Some(ENCH_FIRE_02),
            ),
            weap(BOUND, "BoundSword", &[KW_DISALLOW], None),
        ]
        .concat(),
    ));
    f.extend(group(
        *b"ARMO",
        0,
        &[
            armo(CUIRASS, "SteelCuirass", 1 << 2, &[KW_STEEL], None),
            armo(RING, "GoldRing", 1 << 6, &[KW_RING], None),
            armo(
                FORTIFY_RING,
                "GoldRingFortify",
                1 << 6,
                &[KW_RING],
                Some(ENCH_FORTIFY),
            ),
            armo(
                NECKLACE,
                "NecklaceFortify",
                1 << 5,
                &[KW_RING],
                Some(ENCH_FORTIFY),
            ),
        ]
        .concat(),
    ));
    f.extend(group(
        *b"SLGM",
        0,
        &[
            slgm(PETTY, "SoulGemPetty", 0, 1, Some(PETTY_FILLED), &[]),
            slgm(PETTY_FILLED, "SoulGemPettyFilled", 1, 1, None, &[]),
            slgm(GRAND_FILLED, "SoulGemGrandFilled", 5, 5, None, &[]),
            slgm(
                STAR,
                "AzurasStarFilled",
                5,
                5,
                Some(STAR_EMPTY),
                &[KW_REUSABLE],
            ),
            slgm(STAR_EMPTY, "AzurasStar", 0, 5, Some(STAR), &[KW_REUSABLE]),
            // Told apart by the record's flag, not the name.
            flagged_slgm(DARK_GEM, "DarkVessel", SLGM_HOLDS_NPC),
            flagged_slgm(PAINTED_GEM, "SoulGemBlackPaint", 0),
        ]
        .concat(),
    ));
    f.extend(group(
        *b"COBJ",
        0,
        &[
            cobj(
                RECIPE_SWORD,
                &[(INGOT, 2), (LEATHER, 1)],
                std::slice::from_ref(&has_perk),
                SWORD,
                KW_FORGE,
            ),
            cobj(TEMPER_SWORD, &[(INGOT, 1)], &[], SWORD, KW_GRINDSTONE),
            cobj(
                TEMPER_SWORD + 3,
                &[(INGOT, 1)],
                &[],
                FIRE_SWORD,
                KW_GRINDSTONE,
            ),
            cobj(TEMPER_CUIRASS, &[(INGOT, 1)], &[], CUIRASS, KW_WORKBENCH),
        ]
        .concat(),
    ));
    let float = |e: u8, f: u8, v: f32, tabs: &[(u8, Vec<u8>)]| px::entry(e, f, 0, v, tabs);
    f.extend(group(
        *b"PERK",
        0,
        &[
            // Steel Smithing: doubles the improvement of steel items.
            px::perk(
                STEEL_PERK,
                "SteelSmithing",
                true,
                &[float(
                    ep::MOD_TEMPERING_HEALTH,
                    px::FN_MULTIPLY,
                    2.0,
                    &[(1, px::ctda(false, 1.0, px::F_HAS_KEYWORD, KW_STEEL))],
                )],
            ),
            // Physician: restore health potions ×1.25
            // (EPAlchemyEffectHasKeyword).
            px::perk(
                PHYSICIAN,
                "Physician",
                true,
                &[float(
                    ep::MOD_ALCHEMY_EFFECTIVENESS,
                    px::FN_MULTIPLY,
                    1.25,
                    &[(0, px::ctda(false, 1.0, 501, KW_RESTORE))],
                )],
            ),
            px::perk(
                PURITY,
                "Purity",
                true,
                &[float(ep::PURIFY_ALCHEMY_INGREDIENTS, px::FN_SET, 1.0, &[])],
            ),
            px::perk(
                EXPERIMENTER,
                "Experimenter",
                true,
                &[float(
                    ep::MOD_INITIAL_INGREDIENT_EFFECTS_LEARNED,
                    px::FN_SET,
                    4.0,
                    &[],
                )],
            ),
            px::perk(
                ENCHANTER,
                "Enchanter",
                true,
                &[float(ep::MOD_ENCHANTMENT_POWER, px::FN_MULTIPLY, 1.2, &[])],
            ),
            px::perk(ARCANE, "ArcaneBlacksmith", true, &[]),
        ]
        .concat(),
    ));
    // A quest whose Quest Object aliases put one of each in the player.
    let mut quest = [
        sub(b"EDID", &zstr("Objects")),
        sub(b"DNAM", &common::dnam(0)),
        common::alias(0, "Player", b"ALFR", 0x14),
    ]
    .concat();
    for (id, form) in (1u32..).zip(QUEST_OBJECTS) {
        quest.extend(sub(b"ALST", &id.to_le_bytes()));
        quest.extend(sub(b"ALID", &zstr("Object")));
        quest.extend(sub(b"FNAM", &4u32.to_le_bytes()));
        quest.extend(sub(b"ALCO", &form.to_le_bytes()));
        quest.extend(sub(b"ALCA", &0x8000_0000u32.to_le_bytes()));
        quest.extend(sub(b"ALED", &[]));
    }
    f.extend(group(*b"QUST", 0, &record(b"QUST", 0, QUEST, &quest)));
    f
}

fn runtime() -> Runtime {
    runtime_over(world_of(vec![("Crafting.esm", plugin())])).0
}

#[test]
fn recipes_follow_their_perks_and_components() {
    let mut rt = runtime();
    let me = rt.player();
    rt.set_actor_value(me, "smithing", 15.0);
    let forge = [g(KW_FORGE)];
    // Nothing carried: nothing listed.
    assert!(rt.smithing_recipes(&forge).is_empty());
    rt.add_item(me, g(INGOT), 3);
    rt.add_item(me, g(LEATHER), 1);
    // Without Steel Smithing the recipe's condition fails.
    assert!(rt.smithing_recipes(&forge).is_empty());
    rt.add_perk(me, g(STEEL_PERK));
    let list = rt.smithing_recipes(&forge);
    assert_eq!(list.len(), 1);
    let recipe = list[0].clone();
    assert_eq!(recipe.created, g(SWORD));
    assert_eq!(recipe.components, vec![(g(INGOT), 2), (g(LEATHER), 1)]);
    assert!(rt.has_components(&recipe));
    let xp = rt.skill_xp("smithing");
    assert_eq!(rt.craft(&recipe), 1);
    assert_eq!(rt.item_count(me, g(SWORD)), 1);
    assert_eq!(rt.item_count(me, g(INGOT)), 1);
    assert_eq!(rt.item_count(me, g(LEATHER)), 0);
    // 3 × 45^0.65 + 25 through Smithing's use multiplier (1).
    let gained = rt.skill_xp("smithing") - xp;
    assert!(
        (gained - (3.0 * 45f32.powf(0.65) + 25.0)).abs() < 0.01,
        "{gained}"
    );
    // Out of leather: listed (an ingot is carried), not makeable.
    assert!(!rt.has_components(&recipe));
    assert_eq!(rt.craft(&recipe), 0);
    // One sword made; the refusal makes none.
    assert_eq!(rt.query_stat("Weapons Made"), 1);
}

#[test]
fn improving_follows_the_skill_the_perks_and_fortify_smithing() {
    let mut rt = runtime();
    let me = rt.player();
    let grindstone = [g(KW_GRINDSTONE)];
    rt.set_actor_value(me, "smithing", 50.0);
    rt.add_item(me, g(SWORD), 2);
    rt.add_item(me, g(INGOT), 5);
    assert_eq!(rt.temper_items(&grindstone), vec![g(SWORD)]);
    // (50 + 38) × 3 / 103: Superior.
    assert_eq!(rt.temper_quality(g(SWORD)), 2);
    rt.add_perk(me, g(STEEL_PERK));
    // (50 − 13.29) × 2 + 13.29 = 86.71: Exquisite.
    assert_eq!(rt.temper_quality(g(SWORD)), 3);
    assert_eq!(rt.temper(&grindstone, g(SWORD)), Some(3));
    assert_eq!(rt.query_stat("Weapons Improved"), 1);
    assert_eq!(rt.tempered(me, g(SWORD)), vec![3]);
    assert!(rt.skill_xp("smithing") > 0.0);
    // The other sword, then no better.
    assert_eq!(rt.temper(&grindstone, g(SWORD)), Some(3));
    assert_eq!(rt.tempered(me, g(SWORD)), vec![3, 3]);
    assert_eq!(
        rt.can_temper(&grindstone, g(SWORD)),
        Err(TemperBlock::Skill)
    );
    // Fortify Smithing (SmithingMod) through the skill boost perks is
    // a perk too; here a raw +100% doubles again.
    rt.set_actor_value(me, "smithing", 100.0);
    assert_eq!(rt.temper_quality(g(SWORD)), quality(100.0, 2.0));
    // An armor at the grindstone: no recipe.
    rt.add_item(me, g(CUIRASS), 1);
    assert_eq!(
        rt.can_temper(&grindstone, g(CUIRASS)),
        Err(TemperBlock::NoRecipe)
    );
    // An enchanted item needs Arcane Blacksmith.
    rt.add_item(me, g(FIRE_SWORD), 1);
    assert_eq!(
        rt.can_temper(&grindstone, g(FIRE_SWORD)),
        Err(TemperBlock::Enchanted)
    );
    rt.add_perk(me, g(ARCANE));
    assert!(rt.can_temper(&grindstone, g(FIRE_SWORD)).is_ok());
    // Without ingots: no.
    rt.remove_item(me, g(INGOT), 99);
    assert_eq!(
        rt.can_temper(&grindstone, g(FIRE_SWORD)),
        Err(TemperBlock::Components)
    );
    // The improvement goes with the item; the plain one goes first.
    rt.add_item(me, g(SWORD), 1);
    rt.transfer(me, g(CHEST), g(SWORD), 1);
    assert_eq!(rt.tempered(g(CHEST), g(SWORD)), Vec::<u16>::new());
    rt.transfer(me, g(CHEST), g(SWORD), 1);
    assert_eq!(rt.tempered(g(CHEST), g(SWORD)), vec![3]);
    assert_eq!(rt.tempered(me, g(SWORD)), vec![3]);
}

fn quality(skill: f32, mult: f32) -> u16 {
    sky_runtime::smithing::quality_level((skill - 13.29) * mult + 13.29)
}

#[test]
fn eating_teaches_effects_and_experimenter_more() {
    let mut rt = runtime();
    let me = rt.player();
    rt.add_item(me, g(WHEAT), 2);
    assert_eq!(rt.known_effects(g(WHEAT)), 0);
    assert!(rt.eat_ingredient(g(WHEAT)));
    assert_eq!(rt.item_count(me, g(WHEAT)), 1);
    assert_eq!(rt.known_effects(g(WHEAT)), 0b01);
    assert_eq!(
        rt.take_crafting_events(),
        vec![CraftingEvent::EffectLearned {
            ingredient: g(WHEAT),
            effect: g(FORTIFY_SMITHING),
            eaten: true
        }]
    );
    // Its first effect is on the player.
    assert!(
        rt.active_effects(me)
            .iter()
            .any(|e| e.effect == g(FORTIFY_SMITHING))
    );
    rt.add_perk(me, g(EXPERIMENTER));
    assert!(rt.eat_ingredient(g(WHEAT)));
    assert_eq!(rt.known_effects(g(WHEAT)), 0b11);
    assert!(!rt.eat_ingredient(g(WHEAT)), "none left");
}

#[test]
fn mixing_makes_potions_and_poisons_by_the_formula() {
    let mut rt = runtime();
    let me = rt.player();
    rt.set_actor_value(me, "alchemy", 15.0);
    for i in [BLUE, WHEAT, NIGHTSHADE, MIXED] {
        rt.add_item(me, g(i), 3);
    }
    assert!(rt.mix_plan(&[g(BLUE)]).is_none(), "one ingredient");
    assert!(rt.mix_plan(&[g(BLUE), g(BLUE)]).is_none(), "the same twice");
    assert!(
        rt.mix_plan(&[g(WHEAT), g(NIGHTSHADE)]).is_none(),
        "nothing shared"
    );
    let power = 4.0 * (1.0 + 0.5 * 0.15);
    let plan = rt.mix_plan(&[g(BLUE), g(WHEAT)]).expect("potion");
    assert!(!plan.poison);
    // Restore Health (Blue's 5 is worth more than Wheat's 4) and Fortify
    // Smithing (Wheat's 60 s): the strongest versions, power applied.
    let restore = plan
        .effects
        .iter()
        .find(|e| e.effect == g(RESTORE_HEALTH))
        .unwrap();
    assert_eq!(restore.magnitude, (5.0f32 * power).round());
    let fortify = plan
        .effects
        .iter()
        .find(|e| e.effect == g(FORTIFY_SMITHING))
        .unwrap();
    assert_eq!(fortify.duration, (60.0f32 * power).round() as u32);
    assert_eq!(fortify.magnitude, power.round());
    // Physician on restore health only.
    rt.add_perk(me, g(PHYSICIAN));
    let plan = rt.mix_plan(&[g(BLUE), g(WHEAT)]).unwrap();
    let restore = plan
        .effects
        .iter()
        .find(|e| e.effect == g(RESTORE_HEALTH))
        .unwrap();
    assert_eq!(restore.magnitude, (5.0f32 * power * 1.25).round());
    let fortify = plan
        .effects
        .iter()
        .find(|e| e.effect == g(FORTIFY_SMITHING))
        .unwrap();
    assert_eq!(fortify.magnitude, power.round());
    // Mixing: one of each goes, the effects are learned, a form is made.
    let xp = rt.skill_xp("alchemy");
    let (potion, made) = rt.mix(&[g(BLUE), g(WHEAT)]).expect("mixed");
    assert_eq!(made, 1);
    assert_eq!(rt.item_count(me, potion), 1);
    assert_eq!(rt.item_count(me, g(BLUE)), 2);
    assert_eq!(rt.known_effects(g(BLUE)), 0b11);
    assert_eq!(rt.known_effects(g(WHEAT)), 0b11);
    assert!(rt.skill_xp("alchemy") > xp);
    let info = rt.item_info(potion).expect("info");
    assert_eq!(info.kind, ItemType::Potion);
    assert_eq!(info.weight, 0.5);
    assert_eq!(info.value as u32, plan.value);
    let item = rt.magic_item(potion).expect("magic");
    assert_eq!(item.effects.len(), 2);
    // The same again stacks.
    let (again, _) = rt.mix(&[g(BLUE), g(WHEAT)]).unwrap();
    assert_eq!(again, potion);
    assert_eq!(rt.item_count(me, potion), 2);
    // A poison: the costliest effect is hostile.
    let plan = rt.mix_plan(&[g(NIGHTSHADE), g(MIXED)]).unwrap();
    assert!(plan.poison);
    assert_eq!(plan.name_effect, g(DAMAGE_HEALTH));
    let (poison, _) = rt.mix(&[g(NIGHTSHADE), g(MIXED)]).unwrap();
    assert_eq!(rt.item_info(poison).unwrap().kind, ItemType::Poison);
    assert_eq!(rt.query_stat("Potions Mixed"), 2);
    assert_eq!(rt.query_stat("Poisons Mixed"), 1);
    // Damage Health and Restore Health together: a poison with both,
    // until Purity takes the restore out.
    let plan = rt.mix_plan(&[g(BLUE), g(NIGHTSHADE), g(MIXED)]).unwrap();
    assert!(plan.poison);
    assert_eq!(plan.effects.len(), 2);
    rt.add_perk(me, g(PURITY));
    let plan = rt.mix_plan(&[g(BLUE), g(NIGHTSHADE), g(MIXED)]).unwrap();
    assert_eq!(plan.effects.len(), 1);
    assert_eq!(plan.effects[0].effect, g(DAMAGE_HEALTH));
}

#[test]
fn disenchanting_teaches_the_base_enchantment() {
    let mut rt = runtime();
    let me = rt.player();
    rt.add_item(me, g(FIRE_SWORD), 2);
    rt.add_item(me, g(BOUND), 1);
    assert_eq!(rt.can_disenchant(g(SWORD)), Err(EnchantBlock::NoItem));
    assert_eq!(rt.can_disenchant(g(FIRE_SWORD)), Ok(g(ENCH_FIRE)));
    assert_eq!(rt.disenchant(g(FIRE_SWORD)), Ok(g(ENCH_FIRE)));
    assert_eq!(rt.item_count(me, g(FIRE_SWORD)), 1);
    assert_eq!(rt.known_enchantments(), vec![g(ENCH_FIRE)]);
    assert_eq!(
        rt.take_crafting_events(),
        vec![CraftingEvent::EnchantmentLearned {
            enchantment: g(ENCH_FIRE),
            item: g(FIRE_SWORD)
        }]
    );
    assert_eq!(rt.disenchant(g(FIRE_SWORD)), Err(EnchantBlock::Known));
    assert_eq!(rt.can_disenchant(g(BOUND)), Err(EnchantBlock::NotEnchanted));
}

/// A trapped soul stays on the empty gem's stack (one entry per filled
/// gem): the gem then enchants with it, the plain gems leave the stack
/// first, and a filled one carries its soul where it goes.
#[test]
fn trapped_souls_stay_on_the_gem() {
    let mut rt = runtime();
    let me = rt.player();
    rt.set_actor_value(me, "enchanting", 15.0);
    rt.add_item(me, g(FIRE_SWORD), 1);
    let fire = rt.disenchant(g(FIRE_SWORD)).unwrap();
    rt.add_item(me, g(PETTY), 3);
    assert_eq!(rt.soul_in(g(PETTY)), 0);
    // A level-1 creature's soul is petty.
    assert_eq!(rt.soul_of(g(CHEST)), (1, false));
    assert!(rt.trap_soul(me, g(CHEST)));
    assert_eq!(rt.tempered(me, g(PETTY)), vec![1]);
    // One body, one soul: a second Soul Trap at its death fills nothing.
    assert!(!rt.trap_soul(me, g(CHEST)));
    assert_eq!(rt.tempered(me, g(PETTY)), vec![1]);
    assert_eq!(rt.soul_in(g(PETTY)), 1);
    assert!(
        rt.take_crafting_events()
            .contains(&CraftingEvent::SoulCaptured { gem: g(PETTY) })
    );
    // An empty gem goes first; then the filled one, with its soul.
    rt.transfer(me, g(CHEST), g(PETTY), 1);
    assert_eq!(rt.tempered(me, g(PETTY)), vec![1]);
    assert!(rt.tempered(g(CHEST), g(PETTY)).is_empty());
    rt.add_item(me, g(SWORD), 1);
    rt.enchant(g(SWORD), &[fire], g(PETTY), 1.0, "").unwrap();
    assert_eq!(rt.item_count(me, g(PETTY)), 1);
    assert!(rt.tempered(me, g(PETTY)).is_empty());
    assert_eq!(rt.soul_in(g(PETTY)), 0);
    // Two filled, all gems full: no more room (other bodies: the ids
    // stand for level-1 creatures).
    assert!(rt.trap_soul(me, g(0x8F1)));
    assert!(!rt.trap_soul(me, g(0x8F2)), "no empty gem left");
}

#[test]
fn enchanting_weapons_and_apparel_and_recharging() {
    let mut rt = runtime();
    let me = rt.player();
    rt.set_actor_value(me, "enchanting", 15.0);
    rt.add_item(me, g(FIRE_SWORD), 1);
    rt.add_item(me, g(FORTIFY_RING), 1);
    rt.disenchant(g(FIRE_SWORD)).unwrap();
    rt.disenchant(g(FORTIFY_RING)).unwrap();
    rt.add_item(me, g(SWORD), 1);
    rt.add_item(me, g(CUIRASS), 1);
    rt.add_item(me, g(BOUND), 1);
    rt.add_item(me, g(PETTY_FILLED), 3);
    rt.add_item(me, g(GRAND_FILLED), 1);
    rt.add_item(me, g(STAR), 1);
    let fire = g(ENCH_FIRE);
    let fortify = g(ENCH_FORTIFY);
    // What goes where.
    assert!(rt.enchantment_fits(fire, g(SWORD)));
    assert!(!rt.enchantment_fits(fire, g(CUIRASS)));
    assert!(rt.enchantment_fits(fortify, g(CUIRASS)));
    assert_eq!(
        rt.enchant_plan(g(CUIRASS), &[fire], g(PETTY_FILLED), 1.0),
        Err(EnchantBlock::Incompatible)
    );
    assert_eq!(
        rt.enchant_plan(g(BOUND), &[fire], g(PETTY_FILLED), 1.0),
        Err(EnchantBlock::Disallowed)
    );
    assert_eq!(
        rt.enchant_plan(g(SWORD), &[fire, fortify], g(PETTY_FILLED), 1.0),
        Err(EnchantBlock::Enchantments)
    );
    assert_eq!(
        rt.enchant_plan(g(SWORD), &[fire], g(PETTY), 1.0),
        Err(EnchantBlock::Gem)
    );
    // A weapon: the soul gives the charge, not the strength.
    let mult = sky_runtime::enchanting::skill_mult(15.0);
    let plan = rt
        .enchant_plan(g(SWORD), &[fire], g(PETTY_FILLED), 1.0)
        .unwrap();
    assert!(plan.weapon);
    assert_eq!(plan.effects[0].magnitude, (10.0 * mult).floor());
    assert_eq!(plan.charge, 250);
    // The ^1.1 once, on the magnitude chosen.
    let base_cost = (0.7f32 * 10f32.powf(1.1)).floor();
    let per_hit = sky_runtime::enchanting::charge_per_use(base_cost, 15.0);
    assert!(
        (plan.cost - per_hit).abs() < 1e-3,
        "{} {per_hit}",
        plan.cost
    );
    assert_eq!(plan.uses, (250.0 / per_hit).floor() as u32);
    // Half strength costs less.
    let half = rt
        .enchant_plan(g(SWORD), &[fire], g(PETTY_FILLED), 0.5)
        .unwrap();
    assert_eq!(half.effects[0].magnitude, 5.0);
    let half_cost = (0.7f32 * 5f32.powf(1.1)).floor();
    assert!(
        (half.cost - sky_runtime::enchanting::charge_per_use(half_cost, 15.0)).abs() < 1e-3,
        "{}",
        half.cost
    );
    // Apparel: the soul scales the strength; Enchanter too.
    let petty = rt
        .enchant_plan(g(CUIRASS), &[fortify], g(PETTY_FILLED), 1.0)
        .unwrap();
    assert_eq!(petty.effects[0].magnitude, (20.0 / 12.0 * mult).floor());
    let grand = rt
        .enchant_plan(g(CUIRASS), &[fortify], g(GRAND_FILLED), 1.0)
        .unwrap();
    assert_eq!(grand.effects[0].magnitude, (20.0 * mult).floor());
    rt.add_perk(me, g(ENCHANTER));
    let grand = rt
        .enchant_plan(g(CUIRASS), &[fortify], g(GRAND_FILLED), 1.0)
        .unwrap();
    assert_eq!(grand.effects[0].magnitude, (20.0 * mult * 1.2).floor());

    // Enchanting the sword makes a new item.
    rt.take_skill_ups();
    let new = rt
        .enchant(g(SWORD), &[fire], g(PETTY_FILLED), 1.0, "Flame Blade")
        .unwrap();
    assert_eq!(rt.item_count(me, g(SWORD)), 0);
    assert_eq!(rt.item_count(me, g(PETTY_FILLED)), 2);
    assert_eq!(rt.item_count(me, new), 1);
    // 900 experience for one item: Enchanting goes up.
    assert!(rt.take_skill_ups().iter().any(|u| u.skill == "enchanting"));
    let made = rt.created_item(new).unwrap();
    assert_eq!(made.base, g(SWORD));
    assert_eq!(made.name, "Flame Blade");
    assert_eq!(rt.base_item(new), g(SWORD));
    let info = rt.item_info(new).unwrap();
    assert_eq!(info.kind, ItemType::Weapon);
    assert_eq!(info.charge, 250);
    assert!(info.value > 45);
    let ench = info.enchantment.unwrap();
    let m = rt.magic_item(ench).unwrap();
    assert_eq!(m.base_cost(), plan.cost);
    // Enchanter came since the plan: ×1.2.
    assert_eq!(m.effects[0].magnitude, (10.0 * mult * 1.2).floor());
    // It cannot be enchanted again, nor disenchanted.
    assert_eq!(
        rt.enchant_plan(new, &[fire], g(PETTY_FILLED), 1.0),
        Err(EnchantBlock::Enchanted)
    );
    assert_eq!(rt.can_disenchant(new), Err(EnchantBlock::Disallowed));

    // Recharging: what a hit used comes back.
    assert!(rt.rechargeable().is_empty());
    assert!(rt.use_charge(me, new, 250.0, 100.0));
    assert_eq!(rt.rechargeable(), vec![new]);
    let given = rt.recharge(new, g(PETTY_FILLED)).unwrap();
    assert_eq!(given, 100.0);
    assert_eq!(rt.weapon_charge(me, new, 250.0), 250.0);
    assert_eq!(rt.item_count(me, g(PETTY_FILLED)), 1);
    assert!(rt.recharge(new, g(PETTY_FILLED)).is_none(), "full");
    assert_eq!(rt.query_stat("Magic Items Made"), 1);
    assert_eq!(rt.query_stat("Soul Gems Used"), 1);

    // Azura's Star empties instead of going.
    let armor = rt
        .enchant(g(CUIRASS), &[fortify], g(STAR), 1.0, "")
        .unwrap();
    assert_eq!(rt.item_count(me, g(STAR)), 0);
    assert_eq!(rt.item_count(me, g(STAR_EMPTY)), 1);
    // Worn, its enchantment is on the wearer.
    rt.set_equipped(me, armor, true);
    assert!(
        rt.active_effects(me)
            .iter()
            .any(|e| e.effect == g(FORTIFY_HEALTH))
    );
    rt.set_equipped(me, armor, false);
    assert!(
        !rt.active_effects(me)
            .iter()
            .any(|e| e.effect == g(FORTIFY_HEALTH))
    );
}

#[test]
fn worn_enchantments_leave_with_the_item() {
    let mut rt = runtime();
    let me = rt.player();
    let fortified = |rt: &Runtime| {
        rt.active_effects(me)
            .iter()
            .any(|e| e.effect == g(FORTIFY_HEALTH))
    };
    // Removed by a script.
    rt.add_item(me, g(FORTIFY_RING), 1);
    rt.set_equipped(me, g(FORTIFY_RING), true);
    assert!(fortified(&rt));
    rt.remove_item(me, g(FORTIFY_RING), 1);
    assert!(!fortified(&rt), "removed, its enchantment goes");
    // Given away.
    rt.add_item(me, g(FORTIFY_RING), 1);
    rt.set_equipped(me, g(FORTIFY_RING), true);
    assert!(fortified(&rt));
    rt.transfer(me, g(CHEST), g(FORTIFY_RING), 1);
    assert!(!fortified(&rt), "given away, its enchantment goes");
    // One of two gone: the other is still worn.
    rt.add_item(me, g(FORTIFY_RING), 2);
    rt.set_equipped(me, g(FORTIFY_RING), true);
    rt.remove_item(me, g(FORTIFY_RING), 1);
    assert!(fortified(&rt));
}

#[test]
fn what_was_made_and_learned_is_saved() {
    let world = world_of(vec![("Crafting.esm", plugin())]);
    let (mut rt, _) = runtime_over(world.clone());
    let me = rt.player();
    rt.set_actor_value(me, "smithing", 50.0);
    for i in [BLUE, WHEAT] {
        rt.add_item(me, g(i), 2);
    }
    rt.add_item(me, g(FIRE_SWORD), 1);
    rt.add_item(me, g(SWORD), 2);
    rt.add_item(me, g(INGOT), 1);
    rt.add_item(me, g(PETTY_FILLED), 1);
    let (potion, _) = rt.mix(&[g(BLUE), g(WHEAT)]).unwrap();
    rt.disenchant(g(FIRE_SWORD)).unwrap();
    rt.temper(&[g(KW_GRINDSTONE)], g(SWORD)).unwrap();
    let blade = rt
        .enchant(g(SWORD), &[g(ENCH_FIRE)], g(PETTY_FILLED), 1.0, "Blade")
        .unwrap();
    let snap = rt.snapshot();
    let (mut other, _) = runtime_over(world);
    other.restore(&snap);
    assert_eq!(other.known_effects(g(BLUE)), 0b11);
    assert_eq!(other.known_enchantments(), vec![g(ENCH_FIRE)]);
    assert_eq!(other.item_count(me, potion), 1);
    assert_eq!(other.magic_item(potion).unwrap().effects.len(), 2);
    assert_eq!(other.created_item(blade).unwrap().name, "Blade");
    let ench = other.item_info(blade).unwrap().enchantment.unwrap();
    assert!(other.magic_item(ench).is_some());
    // The plain sword was enchanted, the improved one kept.
    assert_eq!(other.tempered(me, g(SWORD)), vec![2]);
    // New forms do not reuse the saved ids.
    other.add_item(me, g(BLUE), 1);
    other.add_item(me, g(MIXED), 1);
    let (next, _) = other.mix(&[g(BLUE), g(MIXED)]).unwrap();
    assert!(next.local_id() > blade.local_id());
}

/// The slider of a weapon's enchantment runs over the strongest effect's
/// magnitude from 1 to what the skill allows; a lower strength costs
/// less charge per hit, so the gem pays more of them. Apparel has none.
#[test]
fn the_slider_trades_magnitude_for_charges() {
    use sky_runtime::enchanting::slider_power;
    let mut rt = runtime();
    let me = rt.player();
    rt.set_actor_value(me, "enchanting", 15.0);
    rt.add_item(me, g(FIRE_SWORD), 1);
    rt.add_item(me, g(FORTIFY_RING), 1);
    rt.disenchant(g(FIRE_SWORD)).unwrap();
    rt.disenchant(g(FORTIFY_RING)).unwrap();
    rt.add_item(me, g(SWORD), 1);
    rt.add_item(me, g(CUIRASS), 1);
    rt.add_item(me, g(GRAND_FILLED), 2);
    let fire = [g(ENCH_FIRE)];
    let full = rt
        .enchant_plan(g(SWORD), &fire, g(GRAND_FILLED), 1.0)
        .unwrap();
    let (min, max) = full.slider.expect("a weapon's slider");
    assert_eq!(min, 1);
    assert_eq!(f64::from(max), f64::from(full.effects[0].magnitude));
    // Apparel's strength comes from the soul: nothing to choose.
    let ring = rt
        .enchant_plan(g(CUIRASS), &[g(ENCH_FORTIFY)], g(GRAND_FILLED), 1.0)
        .unwrap();
    assert_eq!(ring.slider, None);
    // Each stop of the slider is the magnitude it says, and the weaker,
    // the cheaper a hit and the more hits the gem holds.
    let mut last: Option<(f32, u32)> = None;
    for v in (min..=max).rev() {
        let p = rt
            .enchant_plan(g(SWORD), &fire, g(GRAND_FILLED), slider_power(v, max))
            .unwrap();
        assert_eq!(p.effects[0].magnitude, v as f32, "stop {v} of {max}");
        assert_eq!(p.charge, full.charge, "the gem's charge does not change");
        if let Some((cost, uses)) = last {
            assert!(p.cost <= cost && p.uses >= uses, "stop {v}");
        }
        last = Some((p.cost, p.uses));
    }
    assert!(last.unwrap().1 > full.uses, "the weakest holds more hits");
    // A made item has the magnitude of the stop chosen.
    let made = rt
        .enchant(g(SWORD), &fire, g(GRAND_FILLED), slider_power(3, max), "")
        .unwrap();
    let ench = rt.item_info(made).unwrap().enchantment.unwrap();
    assert_eq!(rt.magic_item(ench).unwrap().effects[0].magnitude, 3.0);
    // A stop outside the slider is held to it.
    assert_eq!(slider_power(0, 10), 0.0);
    assert_eq!(slider_power(99, 10), 1.0);
    assert_eq!(slider_power(5, 0), 1.0);
}

/// The name the player types is kept without control characters, spaces
/// at the ends and what passes the limit; an empty one is the base's.
#[test]
fn the_name_the_player_gives_is_cleaned_and_saved() {
    use sky_runtime::enchanting::{MAX_NAME_CHARS, clean_name};
    assert_eq!(clean_name("  Flame\nBlade\t "), "FlameBlade");
    assert_eq!(clean_name("\n\u{7}"), "");
    assert_eq!(clean_name("Lâmina de Fogo"), "Lâmina de Fogo");
    let long = "x".repeat(MAX_NAME_CHARS + 30);
    assert_eq!(MAX_NAME_CHARS, 32, "UESP \"Skyrim:Enchanting\"");
    assert_eq!(clean_name(&long).chars().count(), MAX_NAME_CHARS);
    // Four-byte characters at the limit stay within what a save takes.
    let wide = "𝔸".repeat(MAX_NAME_CHARS + 30);
    assert!(clean_name(&wide).len() <= 1024);

    let world = world_of(vec![("Crafting.esm", plugin())]);
    let (mut rt, _) = runtime_over(world.clone());
    let me = rt.player();
    rt.set_actor_value(me, "enchanting", 15.0);
    rt.add_item(me, g(FIRE_SWORD), 1);
    rt.disenchant(g(FIRE_SWORD)).unwrap();
    rt.add_item(me, g(SWORD), 3);
    rt.add_item(me, g(PETTY_FILLED), 3);
    let fire = [g(ENCH_FIRE)];
    let named = rt
        .enchant(g(SWORD), &fire, g(PETTY_FILLED), 1.0, " Lâmina\n de Fogo ")
        .unwrap();
    let plain = rt
        .enchant(g(SWORD), &fire, g(PETTY_FILLED), 1.0, "  \n ")
        .unwrap();
    assert_eq!(rt.created_item(named).unwrap().name, "Lâmina de Fogo");
    assert_eq!(rt.created_item(plain).unwrap().name, "");
    let snap = rt.snapshot();
    let (mut other, _) = runtime_over(world);
    other.restore(&snap);
    assert_eq!(other.created_item(named).unwrap().name, "Lâmina de Fogo");
    assert_eq!(other.created_item(plain).unwrap().name, "");
}

/// The base's own name stays the base's, also one longer than the player
/// may type.
#[test]
fn a_name_left_as_the_bases_is_not_kept_as_the_players() {
    use sky_runtime::enchanting::{MAX_NAME_CHARS, clean_name, given_name};
    let long = "Shadowed Boiled Netch Leather Armor";
    assert!(long.len() > MAX_NAME_CHARS);
    assert_eq!(given_name("Iron Sword", "Iron Sword"), "");
    assert_eq!(given_name(long, long), "");
    assert_eq!(given_name(&long[..MAX_NAME_CHARS], long), "");
    assert_eq!(given_name("Night Coat", long), "Night Coat");
    // A cut that ends at a space is trimmed, so a load changes nothing.
    let spaced = format!("{} tail", "x".repeat(MAX_NAME_CHARS - 1));
    let kept = clean_name(&spaced);
    assert_eq!(kept, "x".repeat(MAX_NAME_CHARS - 1));
    assert_eq!(given_name(&kept, &spaced), "");
}

/// A save written by hand (or by another build) may hold a name no menu
/// would let the player type: it comes back cleaned.
#[test]
fn a_hostile_name_in_a_save_comes_back_cleaned() {
    use sky_runtime::CREATED_PLUGIN;
    use sky_runtime::crafting::CreatedItem;
    use sky_runtime::enchanting::MAX_NAME_CHARS;
    let mut rt = runtime();
    let made = |n| GlobalFormId::new(CREATED_PLUGIN, n);
    let item = |id, name: &str| CreatedItem {
        id,
        base: g(SWORD),
        enchantment: g(ENCH_FIRE),
        charge: 0,
        name: name.into(),
        value: 1,
    };
    let mut snap = rt.snapshot();
    snap.crafting.items = vec![
        item(made(0x900), "Two\nLines\u{7}"),
        item(made(0x901), &"y".repeat(250)),
        item(made(0x902), "Plain"),
    ];
    rt.restore(&snap);
    assert_eq!(rt.created_item(made(0x900)).unwrap().name, "TwoLines");
    assert_eq!(
        rt.created_item(made(0x901)).unwrap().name.chars().count(),
        MAX_NAME_CHARS
    );
    assert_eq!(rt.created_item(made(0x902)).unwrap().name, "Plain");
}

#[test]
fn an_item_made_from_a_made_form_is_not_restored() {
    use sky_runtime::CREATED_PLUGIN;
    use sky_runtime::crafting::CreatedItem;
    let mut rt = runtime();
    let made = |n| GlobalFormId::new(CREATED_PLUGIN, n);
    let item = |id, base| CreatedItem {
        id,
        base,
        enchantment: g(ENCH_FORTIFY),
        charge: 0,
        name: String::new(),
        value: 1,
    };
    let mut snap = rt.snapshot();
    snap.crafting.items = vec![
        item(made(0x900), made(0x900)),
        item(made(0x901), made(0x902)),
        item(made(0x902), made(0x901)),
        item(made(0x903), g(CUIRASS)),
    ];
    rt.restore(&snap);
    for n in [0x900, 0x901, 0x902] {
        assert!(rt.created_item(made(n)).is_none(), "{n:#x}");
        assert_eq!(rt.base_item(made(n)), made(n));
    }
    assert_eq!(rt.base_item(made(0x903)), g(CUIRASS));
}

#[test]
fn a_weapon_given_away_takes_its_used_charge() {
    let mut rt = runtime();
    let me = rt.player();
    rt.add_item(me, g(FIRE_SWORD), 1);
    assert!(rt.use_charge(me, g(FIRE_SWORD), 100.0, 90.0));
    rt.transfer(me, g(CHEST), g(FIRE_SWORD), 1);
    assert_eq!(rt.weapon_charge(g(CHEST), g(FIRE_SWORD), 100.0), 10.0);
    rt.add_item(me, g(FIRE_SWORD), 1);
    assert_eq!(rt.weapon_charge(me, g(FIRE_SWORD), 100.0), 100.0);
    // With one of its own already, the chest's stays its own.
    rt.transfer(me, g(CHEST), g(FIRE_SWORD), 1);
    assert_eq!(rt.weapon_charge(g(CHEST), g(FIRE_SWORD), 100.0), 10.0);
}

#[test]
fn a_dropped_weapon_keeps_its_improvement_and_charge_on_the_ground() {
    let mut rt = runtime();
    let me = rt.player();
    rt.add_item(me, g(FIRE_SWORD), 1);
    let mut snap = rt.snapshot();
    snap.crafting.tempered.push((me, g(FIRE_SWORD), vec![3]));
    rt.restore(&snap);
    assert!(rt.use_charge(me, g(FIRE_SWORD), 100.0, 90.0));
    let dropped = rt.drop_item(me, g(FIRE_SWORD), 1).expect("dropped");
    // Another one of the form is plain and full.
    rt.add_item(me, g(FIRE_SWORD), 1);
    assert_eq!(rt.best_temper(me, g(FIRE_SWORD)), 0);
    assert_eq!(rt.weapon_charge(me, g(FIRE_SWORD), 100.0), 100.0);
    rt.remove_item(me, g(FIRE_SWORD), 1);
    // What lies there is saved.
    let snap = rt.snapshot();
    assert_eq!(snap.items.dropped, [(dropped, vec![copy(3, 90.0)])]);
    let mut later = runtime();
    later.restore(&snap);
    later.pick_up(dropped, me).expect("picked up");
    assert_eq!(later.best_temper(me, g(FIRE_SWORD)), 3);
    assert_eq!(later.weapon_charge(me, g(FIRE_SWORD), 100.0), 10.0);
    assert!(later.snapshot().items.dropped.is_empty());
}

#[test]
fn two_items_of_one_enchantment_add_up() {
    let mut rt = runtime();
    let me = rt.player();
    let fortified = |rt: &Runtime| -> f32 {
        rt.active_effects(me)
            .iter()
            .filter(|e| e.effect == g(FORTIFY_HEALTH))
            .map(|e| e.magnitude)
            .sum()
    };
    rt.add_item(me, g(FORTIFY_RING), 1);
    rt.set_equipped(me, g(FORTIFY_RING), true);
    let one = fortified(&rt);
    rt.add_item(me, g(NECKLACE), 1);
    rt.set_equipped(me, g(NECKLACE), true);
    assert!(one > 0.0);
    assert_eq!(fortified(&rt), 2.0 * one);
    let snap = rt.snapshot();
    assert_eq!(snap.crafting.worn[0].1.len(), 2, "each item's");
    rt.set_equipped(me, g(FORTIFY_RING), false);
    assert_eq!(fortified(&rt), one);
}

#[test]
fn a_transfer_of_nothing_improves_nothing() {
    let mut rt = runtime();
    let me = rt.player();
    rt.add_item(me, g(CUIRASS), 1);
    rt.add_item(me, g(FIRE_SWORD), 1);
    let mut snap = rt.snapshot();
    snap.crafting.tempered.push((me, g(CUIRASS), vec![6]));
    rt.restore(&snap);
    // An improved item goes for good, then a chest is asked for a sword
    // it does not have.
    rt.remove_item(me, g(CUIRASS), 1);
    assert_eq!(rt.transfer(g(CHEST), me, g(FIRE_SWORD), 1), 0);
    assert_eq!(rt.best_temper(me, g(FIRE_SWORD)), 0);
}

fn copy(quality: u16, used: f32) -> sky_runtime::ItemCopy {
    sky_runtime::ItemCopy { quality, used }
}

/// The player with two fire swords, one in each hand, `left` and `right`
/// of their 100 charges used.
fn two_swords(left: f32, right: f32) -> Runtime {
    let mut rt = runtime();
    let me = rt.player();
    rt.add_item(me, g(FIRE_SWORD), 2);
    assert!(rt.set_hand(me, HAND_RIGHT, Some(g(FIRE_SWORD))));
    assert!(rt.set_hand(me, HAND_LEFT, Some(g(FIRE_SWORD))));
    assert!(rt.use_hand_charge(me, HAND_LEFT, g(FIRE_SWORD), 100.0, left));
    assert!(rt.use_hand_charge(me, HAND_RIGHT, g(FIRE_SWORD), 100.0, right));
    rt
}

/// What the player's hands have left, left and right.
fn charges(rt: &Runtime) -> [f32; 2] {
    let me = rt.player();
    [HAND_LEFT, HAND_RIGHT].map(|h| rt.hand_charge(me, h, g(FIRE_SWORD), 100.0))
}

#[test]
fn each_hand_has_the_charge_of_its_own_copy() {
    let mut rt = two_swords(30.0, 90.0);
    let me = rt.player();
    assert_eq!(charges(&rt), [70.0, 10.0]);
    // Out of the right hand, the left one keeps its copy; back in, too.
    rt.set_hand(me, HAND_RIGHT, None);
    assert_eq!(charges(&rt)[HAND_LEFT], 70.0);
    rt.set_hand(me, HAND_RIGHT, Some(g(FIRE_SWORD)));
    assert_eq!(charges(&rt), [70.0, 10.0]);
    // And the right one while the left is empty.
    rt.set_hand(me, HAND_LEFT, None);
    assert_eq!(charges(&rt)[HAND_RIGHT], 10.0);
    rt.set_hand(me, HAND_LEFT, Some(g(FIRE_SWORD)));
    assert_eq!(charges(&rt), [70.0, 10.0]);
    // Saved and loaded, each stays in its hand.
    let snap = rt.snapshot();
    let mut later = runtime();
    later.restore(&snap);
    assert_eq!(charges(&later), [70.0, 10.0]);
}

#[test]
fn a_copy_given_away_dropped_or_removed_takes_its_own_charge() {
    // One of the two goes: the left one, the right hand keeps its own.
    let mut rt = two_swords(30.0, 90.0);
    let me = rt.player();
    rt.transfer(me, g(CHEST), g(FIRE_SWORD), 1);
    assert_eq!(rt.weapon_charge(me, g(FIRE_SWORD), 100.0), 10.0);
    assert_eq!(rt.weapon_charge(g(CHEST), g(FIRE_SWORD), 100.0), 70.0);
    // Back again, it is not the one the right hand holds.
    rt.transfer(g(CHEST), me, g(FIRE_SWORD), 1);
    rt.set_hand(me, HAND_LEFT, Some(g(FIRE_SWORD)));
    assert_eq!(charges(&rt), [70.0, 10.0]);
    // Dropped and picked up.
    let dropped = rt.drop_item(me, g(FIRE_SWORD), 1).expect("dropped");
    assert_eq!(
        rt.snapshot().items.dropped,
        [(dropped, vec![copy(0, 30.0)])]
    );
    rt.pick_up(dropped, me).expect("picked up");
    rt.set_hand(me, HAND_LEFT, Some(g(FIRE_SWORD)));
    assert_eq!(charges(&rt), [70.0, 10.0]);
    // Both to a container that has a full one, and back.
    rt.add_item(g(CHEST), g(FIRE_SWORD), 1);
    rt.transfer(me, g(CHEST), g(FIRE_SWORD), 2);
    let saved = rt.snapshot().crafting.copies;
    let chest = [copy(0, 90.0), copy(0, 30.0)].to_vec();
    assert_eq!(saved, [(g(CHEST), g(FIRE_SWORD), chest)]);
    // A full one leaves first, the used ones stay.
    assert_eq!(rt.remove_item(g(CHEST), g(FIRE_SWORD), 1), 1);
    assert_eq!(rt.snapshot().crafting.copies, saved);
}

#[test]
fn a_quality_and_a_charge_stay_on_one_copy() {
    let mut rt = runtime();
    let me = rt.player();
    rt.add_item(me, g(FIRE_SWORD), 2);
    let mut snap = rt.snapshot();
    let list = vec![copy(1, 60.0), copy(4, 20.0)];
    snap.crafting.copies.push((me, g(FIRE_SWORD), list));
    rt.restore(&snap);
    // Held nowhere, the best one is next in hand.
    rt.set_hand(me, HAND_RIGHT, Some(g(FIRE_SWORD)));
    assert_eq!(rt.weapon_charge(me, g(FIRE_SWORD), 100.0), 80.0);
    // The worst one leaves first, whole.
    rt.transfer(me, g(CHEST), g(FIRE_SWORD), 1);
    assert_eq!(rt.tempered(g(CHEST), g(FIRE_SWORD)), vec![1]);
    assert_eq!(rt.weapon_charge(g(CHEST), g(FIRE_SWORD), 100.0), 40.0);
    assert_eq!(rt.tempered(me, g(FIRE_SWORD)), vec![4]);
}

#[test]
fn recharging_fills_the_most_used_copy() {
    let mut rt = two_swords(30.0, 90.0);
    let me = rt.player();
    rt.add_item(me, g(PETTY_FILLED), 2);
    assert_eq!(rt.rechargeable(), vec![g(FIRE_SWORD)]);
    rt.recharge(g(FIRE_SWORD), g(PETTY_FILLED))
        .expect("charged");
    assert_eq!(charges(&rt), [70.0, 100.0]);
    rt.recharge(g(FIRE_SWORD), g(PETTY_FILLED))
        .expect("charged");
    assert_eq!(charges(&rt), [100.0, 100.0]);
    assert!(rt.rechargeable().is_empty());
}

#[test]
fn a_save_from_before_the_copies_gives_its_charge_to_the_worn_one() {
    let mut rt = two_swords(0.0, 0.0);
    let me = rt.player();
    let mut snap = rt.snapshot();
    snap.crafting.tempered.push((me, g(FIRE_SWORD), vec![3]));
    snap.magic.charges.push((me, g(FIRE_SWORD), 40.0));
    // What is not carried has none.
    snap.magic.charges.push((g(CHEST), g(FIRE_SWORD), 40.0));
    rt.restore(&snap);
    assert_eq!(charges(&rt), [100.0, 60.0]);
    let now = rt.snapshot();
    assert_eq!(
        now.crafting.copies,
        [(me, g(FIRE_SWORD), vec![copy(3, 40.0)])]
    );
    assert!(now.crafting.tempered.is_empty() && now.magic.charges.is_empty());
}

#[test]
fn a_weapon_put_down_for_another_leaves_the_best_next_in_hand() {
    let mut rt = runtime();
    let me = rt.player();
    rt.add_item(me, g(FIRE_SWORD), 2);
    rt.add_item(me, g(SWORD), 1);
    let mut snap = rt.snapshot();
    let list = vec![copy(0, 60.0), copy(4, 0.0)];
    snap.crafting.copies.push((me, g(FIRE_SWORD), list.clone()));
    snap.inventories[0].equipped = vec![g(FIRE_SWORD)];
    snap.inventories[0].hands = [None, Some(g(FIRE_SWORD))];
    rt.restore(&snap);
    assert_eq!(rt.snapshot().crafting.copies[0].2, list, "as saved");
    rt.set_hand(me, HAND_RIGHT, Some(g(SWORD)));
    rt.set_hand(me, HAND_RIGHT, Some(g(FIRE_SWORD)));
    assert_eq!(rt.weapon_charge(me, g(FIRE_SWORD), 100.0), 100.0);
}

#[test]
fn a_hand_keeps_its_copys_quality_when_a_better_one_comes() {
    let mut rt = runtime();
    let me = rt.player();
    rt.add_item(me, g(FIRE_SWORD), 1);
    rt.set_hand(me, HAND_RIGHT, Some(g(FIRE_SWORD)));
    assert!(rt.use_charge(me, g(FIRE_SWORD), 100.0, 60.0));
    let mut snap = rt.snapshot();
    let better = vec![copy(4, 0.0)];
    snap.crafting.copies = vec![(g(CHEST), g(FIRE_SWORD), better)];
    snap.crafting.copies.extend(rt.snapshot().crafting.copies);
    snap.inventories.push(sky_runtime::InventorySnapshot {
        holder: g(CHEST),
        items: vec![(g(FIRE_SWORD), 1)],
        equipped: Vec::new(),
        stolen: Vec::new(),
        hands: [None; 2],
    });
    rt.restore(&snap);
    rt.transfer(g(CHEST), me, g(FIRE_SWORD), 1);
    // The worn one is still the plain drained one.
    assert_eq!(rt.inventory(me).tempered.get(&g(FIRE_SWORD)), None);
    assert_eq!(rt.weapon_charge(me, g(FIRE_SWORD), 100.0), 40.0);
    // In the other hand, the better one with its own quality.
    rt.set_hand(me, HAND_LEFT, Some(g(FIRE_SWORD)));
    assert_eq!(rt.second_tempers(me).get(&g(FIRE_SWORD)), Some(&4));
    assert_eq!(rt.inventory(me).tempered.get(&g(FIRE_SWORD)), None);
    // Both put away, it is the one shown and next in hand.
    rt.set_hand(me, HAND_LEFT, None);
    rt.set_hand(me, HAND_RIGHT, None);
    assert_eq!(rt.inventory(me).tempered.get(&g(FIRE_SWORD)), Some(&4));
}

/// What the player enchanted is still the weapon or armor it was made
/// from: the hands, the script natives and `GetEquipped`.
#[test]
fn an_enchanted_item_answers_as_what_it_was_made_from() {
    let mut rt = runtime();
    let me = rt.player();
    rt.set_actor_value(me, "enchanting", 15.0);
    for f in [FIRE_SWORD, FORTIFY_RING, SWORD, CUIRASS] {
        rt.add_item(me, g(f), 1);
    }
    rt.add_item(me, g(PETTY_FILLED), 2);
    rt.disenchant(g(FIRE_SWORD)).unwrap();
    rt.disenchant(g(FORTIFY_RING)).unwrap();
    let sword = rt
        .enchant(g(SWORD), &[g(ENCH_FIRE)], g(PETTY_FILLED), 1.0, "")
        .unwrap();
    let cuirass = rt
        .enchant(g(CUIRASS), &[g(ENCH_FORTIFY)], g(PETTY_FILLED), 1.0, "")
        .unwrap();
    // A script's `EquipItem`: no hand named.
    assert!(rt.set_equipped(me, sword, true));
    assert!(rt.set_equipped(me, cuirass, true));
    assert_eq!(rt.hands_of(me), [None, Some(sword)]);
    assert_eq!(rt.equipped_item_type(me, HAND_RIGHT), 1);
    // `GetGoldValue`: the base's value, without the enchantment's.
    let base = rt.item_info(g(SWORD)).unwrap().value;
    assert!(rt.item_info(sword).unwrap().value > base);
    let made = ObjRef::new(form_handle(sword), "Form");
    let gold = call(&mut rt, made, "GetGoldValue", vec![]);
    assert!(matches!(gold, Value::Int(v) if v == base), "{gold:?}");

    let player = || ObjRef::new(form_handle(me), "Actor");
    let form = |f| Value::Object(ObjRef::new(form_handle(g(f)), "Form"));
    let worn = call(
        &mut rt,
        player(),
        "GetEquippedArmorInSlot",
        vec![Value::Int(32)],
    );
    assert!(
        matches!(&worn, Value::Object(o) if o.handle == form_handle(cuirass)),
        "{worn:?}"
    );
    for f in [SWORD, CUIRASS] {
        let is = call(&mut rt, player(), "IsEquipped", vec![form(f)]);
        assert!(matches!(is, Value::Bool(true)), "{f:#x}: {is:?}");
    }
    call(&mut rt, player(), "UnequipItem", vec![form(CUIRASS)]);
    assert!(!rt.inventory(me).equipped.contains(&cuirass));
    let is = call(&mut rt, player(), "IsEquipped", vec![form(CUIRASS)]);
    assert!(matches!(is, Value::Bool(false)), "{is:?}");
}

/// UESP "Mod File Format/SLGM": record flag 0x20000 is what lets a gem
/// hold the soul of a person.
#[test]
fn a_black_soul_gem_is_told_by_its_record_flag() {
    let rt = runtime();
    assert!(rt.soul_gem(g(DARK_GEM)).expect("a gem").black);
    assert!(!rt.soul_gem(g(PAINTED_GEM)).expect("a gem").black);
}

/// A quest object used up at a bench is gone: the next one of its form is
/// not the quest's.
#[test]
fn a_quest_object_used_up_does_not_make_the_next_one_the_quests() {
    let mut rt = runtime();
    let me = rt.player();
    assert!(rt.start_quest(g(QUEST)));
    rt.run_ops(100_000);
    assert_eq!(rt.inventory(me).quest.len(), QUEST_OBJECTS.len());
    let fire = rt.disenchant(g(FIRE_SWORD)).expect("learned");
    rt.enchant(g(SWORD), &[fire], g(PETTY_FILLED), 0.0, "")
        .expect("enchanted");
    rt.add_item(me, g(WHEAT), 1);
    rt.mix(&[g(BLUE), g(WHEAT)]).expect("mixed");
    rt.add_perk(me, g(STEEL_PERK));
    rt.add_item(me, g(INGOT), 2);
    let recipe = rt.smithing_recipes(&[g(KW_FORGE)])[0].clone();
    assert_eq!(rt.craft(&recipe), 1);
    for f in QUEST_OBJECTS {
        rt.add_item(me, g(f), 1);
        assert_eq!(rt.inventory(me).quest.get(&g(f)), None, "{f:x}");
        assert_eq!(rt.player_may_part(g(f), 1, None), 1, "{f:x}");
    }
}

#[test]
fn what_is_worn_is_on_again_after_a_resurrection() {
    let mut rt = runtime();
    let me = rt.player();
    let base = rt.actor_value(me, "health").expect("health");
    rt.add_item(me, g(FORTIFY_RING), 1);
    rt.set_equipped(me, g(FORTIFY_RING), true);
    rt.sync_worn_enchantments(me);
    assert_eq!(rt.actor_value(me, "health"), Some(base + 20.0));
    rt.script_kill(me);
    // The dead lose their effects on the next tick.
    rt.tick_magic(0.1);
    rt.resurrect(me);
    assert_eq!(rt.actor_value(me, "health"), Some(base + 20.0));
    // And once only, dead or not in between.
    rt.resurrect(me);
    assert_eq!(rt.actor_value(me, "health"), Some(base + 20.0));
}

/// A script's infinity is not what refuses every later load.
#[test]
fn an_infinite_actor_value_is_saved_finite() {
    let mut rt = runtime();
    let me = rt.player();
    rt.set_actor_value(me, "health", f32::INFINITY);
    let snap = rt.snapshot();
    let mine = snap
        .actor_values
        .iter()
        .find(|a| a.id == me)
        .expect("saved");
    let values = mine
        .values
        .iter()
        .flat_map(|(_, s)| [s.base, s.permanent, s.temporary, s.damage]);
    assert!(values.into_iter().all(f32::is_finite));
}

/// Enchanting a stolen sword does not make it honest (#696, entry 6).
#[test]
fn a_stolen_sword_stays_stolen_when_the_player_enchants_it() {
    let mut rt = runtime();
    let me = rt.player();
    rt.set_actor_value(me, "enchanting", 15.0);
    rt.add_item(me, g(FIRE_SWORD), 1);
    let fire = rt.disenchant(g(FIRE_SWORD)).expect("learned");
    rt.add_item(g(CHEST), g(SWORD), 1);
    rt.transfer_stolen(g(CHEST), me, g(SWORD), 1);
    rt.add_item(me, g(PETTY_FILLED), 1);
    let new = rt
        .enchant(g(SWORD), &[fire], g(PETTY_FILLED), 1.0, "")
        .expect("enchanted");
    assert_eq!(rt.inventory(me).stolen_count(new), 1);
}
