//! A synthetic plugin for leveling tests here and downstream (feature
//! `testutil`): encounter zones, interior cells in them with leveled
//! actors (some with level modifiers), and the game settings leveling
//! follows (respawn hours, level multipliers).
//!
//! Every id is in `Leveling.esm`, plugin 0 of [`leveling_world`].

use std::sync::Arc;

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;

use crate::testutil::world_of;
use crate::{Result, World};

/// `iHoursToRespawnCell` in the plugin.
pub const HOURS: i32 = 100;
/// `iHoursToRespawnCellCleared` in the plugin.
pub const HOURS_CLEARED: i32 = 300;
/// `fLeveledActorMult{Easy,Medium,Hard,VeryHard}` in the plugin.
pub const MULTS: [f32; 4] = [0.5, 0.75, 1.5, 2.0];

pub const BANDIT: u32 = 0x800;
/// The bandits' leveled spell list: [`SPELL_LOW`] from level 1,
/// [`SPELL_MID`] from 10, [`SPELL_HIGH`] from 20.
pub const SPELL_LIST: u32 = 0x830;
pub const SPELL_LOW: u32 = 0x840;
pub const SPELL_MID: u32 = 0x841;
pub const SPELL_HIGH: u32 = 0x842;
/// The bandits' faction: an enemy of [`PLAYER_FACTION`].
pub const BANDIT_FACTION: u32 = 0x820;
/// The player's faction (the player's `NPC_`, 0x7, is in it).
pub const PLAYER_FACTION: u32 = 0x821;
/// Levels 1 and up, no bounds.
pub const ZONE_OPEN: u32 = 0x810;
/// Never resets.
pub const ZONE_NEVER: u32 = 0x811;
/// Levels 5 to 15.
pub const ZONE_CAPPED: u32 = 0x812;

/// In [`ZONE_OPEN`]: four actors, the fourth with a zone of its own
/// ([`ZONE_NEVER`]).
pub const CAVE: u32 = 0x900;
/// In [`ZONE_OPEN`] too: one actor.
pub const CRYPT: u32 = 0x901;
/// In [`ZONE_NEVER`]: one actor.
pub const SHRINE: u32 = 0x902;
/// In no zone: actors with every modifier.
pub const FIELD: u32 = 0x903;

/// [`CAVE`]: no modifier.
pub const CAVE_PLAIN: u32 = 0xA00;
/// [`CAVE`]: Easy.
pub const CAVE_EASY: u32 = 0xA01;
/// [`CAVE`]: Hard.
pub const CAVE_HARD: u32 = 0xA02;
/// [`CAVE`]: its own zone, [`ZONE_NEVER`].
pub const CAVE_PINNED: u32 = 0xA03;
pub const CRYPT_GHOUL: u32 = 0xA10;
pub const SHRINE_MONK: u32 = 0xA20;
/// [`FIELD`]: Medium, Very Hard and None.
pub const FIELD_MEDIUM: u32 = 0xA30;
pub const FIELD_VERY_HARD: u32 = 0xA31;
pub const FIELD_NONE: u32 = 0xA32;
/// [`FIELD`]: a modifier value that means nothing.
pub const FIELD_ODD: u32 = 0xA33;

/// The global id of a `Leveling.esm` local id.
pub fn lid(local: u32) -> GlobalFormId {
    GlobalFormId::new(0, local)
}

fn setting(id: u32, name: &str, data: [u8; 4]) -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr(name));
    b.extend(sub(b"DATA", &data));
    record(b"GMST", 0, id, &b)
}

fn zone(id: u32, edid: &str, min: u8, flags: u8, max: u8) -> Vec<u8> {
    let mut data = vec![0u8; 8];
    data.extend([0, min, flags, max]);
    let b = [sub(b"EDID", &zstr(edid)), sub(b"DATA", &data)].concat();
    record(b"ECZN", 0, id, &b)
}

fn actor(id: u32, extra: &[Vec<u8>]) -> Vec<u8> {
    let mut b = sub(b"NAME", &BANDIT.to_le_bytes());
    for e in extra {
        b.extend(e);
    }
    b.extend(sub(b"DATA", &[0u8; 24]));
    record(b"ACHR", 0, id, &b)
}

fn xezn(zone: u32) -> Vec<u8> {
    sub(b"XEZN", &zone.to_le_bytes())
}

fn xlcm(modifier: u32) -> Vec<u8> {
    sub(b"XLCM", &modifier.to_le_bytes())
}

fn cell(id: u32, edid: &str, zone: Option<u32>, refs: &[u8]) -> Vec<u8> {
    let mut body = [sub(b"EDID", &zstr(edid)), sub(b"DATA", &[1, 0])].concat();
    if let Some(z) = zone {
        body.extend(xezn(z));
    }
    let mut v = record(b"CELL", 0, id, &body);
    let label = id.to_le_bytes();
    v.extend(group(label, 6, &group(label, 9, refs)));
    v
}

/// `Leveling.esm`'s bytes.
pub fn leveling_plugin() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    f.extend(group(
        *b"GMST",
        0,
        &[
            setting(0x700, "iHoursToRespawnCell", HOURS.to_le_bytes()),
            setting(
                0x701,
                "iHoursToRespawnCellCleared",
                HOURS_CLEARED.to_le_bytes(),
            ),
            setting(0x702, "fLeveledActorMultEasy", MULTS[0].to_le_bytes()),
            setting(0x703, "fLeveledActorMultMedium", MULTS[1].to_le_bytes()),
            setting(0x704, "fLeveledActorMultHard", MULTS[2].to_le_bytes()),
            setting(0x705, "fLeveledActorMultVeryHard", MULTS[3].to_le_bytes()),
        ]
        .concat(),
    ));
    // Bandits scale with the player (`ACBS` flag 0x80, 1000 = once).
    let mut acbs = 0x80u32.to_le_bytes().to_vec();
    acbs.extend([0u8; 4]);
    acbs.extend(1000u16.to_le_bytes());
    acbs.extend([0u8; 14]);
    let lvlo = |level: u16, form: u32| {
        let mut d = level.to_le_bytes().to_vec();
        d.extend([0, 0]);
        d.extend(form.to_le_bytes());
        d.extend(1u16.to_le_bytes());
        d.extend([0, 0]);
        sub(b"LVLO", &d)
    };
    f.extend(group(
        *b"LVSP",
        0,
        &record(
            b"LVSP",
            0,
            SPELL_LIST,
            &[
                sub(b"EDID", &zstr("BanditSpells")),
                sub(b"LVLD", &[0]),
                sub(b"LVLF", &[0]),
                lvlo(1, SPELL_LOW),
                lvlo(10, SPELL_MID),
                lvlo(20, SPELL_HIGH),
            ]
            .concat(),
        ),
    ));
    let snam = |faction: u32| {
        let mut d = faction.to_le_bytes().to_vec();
        d.extend([0, 0, 0, 0]);
        sub(b"SNAM", &d)
    };
    f.extend(group(
        *b"NPC_",
        0,
        &[
            record(
                b"NPC_",
                0,
                BANDIT,
                &[
                    sub(b"EDID", &zstr("Bandit")),
                    sub(b"ACBS", &acbs),
                    // Aggressive: it attacks the player, its faction's enemy.
                    sub(b"AIDT", &[1u8; 20]),
                    snam(BANDIT_FACTION),
                    sub(b"SPLO", &SPELL_LIST.to_le_bytes()),
                ]
                .concat(),
            ),
            record(
                b"NPC_",
                0,
                0x7,
                &[sub(b"EDID", &zstr("Player")), snam(PLAYER_FACTION)].concat(),
            ),
        ]
        .concat(),
    ));
    // `XNAM`: the other faction, a modifier (unused), the reaction (1:
    // enemy).
    let mut xnam = PLAYER_FACTION.to_le_bytes().to_vec();
    xnam.extend(0u32.to_le_bytes());
    xnam.extend(1u32.to_le_bytes());
    f.extend(group(
        *b"FACT",
        0,
        &[
            record(
                b"FACT",
                0,
                BANDIT_FACTION,
                &[sub(b"EDID", &zstr("BanditFaction")), sub(b"XNAM", &xnam)].concat(),
            ),
            record(
                b"FACT",
                0,
                PLAYER_FACTION,
                &sub(b"EDID", &zstr("PlayerFaction")),
            ),
        ]
        .concat(),
    ));
    f.extend(group(
        *b"ECZN",
        0,
        &[
            zone(ZONE_OPEN, "ZoneOpen", 0, 0, 0),
            zone(ZONE_NEVER, "ZoneNever", 0, 0x01, 0),
            zone(ZONE_CAPPED, "ZoneCapped", 5, 0, 15),
        ]
        .concat(),
    ));
    let cave = [
        actor(CAVE_PLAIN, &[]),
        actor(CAVE_EASY, &[xlcm(0)]),
        actor(CAVE_HARD, &[xlcm(2)]),
        actor(CAVE_PINNED, &[xezn(ZONE_NEVER)]),
    ]
    .concat();
    let cells = [
        cell(CAVE, "Cave", Some(ZONE_OPEN), &cave),
        cell(CRYPT, "Crypt", Some(ZONE_OPEN), &actor(CRYPT_GHOUL, &[])),
        cell(SHRINE, "Shrine", Some(ZONE_NEVER), &actor(SHRINE_MONK, &[])),
        cell(
            FIELD,
            "Field",
            None,
            &[
                actor(FIELD_MEDIUM, &[xlcm(1)]),
                actor(FIELD_VERY_HARD, &[xlcm(3)]),
                actor(FIELD_NONE, &[xlcm(4)]),
                actor(FIELD_ODD, &[xlcm(9)]),
            ]
            .concat(),
        ),
    ]
    .concat();
    let subblock = group(0i32.to_le_bytes(), 3, &cells);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    f
}

/// [`leveling_plugin`] alone, as `Leveling.esm`.
pub fn leveling_world() -> Result<Arc<World<'static>>> {
    world_of(vec![("Leveling.esm", leveling_plugin())])
}
