//! A second synthetic plugin: factions, actors, relationships, form and
//! leveled lists, a location, locked doors and scripted references.
#![allow(dead_code)]

use std::sync::Arc;

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_world::World;

use super::{P, vmad, world_of};

pub const KW: u32 = 0x801;
pub const FACT_A: u32 = 0x810;
pub const FACT_B: u32 = 0x811;
pub const FACT_C: u32 = 0x812;
pub const GUARD_NPC: u32 = 0x820;
pub const GHOST_NPC: u32 = 0x821;
pub const SCALER_NPC: u32 = 0x822;
pub const PAL_NPC: u32 = 0x823;
pub const HERO_NPC: u32 = 0x824;
pub const PLAYER_NPC: u32 = 0x7;
pub const WATCH_BASE: u32 = 0x830;
pub const SPELL: u32 = 0x840;
pub const PERK: u32 = 0x841;
pub const OTHER_SPELL: u32 = 0x842;
pub const FLST: u32 = 0xC00;
pub const LVLI: u32 = 0xC10;
pub const LVLN: u32 = 0xC11;
pub const LCTN: u32 = 0xC20;
pub const DOOR_BASE: u32 = 0xD10;
pub const STAT_BASE: u32 = 0xD11;
pub const CONT_BASE: u32 = 0xD12;
pub const RELA_ALLY: u32 = 0xB00;
pub const RELA_ENEMY: u32 = 0xB01;

pub const GUARD: u32 = 0xA10;
pub const GHOST: u32 = 0xA11;
pub const SCALER: u32 = 0xA12;
pub const PAL: u32 = 0xA13;
pub const HERO: u32 = 0xA14;
pub const LOCKED_DOOR: u32 = 0xA20;
pub const PLAIN_DOOR: u32 = 0xA21;
pub const STATIC_REF: u32 = 0xA22;
pub const WATCHED: u32 = 0xA23;
pub const SETTER_REF: u32 = 0xA24;
pub const CHEST: u32 = 0xA25;
pub const LOC_REF: u32 = 0xA26;
pub const BAD_LOC_REF: u32 = 0xA27;
pub const LEVEL0_DOOR: u32 = 0xA28;

const PERSISTENT: u32 = 0x400;
const STARTS_DEAD: u32 = 0x200;

fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn edid(name: &str) -> Vec<u8> {
    sub(b"EDID", &zstr(name))
}

fn acbs(flags: u32, level: u16, calc_min: u16, calc_max: u16) -> Vec<u8> {
    let mut d = flags.to_le_bytes().to_vec();
    d.extend([0u8; 4]);
    d.extend(level.to_le_bytes());
    d.extend(calc_min.to_le_bytes());
    d.extend(calc_max.to_le_bytes());
    d.extend([0u8; 10]);
    sub(b"ACBS", &d)
}

/// The guard's `DNAM` health (it is not auto-calculated).
pub const GUARD_HEALTH: u16 = 120;

/// `DNAM`: skills 20, `health`, magicka and stamina 50.
fn dnam(health: u16) -> Vec<u8> {
    let mut d = vec![20u8; 18];
    d.extend([0u8; 18]);
    for v in [health, 50, 50] {
        d.extend(v.to_le_bytes());
    }
    d.extend([0u8; 2]);
    d.extend(0f32.to_le_bytes());
    d.extend([0u8; 4]);
    sub(b"DNAM", &d)
}

fn snam(faction: u32, rank: i8) -> Vec<u8> {
    let mut d = faction.to_le_bytes().to_vec();
    d.extend([rank as u8, 0, 0, 0]);
    sub(b"SNAM", &d)
}

fn xnam(faction: u32, reaction: u32) -> Vec<u8> {
    sub(b"XNAM", &u32s(&[faction, 0, reaction]))
}

fn rela(id: u32, parent: u32, child: u32, rank: u8) -> Vec<u8> {
    let mut d = u32s(&[parent, child]);
    d.extend([rank, 0, 0, 0]);
    d.extend(0u32.to_le_bytes());
    record(b"RELA", 0, id, &sub(b"DATA", &d))
}

fn lvlo(level: u16, form: u32, count: u16) -> Vec<u8> {
    let mut d = level.to_le_bytes().to_vec();
    d.extend([0, 0]);
    d.extend(form.to_le_bytes());
    d.extend(count.to_le_bytes());
    d.extend([0, 0]);
    sub(b"LVLO", &d)
}

fn xloc(level: u8) -> Vec<u8> {
    let mut d = vec![level, 0, 0, 0];
    d.extend(0u32.to_le_bytes());
    d.push(0);
    d.extend([0u8; 11]);
    sub(b"XLOC", &d)
}

fn placed(sig: &[u8; 4], id: u32, flags: u32, base: u32, extra: &[Vec<u8>]) -> Vec<u8> {
    let mut b = sub(b"NAME", &base.to_le_bytes());
    for e in extra {
        b.extend(e);
    }
    let data: Vec<u8> = [0.0f32; 6].iter().flat_map(|x| x.to_le_bytes()).collect();
    b.extend(sub(b"DATA", &data));
    record(sig, flags, id, &b)
}

pub fn plugin() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    f.extend(group(*b"KYWD", 0, &record(b"KYWD", 0, KW, &edid("LocKw"))));
    let mut facts = record(
        b"FACT",
        0,
        FACT_A,
        &[edid("FactA"), xnam(FACT_B, 1)].concat(),
    );
    facts.extend(record(b"FACT", 0, FACT_B, &edid("FactB")));
    facts.extend(record(b"FACT", 0, FACT_C, &edid("FactC")));
    f.extend(group(*b"FACT", 0, &facts));

    let mut npcs = record(
        b"NPC_",
        0,
        GUARD_NPC,
        &[
            edid("Guard"),
            // Protected: only the player kills it.
            acbs(0x800, 7, 1, 0),
            dnam(GUARD_HEALTH),
            snam(FACT_A, 2),
            sub(b"SPLO", &u32s(&[SPELL])),
        ]
        .concat(),
    );
    npcs.extend(record(
        b"NPC_",
        0,
        GHOST_NPC,
        &[edid("Ghost"), acbs(0x2000_0000, 1, 1, 0)].concat(),
    ));
    // Essential; level multiplier 2.5 (stored x1000), at least level 3.
    npcs.extend(record(
        b"NPC_",
        0,
        SCALER_NPC,
        &[edid("Scaler"), acbs(0x82, 2500, 3, 0)].concat(),
    ));
    // A perk of its own (`PRKR`: the perk, its rank, three unused bytes).
    npcs.extend(record(
        b"NPC_",
        0,
        PAL_NPC,
        &[
            edid("Pal"),
            sub(b"PRKR", &[PERK.to_le_bytes(), [0; 4]].concat()),
        ]
        .concat(),
    ));
    // Essential and unique.
    npcs.extend(record(
        b"NPC_",
        0,
        HERO_NPC,
        &[edid("Hero"), acbs(0x22, 5, 1, 0)].concat(),
    ));
    npcs.extend(record(
        b"NPC_",
        0,
        PLAYER_NPC,
        &[edid("Player"), acbs(0, 1, 1, 0), snam(FACT_C, 1)].concat(),
    ));
    f.extend(group(*b"NPC_", 0, &npcs));

    let mut magic = record(b"SPEL", 0, SPELL, &edid("Flames"));
    magic.extend(record(b"SPEL", 0, OTHER_SPELL, &edid("Frost")));
    f.extend(group(*b"SPEL", 0, &magic));
    f.extend(group(*b"PERK", 0, &record(b"PERK", 0, PERK, &edid("Perk"))));
    f.extend(group(
        *b"FLST",
        0,
        &record(
            b"FLST",
            0,
            FLST,
            &[
                edid("List"),
                sub(b"LNAM", &u32s(&[SPELL])),
                sub(b"LNAM", &u32s(&[PERK])),
            ]
            .concat(),
        ),
    ));
    f.extend(group(
        *b"LVLI",
        0,
        &record(
            b"LVLI",
            0,
            LVLI,
            &[edid("LItem"), sub(b"LVLD", &[0]), lvlo(1, SPELL, 1)].concat(),
        ),
    ));
    f.extend(group(
        *b"LVLN",
        0,
        &record(b"LVLN", 0, LVLN, &edid("LActor")),
    ));
    f.extend(group(*b"LCTN", 0, &record(b"LCTN", 0, LCTN, &edid("Loc"))));
    f.extend(group(
        *b"RELA",
        0,
        &[
            rela(RELA_ALLY, GUARD_NPC, PAL_NPC, 1),
            rela(RELA_ENEMY, GHOST_NPC, GUARD_NPC, 7),
        ]
        .concat(),
    ));

    let watch = [
        edid("Watched"),
        sub(b"VMAD", &vmad(&[("WatchScript", vec![])])),
    ]
    .concat();
    f.extend(group(*b"ACTI", 0, &record(b"ACTI", 0, WATCH_BASE, &watch)));
    let mut doors = record(b"DOOR", 0, DOOR_BASE, &edid("Door"));
    doors.extend(record(b"DOOR", 0, 0xD13, &edid("Door2")));
    f.extend(group(*b"DOOR", 0, &doors));
    f.extend(group(
        *b"STAT",
        0,
        &record(b"STAT", 0, STAT_BASE, &edid("Rock")),
    ));
    f.extend(group(
        *b"CONT",
        0,
        &record(b"CONT", 0, CONT_BASE, &edid("Chest")),
    ));

    let p = PERSISTENT;
    let refs = [
        placed(b"ACHR", GUARD, p, GUARD_NPC, &[]),
        placed(b"ACHR", GHOST, p | STARTS_DEAD, GHOST_NPC, &[]),
        placed(b"ACHR", SCALER, p, SCALER_NPC, &[]),
        placed(b"ACHR", PAL, p, PAL_NPC, &[]),
        placed(b"ACHR", HERO, p, HERO_NPC, &[]),
        placed(
            b"REFR",
            LOCKED_DOOR,
            p,
            DOOR_BASE,
            &[xloc(50), sub(b"XLCN", &u32s(&[LCTN]))],
        ),
        placed(b"REFR", PLAIN_DOOR, p, DOOR_BASE, &[]),
        placed(b"REFR", STATIC_REF, p, STAT_BASE, &[]),
        placed(b"REFR", WATCHED, p, WATCH_BASE, &[]),
        placed(
            b"REFR",
            SETTER_REF,
            p,
            STAT_BASE,
            &[sub(
                b"VMAD",
                &vmad(&[
                    ("SetterScript", vec![("TriggerType", P::Int(4))]),
                    ("SetterScriptB", vec![("TriggerType", P::Int(7))]),
                ]),
            )],
        ),
        placed(b"REFR", CHEST, p, CONT_BASE, &[]),
        placed(
            b"REFR",
            LOC_REF,
            p,
            STAT_BASE,
            &[sub(b"XLRL", &u32s(&[LCTN]))],
        ),
        // XLRL may name a location ref type; anything but a LCTN is no location.
        placed(
            b"REFR",
            BAD_LOC_REF,
            p,
            STAT_BASE,
            &[sub(b"XLRL", &u32s(&[FACT_A]))],
        ),
        placed(b"REFR", LEVEL0_DOOR, p, DOOR_BASE, &[xloc(0)]),
    ]
    .concat();
    let label = 0x900u32.to_le_bytes();
    let mut contents = record(b"CELL", 0, 0x900, &edid("SocialCell"));
    contents.extend(group(label, 6, &group(label, 8, &refs)));
    let subblock = group(0i32.to_le_bytes(), 3, &contents);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    f
}

pub fn world() -> Arc<World<'static>> {
    world_of(vec![("Social.esm", plugin())])
}

/// A world with only the social plugin, whose Skyrim.esm is missing: the
/// player is plugin 0, FormID 14, and its base NPC_ 7 is defined here.
pub fn runtime() -> (sky_runtime::Runtime, sky_papyrus::MemoryLog) {
    super::runtime_over(world())
}
