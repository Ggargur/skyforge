//! A synthetic plugin for leveling tests here and downstream (feature
//! `testutil`): encounter zones, interior cells in them with leveled
//! actors (some with level modifiers), a lair where the respawn rules
//! show (actors that do and do not respawn, containers that do and do
//! not), and the game settings leveling follows (respawn hours, level
//! multipliers).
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
/// The location of [`CAVE`].
pub const CAVE_LOCATION: u32 = 0x9F0;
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

/// What a leveled loot list gives: [`LOOT_LOW`] from level 1,
/// [`LOOT_HIGH`] from level 20.
pub const LOOT_LIST: u32 = 0x850;
pub const LOOT_LOW: u32 = 0x851;
pub const LOOT_HIGH: u32 = 0x852;
/// Carries [`LOOT_LIST`]; respawns.
pub const BANDIT_LOOTED: u32 = 0x860;
/// Respawn flag and unique flag: never respawns.
pub const BANDIT_BOSS: u32 = 0x861;
/// No respawn flag.
pub const HERMIT: u32 = 0x862;
/// Respawn and essential flags: never respawns.
pub const WARDEN: u32 = 0x863;
/// A chest of [`LOOT_LIST`] that respawns.
pub const CHEST_RESPAWNING: u32 = 0x870;
/// The same without the respawn flag.
pub const CHEST_KEPT: u32 = 0x871;

/// In [`ZONE_OPEN`]: the respawn rules (see the constants below).
pub const LAIR: u32 = 0x904;
/// [`LAIR`]: a [`BANDIT_LOOTED`].
pub const LAIR_BANDIT: u32 = 0xA40;
pub const LAIR_BOSS: u32 = 0xA41;
pub const LAIR_HERMIT: u32 = 0xA42;
pub const LAIR_WARDEN: u32 = 0xA43;
pub const LAIR_CHEST: u32 = 0xA44;
pub const LAIR_BOX: u32 = 0xA45;
/// [`LAIR`]: a [`BANDIT_LOOTED`] with an encounter zone of its own,
/// [`ZONE_NEVER`].
pub const LAIR_PINNED: u32 = 0xA46;
/// [`LAIR`]: a [`BANDIT_LOOTED`] placed dead.
pub const LAIR_CORPSE: u32 = 0xA47;
/// [`LAIR`]: a [`BANDIT_LOOTED`] in the cell's persistent group (record
/// flag persistent).
pub const LAIR_GUARD: u32 = 0xA48;
/// Where the lair's actors are placed.
pub const LAIR_AT: [f32; 3] = [10.0, 20.0, 30.0];

/// The wilds: a worldspace, its persistent cell and two grid cells.
pub const WILDS: u32 = 0x910;
pub const WILDS_PERSISTENT: u32 = 0x911;
/// Grid (0, 0), in [`ZONE_OPEN`].
pub const WILDS_HOME: u32 = 0x912;
pub const WILDS_HOME_GRID: (i32, i32) = (0, 0);
/// Grid (1, 0), in [`ZONE_NEVER`].
pub const WILDS_WARD: u32 = 0x913;
pub const WILDS_WARD_GRID: (i32, i32) = (1, 0);
/// A persistent [`BANDIT_LOOTED`] of the persistent cell standing in
/// [`WILDS_HOME`].
pub const WILDS_WOLF: u32 = 0xA50;
/// The same, standing in [`WILDS_WARD`].
pub const WILDS_STELE: u32 = 0xA51;
/// The same, in a grid no cell is defined for (grid (9, 9)).
pub const WILDS_LOST: u32 = 0xA52;
/// A [`BANDIT_LOOTED`] of [`WILDS_HOME`] itself (not persistent).
pub const WILDS_CAMPER: u32 = 0xA53;

/// `ACBS` flags: respawn, essential, unique.
pub const ACBS_RESPAWN: u32 = 0x08;
pub const ACBS_ESSENTIAL: u32 = 0x02;
pub const ACBS_UNIQUE: u32 = 0x20;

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
    actor_of(id, BANDIT, 0, extra)
}

/// A placed actor of `base` at [`LAIR_AT`], with record `flags`.
fn actor_of(id: u32, base: u32, flags: u32, extra: &[Vec<u8>]) -> Vec<u8> {
    let mut b = sub(b"NAME", &base.to_le_bytes());
    for e in extra {
        b.extend(e);
    }
    b.extend(sub(b"DATA", &at(LAIR_AT)));
    record(b"ACHR", flags, id, &b)
}

fn at(p: [f32; 3]) -> Vec<u8> {
    p.iter()
        .chain(&[0.0; 3])
        .flat_map(|x: &f32| x.to_le_bytes())
        .collect()
}

/// Record flag: persistent reference.
const PERSISTENT: u32 = 0x400;

/// A placed actor of `base` at `position`, with record `flags`.
fn actor_at(id: u32, base: u32, flags: u32, position: [f32; 3]) -> Vec<u8> {
    let mut b = sub(b"NAME", &base.to_le_bytes());
    b.extend(sub(b"DATA", &at(position)));
    record(b"ACHR", flags, id, &b)
}

fn placed_container(id: u32, base: u32) -> Vec<u8> {
    let mut b = sub(b"NAME", &base.to_le_bytes());
    b.extend(sub(b"DATA", &at(LAIR_AT)));
    record(b"REFR", 0, id, &b)
}

fn xezn(zone: u32) -> Vec<u8> {
    sub(b"XEZN", &zone.to_le_bytes())
}

fn xlcm(modifier: u32) -> Vec<u8> {
    sub(b"XLCM", &modifier.to_le_bytes())
}

fn cell(id: u32, edid: &str, zone: Option<u32>, refs: &[u8]) -> Vec<u8> {
    cell_with(id, edid, zone, &[], refs)
}

/// Gives the `CELL` record at the start of `cell` an `XLCN`.
fn add_location(cell: &mut Vec<u8>, location: u32) {
    let field = sub(b"XLCN", &location.to_le_bytes());
    let size = u32::from_le_bytes([cell[4], cell[5], cell[6], cell[7]]);
    let end = 24 + size as usize;
    cell.splice(end..end, field.iter().copied());
    cell[4..8].copy_from_slice(&(size + field.len() as u32).to_le_bytes());
}

/// An interior cell with `persistent` references in its persistent
/// group and `refs` in its temporary one.
fn cell_with(id: u32, edid: &str, zone: Option<u32>, persistent: &[u8], refs: &[u8]) -> Vec<u8> {
    let mut body = [sub(b"EDID", &zstr(edid)), sub(b"DATA", &[1, 0])].concat();
    if let Some(z) = zone {
        body.extend(xezn(z));
    }
    let mut v = record(b"CELL", 0, id, &body);
    let label = id.to_le_bytes();
    let mut children = Vec::new();
    if !persistent.is_empty() {
        children.extend(group(label, 8, persistent));
    }
    children.extend(group(label, 9, refs));
    v.extend(group(label, 6, &children));
    v
}

/// The wilds: [`WILDS`] with its persistent cell and two grid cells.
fn wilds() -> Vec<u8> {
    let wrld = record(b"WRLD", 0, WILDS, &sub(b"EDID", &zstr("Wilds")));
    let mut children = record(b"CELL", PERSISTENT, WILDS_PERSISTENT, &[]);
    let label = WILDS_PERSISTENT.to_le_bytes();
    let standing = [
        actor_at(WILDS_WOLF, BANDIT_LOOTED, PERSISTENT, LAIR_AT),
        actor_at(WILDS_STELE, BANDIT_LOOTED, PERSISTENT, [5000.0, 10.0, 0.0]),
        actor_at(
            WILDS_LOST,
            BANDIT_LOOTED,
            PERSISTENT,
            [9.5 * 4096.0, 9.5 * 4096.0, 0.0],
        ),
    ]
    .concat();
    children.extend(group(label, 6, &group(label, 8, &standing)));
    let grid = |id: u32, (x, y): (i32, i32), zone: u32, refs: &[u8]| {
        let mut xclc = x.to_le_bytes().to_vec();
        xclc.extend(y.to_le_bytes());
        xclc.extend(0u32.to_le_bytes());
        let mut c = record(b"CELL", 0, id, &[sub(b"XCLC", &xclc), xezn(zone)].concat());
        if !refs.is_empty() {
            let label = id.to_le_bytes();
            c.extend(group(label, 6, &group(label, 9, refs)));
        }
        c
    };
    let cells = [
        grid(
            WILDS_HOME,
            WILDS_HOME_GRID,
            ZONE_OPEN,
            &actor_at(WILDS_CAMPER, BANDIT_LOOTED, 0, [20.0, 20.0, 0.0]),
        ),
        grid(WILDS_WARD, WILDS_WARD_GRID, ZONE_NEVER, &[]),
    ]
    .concat();
    children.extend(group([0; 4], 4, &group([0; 4], 5, &cells)));
    let mut w = wrld;
    w.extend(group(WILDS.to_le_bytes(), 1, &children));
    group(*b"WRLD", 0, &w)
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
    let acbs_with = |flags: u32| {
        let mut acbs = (0x80 | flags).to_le_bytes().to_vec();
        acbs.extend([0u8; 4]);
        acbs.extend(1000u16.to_le_bytes());
        acbs.extend([0u8; 14]);
        acbs
    };
    let acbs = acbs_with(0);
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
    // Loot: two coins-like items, picked by level.
    let misc = |id: u32, edid: &str| {
        record(
            b"MISC",
            0,
            id,
            &[
                sub(b"EDID", &zstr(edid)),
                sub(b"FULL", &zstr(edid)),
                sub(b"DATA", &[1u32.to_le_bytes(), 0f32.to_le_bytes()].concat()),
            ]
            .concat(),
        )
    };
    f.extend(group(
        *b"MISC",
        0,
        &[misc(LOOT_LOW, "LootLow"), misc(LOOT_HIGH, "LootHigh")].concat(),
    ));
    f.extend(group(
        *b"LVLI",
        0,
        &record(
            b"LVLI",
            0,
            LOOT_LIST,
            &[
                sub(b"EDID", &zstr("LootList")),
                sub(b"LVLD", &[0]),
                sub(b"LVLF", &[0]),
                lvlo(1, LOOT_LOW),
                lvlo(20, LOOT_HIGH),
            ]
            .concat(),
        ),
    ));
    let chest = |id: u32, edid: &str, flags: u8| {
        let mut data = vec![flags];
        data.extend(0f32.to_le_bytes());
        record(
            b"CONT",
            0,
            id,
            &[
                sub(b"EDID", &zstr(edid)),
                sub(
                    b"CNTO",
                    &[LOOT_LIST.to_le_bytes(), 1i32.to_le_bytes()].concat(),
                ),
                sub(b"DATA", &data),
            ]
            .concat(),
        )
    };
    f.extend(group(
        *b"CONT",
        0,
        &[
            chest(CHEST_RESPAWNING, "RespawningChest", 0x02),
            chest(CHEST_KEPT, "KeptChest", 0),
        ]
        .concat(),
    ));
    let snam = |faction: u32| {
        let mut d = faction.to_le_bytes().to_vec();
        d.extend([0, 0, 0, 0]);
        sub(b"SNAM", &d)
    };
    // An aggressive bandit-faction NPC; `loot` gives it [`LOOT_LIST`].
    let npc = |id: u32, edid: &str, acbs: &[u8], loot: bool| {
        let mut b = [
            sub(b"EDID", &zstr(edid)),
            sub(b"ACBS", acbs),
            sub(b"AIDT", &[1u8; 20]),
            snam(BANDIT_FACTION),
        ]
        .concat();
        if loot {
            b.extend(sub(
                b"CNTO",
                &[LOOT_LIST.to_le_bytes(), 1i32.to_le_bytes()].concat(),
            ));
        }
        record(b"NPC_", 0, id, &b)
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
            npc(
                BANDIT_LOOTED,
                "LootedBandit",
                &acbs_with(ACBS_RESPAWN),
                true,
            ),
            npc(
                BANDIT_BOSS,
                "BanditBoss",
                &acbs_with(ACBS_RESPAWN | ACBS_UNIQUE),
                false,
            ),
            npc(HERMIT, "Hermit", &acbs, false),
            npc(
                WARDEN,
                "Warden",
                &acbs_with(ACBS_RESPAWN | ACBS_ESSENTIAL),
                false,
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
    f.extend(group(
        *b"LCTN",
        0,
        &record(b"LCTN", 0, CAVE_LOCATION, &sub(b"EDID", &zstr("CaveLoc"))),
    ));
    let mut cave_cell = cell(CAVE, "Cave", Some(ZONE_OPEN), &cave);
    add_location(&mut cave_cell, CAVE_LOCATION);
    let cells = [
        cave_cell,
        cell(CRYPT, "Crypt", Some(ZONE_OPEN), &actor(CRYPT_GHOUL, &[])),
        cell(SHRINE, "Shrine", Some(ZONE_NEVER), &actor(SHRINE_MONK, &[])),
        cell_with(
            LAIR,
            "Lair",
            Some(ZONE_OPEN),
            &actor_of(LAIR_GUARD, BANDIT_LOOTED, PERSISTENT, &[]),
            &[
                actor_of(LAIR_BANDIT, BANDIT_LOOTED, 0, &[]),
                actor_of(LAIR_BOSS, BANDIT_BOSS, 0, &[]),
                actor_of(LAIR_HERMIT, HERMIT, 0, &[]),
                actor_of(LAIR_WARDEN, WARDEN, 0, &[]),
                placed_container(LAIR_CHEST, CHEST_RESPAWNING),
                placed_container(LAIR_BOX, CHEST_KEPT),
                actor_of(LAIR_PINNED, BANDIT_LOOTED, 0, &[xezn(ZONE_NEVER)]),
                actor_of(LAIR_CORPSE, BANDIT_LOOTED, 0x200, &[]),
            ]
            .concat(),
        ),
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
    f.extend(wilds());
    f
}

/// [`leveling_plugin`] alone, as `Leveling.esm`.
pub fn leveling_world() -> Result<Arc<World<'static>>> {
    world_of(vec![("Leveling.esm", leveling_plugin())])
}
