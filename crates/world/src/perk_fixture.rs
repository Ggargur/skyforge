//! Synthetic perks, keywords and crime factions for downstream tests,
//! shaped after the vanilla ones (Armsman, Overdraw, Juggernaut, Shield
//! Wall, Novice Destruction, Backstab, Deadly Aim, Assassin's Blade,
//! Stealth). They go in one plugin with [`crate::magic_fixture`]'s groups
//! (the ability perk and the novice spell use its effects), and every
//! form reference is to that plugin.

use sky_esp::testutil::{group, record, sub, zstr};

use crate::magic_fixture as mx;

// Entry points and functions (xEdit's enumerations).
pub const EP_MOD_SNEAK_ATTACK_MULT: u8 = 18;
pub const EP_MOD_ATTACK_DAMAGE: u8 = 35;
pub const EP_MOD_SPELL_COST: u8 = 38;
pub const EP_MOD_PERCENT_BLOCKED: u8 = 39;
pub const EP_MOD_DETECTION_SNEAK_SKILL: u8 = 57;
pub const EP_MOD_ARMOR_RATING: u8 = 85;
pub const EP_CAN_DUAL_CAST_SPELL: u8 = 75;
pub const EP_MOD_COMMANDED_ACTOR_LIMIT: u8 = 68;
pub const FN_SET: u8 = 1;
pub const FN_ADD: u8 = 2;
pub const FN_MULTIPLY: u8 = 3;

// Condition functions.
pub const F_IS_WEAPON_SKILL_TYPE: u16 = 109;
pub const F_HAS_PERK: u16 = 448;
pub const F_HAS_KEYWORD: u16 = 560;
pub const F_SPELL_HAS_CASTING_PERK: u16 = 713;
pub const F_SPELL_HAS_SKILL: u16 = 696;

pub const AV_ONE_HANDED: u32 = 6;
pub const AV_ARCHERY: u32 = 8;

// Keywords.
pub const KW_SWORD: u32 = 0x1A00;
pub const KW_DAGGER: u32 = 0x1A01;
pub const KW_BOW: u32 = 0x1A02;
pub const KW_HEAVY: u32 = 0x1A03;

// Perks.
/// Swords and daggers do 20% more damage, unless [`ARMSMAN2`] is had.
pub const ARMSMAN: u32 = 0x1A10;
/// 40% more.
pub const ARMSMAN2: u32 = 0x1A11;
/// Bows do 20% more damage.
pub const OVERDRAW: u32 = 0x1A12;
/// Heavy armor is rated 20% higher.
pub const JUGGERNAUT: u32 = 0x1A13;
/// Blocking stops 10% more (as the masters' first rank has it).
pub const SHIELD_WALL: u32 = 0x1A14;
/// [`NOVICE_FLAMES`] costs half.
pub const NOVICE: u32 = 0x1A15;
/// Sneak attacks with one-handed weapons do twice their multiplier.
pub const BACKSTAB: u32 = 0x1A16;
/// Sneak attacks with bows do 1.5 times theirs.
pub const DEADLY_AIM: u32 = 0x1A17;
/// Sneak attacks with daggers do 2.5 times theirs.
pub const ASSASSINS_BLADE: u32 = 0x1A18;
/// 20 more sneak skill against detection.
pub const STEALTH: u32 = 0x1A19;
/// An ability: [`mx::FROST_ABILITY`].
pub const FROSTY: u32 = 0x1A1A;
/// Not playable, two entry points: sets the attack damage to 3, then
/// adds 1 (by priority).
pub const ODD: u32 = 0x1A1B;

/// Destruction dual casting, as `DestructionDualCasting` has it: "can
/// dual cast" for the spells of the school.
pub const DESTRUCTION_DUAL_CASTING: u32 = 0x1A1C;

/// Twin Souls as the masters have it (`Update.esm`): one more summon
/// for conjuration spells.
pub const TWIN_SOULS: u32 = 0x1A1D;

/// [`mx::FLAMES`]' effect, with [`NOVICE`] as its casting perk.
pub const NOVICE_FLAMES: u32 = 0x1A20;

// Factions.
/// Tracks crime and uses the game settings' values (flags 0x40 and
/// 0x1000), as the holds do.
pub const CRIME_FACTION: u32 = 0x1A30;
/// `IsGuardFaction`.
pub const GUARD_FACTION: u32 = 0x1A31;
/// Tracks crime with its own values, but ignores assault and murder
/// (flags 0x80 and 0x100).
pub const LAWLESS_FACTION: u32 = 0x1A32;

/// The `PERK` group of [`DESTRUCTION_DUAL_CASTING`] and [`TWIN_SOULS`]
/// alone.
pub fn dual_casting_group() -> Vec<u8> {
    group(
        *b"PERK",
        0,
        &[destruction_dual_casting(), twin_souls()].concat(),
    )
}

fn twin_souls() -> Vec<u8> {
    perk(
        TWIN_SOULS,
        "TwinSouls",
        true,
        &[entry(
            EP_MOD_COMMANDED_ACTOR_LIMIT,
            FN_ADD,
            0,
            1.0,
            &[(
                1,
                ctda(false, 1.0, F_SPELL_HAS_SKILL, mx::AV_CONJURATION as u32),
            )],
        )],
    )
}

fn destruction_dual_casting() -> Vec<u8> {
    perk(
        DESTRUCTION_DUAL_CASTING,
        "DestructionDualCasting",
        true,
        &[entry(
            EP_CAN_DUAL_CAST_SPELL,
            FN_SET,
            0,
            1.0,
            &[(
                1,
                ctda(false, 1.0, F_SPELL_HAS_SKILL, mx::AV_DESTRUCTION as u32),
            )],
        )],
    )
}

/// A `CTDA` on the subject, joined to the next by OR when `or`.
pub fn ctda(or: bool, value: f32, function: u16, p1: u32) -> Vec<u8> {
    let mut d = vec![0u8; 32];
    d[0] = or as u8;
    d[4..8].copy_from_slice(&value.to_le_bytes());
    d[8..10].copy_from_slice(&function.to_le_bytes());
    d[12..16].copy_from_slice(&p1.to_le_bytes());
    d[28..32].copy_from_slice(&(-1i32).to_le_bytes());
    sub(b"CTDA", &d)
}

/// One entry point effect of a perk: `tabs` are (tab, its `CTDA`s).
pub fn entry(
    entry_point: u8,
    function: u8,
    priority: u8,
    value: f32,
    tabs: &[(u8, Vec<u8>)],
) -> Vec<u8> {
    let mut v = [
        sub(b"PRKE", &[2, 0, priority]),
        sub(b"DATA", &[entry_point, function, 3]),
    ]
    .concat();
    for (tab, conds) in tabs {
        v.extend(sub(b"PRKC", &[*tab]));
        v.extend(conds);
    }
    v.extend(sub(b"EPFT", &[1]));
    v.extend(sub(b"EPFD", &value.to_le_bytes()));
    v.extend(sub(b"PRKF", &[]));
    v
}

/// An ability effect of a perk.
pub fn ability(spell: u32) -> Vec<u8> {
    [
        sub(b"PRKE", &[1, 0, 0]),
        sub(b"DATA", &spell.to_le_bytes()),
        sub(b"PRKF", &[]),
    ]
    .concat()
}

/// A quest stage effect of a perk.
pub fn quest_stage(quest: u32, stage: u8) -> Vec<u8> {
    let mut d = quest.to_le_bytes().to_vec();
    d.extend([stage, 0, 0, 0]);
    [
        sub(b"PRKE", &[0, 0, 0]),
        sub(b"DATA", &d),
        sub(b"PRKF", &[]),
    ]
    .concat()
}

pub fn perk(id: u32, edid: &str, playable: bool, effects: &[Vec<u8>]) -> Vec<u8> {
    let body = [
        sub(b"EDID", &zstr(edid)),
        sub(b"DATA", &[0, 0, 1, playable as u8, 0]),
        effects.concat(),
    ]
    .concat();
    record(b"PERK", 0, id, &body)
}

/// `KSIZ` and `KWDA` for a record.
pub fn keywords(list: &[u32]) -> Vec<u8> {
    if list.is_empty() {
        return Vec::new();
    }
    let ids: Vec<u8> = list.iter().flat_map(|k| k.to_le_bytes()).collect();
    [
        sub(b"KSIZ", &(list.len() as u32).to_le_bytes()),
        sub(b"KWDA", &ids),
    ]
    .concat()
}

/// A crime faction with the holds' `CRVA`.
pub fn crime_faction(id: u32, edid: &str, flags: u32, jail: Option<u32>) -> Vec<u8> {
    crime_faction_with(id, edid, flags, jail, None, None)
}

/// [`crime_faction`] with the containers of its jail: `stolen` for the
/// stolen goods (`STOL`) and `chest` for the player's things (`PLCN`),
/// references of the same plugin.
pub fn crime_faction_with(
    id: u32,
    edid: &str,
    flags: u32,
    jail: Option<u32>,
    stolen: Option<u32>,
    chest: Option<u32>,
) -> Vec<u8> {
    crime_faction_dressed(id, edid, flags, jail, stolen, chest, None)
}

/// [`crime_faction_with`] with the jail outfit (`JOUT`) of its prisoners.
pub fn crime_faction_dressed(
    id: u32,
    edid: &str,
    flags: u32,
    jail: Option<u32>,
    stolen: Option<u32>,
    chest: Option<u32>,
    outfit: Option<u32>,
) -> Vec<u8> {
    let mut crva = vec![1u8, 1];
    for v in [1000u16, 40, 5, 25, 0] {
        crva.extend(v.to_le_bytes());
    }
    crva.extend(0.5f32.to_le_bytes());
    crva.extend(100u16.to_le_bytes());
    crva.extend(1000u16.to_le_bytes());
    let mut body = [
        sub(b"EDID", &zstr(edid)),
        sub(b"DATA", &flags.to_le_bytes()),
    ]
    .concat();
    if let Some(j) = jail {
        body.extend(sub(b"JAIL", &j.to_le_bytes()));
    }
    if let Some(c) = stolen {
        body.extend(sub(b"STOL", &c.to_le_bytes()));
    }
    if let Some(c) = chest {
        body.extend(sub(b"PLCN", &c.to_le_bytes()));
    }
    if let Some(o) = outfit {
        body.extend(sub(b"JOUT", &o.to_le_bytes()));
    }
    body.extend(sub(b"CRVA", &crva));
    record(b"FACT", 0, id, &body)
}

/// The `KYWD`, `FACT`, `SPEL` and `PERK` groups. `jail` is the crime
/// faction's jail marker, a reference of the same plugin.
pub fn perk_groups(jail: Option<u32>) -> Vec<u8> {
    let kw = |id: u32, name: &str| record(b"KYWD", 0, id, &sub(b"EDID", &zstr(name)));
    let mut f = group(
        *b"KYWD",
        0,
        &[
            kw(KW_SWORD, "WeapTypeSword"),
            kw(KW_DAGGER, "WeapTypeDagger"),
            kw(KW_BOW, "WeapTypeBow"),
            kw(KW_HEAVY, "ArmorHeavy"),
        ]
        .concat(),
    );
    f.extend(group(
        *b"FACT",
        0,
        &[
            crime_faction(CRIME_FACTION, "CrimeFactionTest", 0x1040, jail),
            record(
                b"FACT",
                0,
                GUARD_FACTION,
                &sub(b"EDID", &zstr("IsGuardFaction")),
            ),
            crime_faction(LAWLESS_FACTION, "CrimeFactionLawless", 0x40 | 0x180, None),
        ]
        .concat(),
    ));
    f.extend(group(
        *b"SPEL",
        0,
        &mx::spel(
            NOVICE_FLAMES,
            "NoviceFlames",
            mx::Spit {
                casting: 2,
                delivery: 2,
                perk: NOVICE,
                ..Default::default()
            },
            &[mx::effect(mx::FIRE_EFFECT, 8.0, 0, 1, &[])],
        ),
    ));
    let has = |k: u32| ctda(false, 1.0, F_HAS_KEYWORD, k);
    let mult = |ep: u8, x: f32, tabs: &[(u8, Vec<u8>)]| entry(ep, FN_MULTIPLY, 0, x, tabs);
    let blades = [ctda(true, 1.0, F_HAS_KEYWORD, KW_SWORD), has(KW_DAGGER)].concat();
    f.extend(group(
        *b"PERK",
        0,
        &[
            perk(
                ARMSMAN,
                "Armsman00",
                true,
                &[mult(
                    EP_MOD_ATTACK_DAMAGE,
                    1.2,
                    &[
                        (0, ctda(false, 0.0, F_HAS_PERK, ARMSMAN2)),
                        (1, blades.clone()),
                    ],
                )],
            ),
            perk(
                ARMSMAN2,
                "Armsman20",
                true,
                &[mult(EP_MOD_ATTACK_DAMAGE, 1.4, &[(1, blades)])],
            ),
            perk(
                OVERDRAW,
                "Overdraw00",
                true,
                &[mult(EP_MOD_ATTACK_DAMAGE, 1.2, &[(1, has(KW_BOW))])],
            ),
            perk(
                JUGGERNAUT,
                "Juggernaut00",
                true,
                &[mult(EP_MOD_ARMOR_RATING, 1.2, &[(1, has(KW_HEAVY))])],
            ),
            perk(
                SHIELD_WALL,
                "ShieldWall00",
                true,
                &[mult(EP_MOD_PERCENT_BLOCKED, 1.1, &[])],
            ),
            perk(
                NOVICE,
                "DestructionNovice00",
                true,
                &[mult(
                    EP_MOD_SPELL_COST,
                    0.5,
                    &[(1, ctda(false, 1.0, F_SPELL_HAS_CASTING_PERK, NOVICE))],
                )],
            ),
            perk(
                BACKSTAB,
                "Backstab",
                true,
                &[mult(
                    EP_MOD_SNEAK_ATTACK_MULT,
                    2.0,
                    &[(1, ctda(false, 1.0, F_IS_WEAPON_SKILL_TYPE, AV_ONE_HANDED))],
                )],
            ),
            perk(
                DEADLY_AIM,
                "DeadlyAim",
                true,
                &[mult(EP_MOD_SNEAK_ATTACK_MULT, 1.5, &[(1, has(KW_BOW))])],
            ),
            perk(
                ASSASSINS_BLADE,
                "AssassinsBlade",
                true,
                &[mult(EP_MOD_SNEAK_ATTACK_MULT, 2.5, &[(1, has(KW_DAGGER))])],
            ),
            perk(
                STEALTH,
                "Stealth00",
                true,
                &[entry(EP_MOD_DETECTION_SNEAK_SKILL, FN_ADD, 0, 20.0, &[])],
            ),
            perk(FROSTY, "Frosty", true, &[ability(mx::FROST_ABILITY)]),
            destruction_dual_casting(),
            twin_souls(),
            perk(
                ODD,
                "Odd",
                false,
                &[
                    // Listed out of order: the set has the lower priority
                    // and runs first.
                    entry(EP_MOD_ATTACK_DAMAGE, FN_ADD, 2, 1.0, &[]),
                    entry(EP_MOD_ATTACK_DAMAGE, FN_SET, 1, 3.0, &[]),
                ],
            ),
        ]
        .concat(),
    ));
    f
}

// Gear.
/// One-handed, 7 damage.
pub const SWORD: u32 = 0x1B00;
/// One-handed, 4 damage.
pub const DAGGER: u32 = 0x1B01;
/// 9 damage.
pub const BOW: u32 = 0x1B02;
/// A cuirass rated 40 with [`KW_HEAVY`].
pub const HEAVY_CUIRASS: u32 = 0x1B10;
/// A cuirass rated 40 without it.
pub const LIGHT_CUIRASS: u32 = 0x1B11;

/// A `WEAP`: `anim` is its animation type (1 sword, 2 dagger, 7 bow).
pub fn weap(id: u32, edid: &str, anim: u8, damage: u16, skill: u32, kw: &[u32]) -> Vec<u8> {
    let mut data = 25u32.to_le_bytes().to_vec();
    data.extend(9.0f32.to_le_bytes());
    data.extend(damage.to_le_bytes());
    let mut dnam = vec![0u8; 100];
    dnam[0] = anim;
    dnam[4..8].copy_from_slice(&1.0f32.to_le_bytes());
    dnam[8..12].copy_from_slice(&1.0f32.to_le_bytes());
    dnam[32..36].copy_from_slice(&2000.0f32.to_le_bytes());
    dnam[76..80].copy_from_slice(&skill.to_le_bytes());
    let body = [
        sub(b"EDID", &zstr(edid)),
        keywords(kw),
        sub(b"DATA", &data),
        sub(b"DNAM", &dnam),
    ]
    .concat();
    record(b"WEAP", 0, id, &body)
}

/// An `ARMO` on the body slot: `armor_type` 0 light, 1 heavy.
pub fn armo(id: u32, edid: &str, armor_type: u32, rating_x100: i32, kw: &[u32]) -> Vec<u8> {
    let mut bod2 = 4u32.to_le_bytes().to_vec();
    bod2.extend(armor_type.to_le_bytes());
    let mut data = 10i32.to_le_bytes().to_vec();
    data.extend(4.0f32.to_le_bytes());
    let body = [
        sub(b"EDID", &zstr(edid)),
        sub(b"BOD2", &bod2),
        keywords(kw),
        sub(b"DATA", &data),
        sub(b"DNAM", &rating_x100.to_le_bytes()),
    ]
    .concat();
    record(b"ARMO", 0, id, &body)
}

/// The `WEAP` and `ARMO` groups.
pub fn gear_groups() -> Vec<u8> {
    let mut f = group(
        *b"WEAP",
        0,
        &[
            weap(SWORD, "PerkSword", 1, 7, AV_ONE_HANDED, &[KW_SWORD]),
            weap(DAGGER, "PerkDagger", 2, 4, AV_ONE_HANDED, &[KW_DAGGER]),
            weap(BOW, "PerkBow", 7, 9, AV_ARCHERY, &[KW_BOW]),
        ]
        .concat(),
    );
    f.extend(group(
        *b"ARMO",
        0,
        &[
            armo(HEAVY_CUIRASS, "HeavyCuirass", 1, 4000, &[KW_HEAVY]),
            armo(LIGHT_CUIRASS, "LightCuirass", 0, 4000, &[]),
        ]
        .concat(),
    ));
    f
}

/// A plugin of the magic, perk and gear groups.
pub fn perk_plugin() -> Vec<u8> {
    let mut f = sky_esp::testutil::tes4(0, 0, &[], None);
    f.extend(mx::magic_groups(None));
    f.extend(perk_groups(None));
    f.extend(gear_groups());
    f
}
