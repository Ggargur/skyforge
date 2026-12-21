//! A third synthetic plugin for conditions and alias fills: actors in a
//! faction, a location hierarchy with a special reference, linked
//! references and start-game-enabled quests with every fill type.
#![allow(dead_code)]

use std::sync::Arc;

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_records::quest::*;
use sky_world::World;

use super::{P, ctda, ctda_on, dnam, indx, quest_vmad, world_of};

pub const GUARD_NPC: u32 = 0x801;
pub const FACT: u32 = 0x810;
pub const KW_CITY: u32 = 0x840;
pub const KW_HOLD: u32 = 0x841;
pub const REF_TYPE: u32 = 0x850;
pub const CAMP_TYPE: u32 = 0x851;
pub const HOLD: u32 = 0x860;
pub const CITY: u32 = 0x861;
pub const MARKER_BASE: u32 = 0x870;

pub const GUARD_A: u32 = 0xA01;
pub const GUARD_B: u32 = 0xA02;
pub const BOSS_MARKER: u32 = 0xA03;
pub const BAD_LOC: u32 = 0xA04;
pub const LINKER: u32 = 0xA05;
pub const CAMP: u32 = 0xA06;

pub const OTHER_QUEST: u32 = 0xCFF;
pub const FILL_QUEST: u32 = 0xD00;
pub const REFUSED_QUEST: u32 = 0xD02;

const PERSISTENT: u32 = 0x400;
const STARTS_DEAD: u32 = 0x200;
/// Condition type bytes.
const EQ: u8 = 0x00;
const OR: u8 = 0x01;

fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn edid(name: &str) -> Vec<u8> {
    sub(b"EDID", &zstr(name))
}

fn placed(sig: &[u8; 4], id: u32, flags: u32, base: u32, pos: f32, extra: &[Vec<u8>]) -> Vec<u8> {
    let mut b = sub(b"NAME", &base.to_le_bytes());
    for e in extra {
        b.extend(e);
    }
    let data: Vec<u8> = [pos, 0.0, 0.0, 0.0, 0.0, 0.0]
        .iter()
        .flat_map(|x| x.to_le_bytes())
        .collect();
    b.extend(sub(b"DATA", &data));
    record(sig, flags, id, &b)
}

/// A reference alias with `flags` and the given fill/condition subrecords.
fn ref_alias(id: u32, name: &str, flags: u32, body: &[Vec<u8>]) -> Vec<u8> {
    [
        vec![
            sub(b"ALST", &u32s(&[id])),
            sub(b"ALID", &zstr(name)),
            sub(b"FNAM", &u32s(&[flags])),
        ],
        body.to_vec(),
        vec![sub(b"ALED", &[])],
    ]
    .concat()
    .concat()
}

fn loc_alias(id: u32, name: &str, flags: u32, body: &[Vec<u8>]) -> Vec<u8> {
    let mut v = ref_alias(id, name, flags, body);
    v[..4].copy_from_slice(b"ALLS");
    v
}

fn i32s(x: i32) -> Vec<u8> {
    x.to_le_bytes().to_vec()
}

pub fn plugin() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    f.extend(group(
        *b"KYWD",
        0,
        &[
            record(b"KYWD", 0, KW_CITY, &edid("LocTypeCity")),
            record(b"KYWD", 0, KW_HOLD, &edid("LocTypeHold")),
        ]
        .concat(),
    ));
    f.extend(group(
        *b"FACT",
        0,
        &record(b"FACT", 0, FACT, &edid("GuardFaction")),
    ));
    f.extend(group(
        *b"LCRT",
        0,
        &record(b"LCRT", 0, REF_TYPE, &edid("BossMarkerType")),
    ));
    let mut acbs = 1u32.to_le_bytes().to_vec(); // female
    acbs.extend([0u8; 4]);
    acbs.extend(5u16.to_le_bytes());
    acbs.extend([0u8; 14]);
    let mut snam = FACT.to_le_bytes().to_vec();
    snam.extend([1, 0, 0, 0]);
    f.extend(group(
        *b"NPC_",
        0,
        &record(
            b"NPC_",
            0,
            GUARD_NPC,
            &[edid("Guard"), sub(b"ACBS", &acbs), sub(b"SNAM", &snam)].concat(),
        ),
    ));
    f.extend(group(
        *b"STAT",
        0,
        &record(b"STAT", 0, MARKER_BASE, &edid("Marker")),
    ));
    let mut lcsr = u32s(&[REF_TYPE, BOSS_MARKER, 0x900]);
    lcsr.extend([0u8; 4]);
    f.extend(group(
        *b"LCTN",
        0,
        &[
            record(
                b"LCTN",
                0,
                HOLD,
                &[
                    edid("Hold"),
                    sub(b"KSIZ", &u32s(&[1])),
                    sub(b"KWDA", &u32s(&[KW_HOLD])),
                ]
                .concat(),
            ),
            record(
                b"LCTN",
                0,
                CITY,
                &[
                    edid("City"),
                    sub(b"LCSR", &lcsr),
                    sub(b"KSIZ", &u32s(&[1])),
                    sub(b"KWDA", &u32s(&[KW_CITY])),
                    sub(b"PNAM", &u32s(&[HOLD])),
                ]
                .concat(),
            ),
        ]
        .concat(),
    ));

    // Quests. OTHER_QUEST starts first (lower FormID) and fills alias 0.
    let other = [
        edid("OtherQuest"),
        sub(b"DNAM", &dnam(QUEST_START_GAME_ENABLED)),
        ref_alias(0, "Shared", 0, &[sub(b"ALFR", &u32s(&[BOSS_MARKER]))]),
    ]
    .concat();
    let mut alca = 0i16.to_le_bytes().to_vec();
    alca.extend(0u16.to_le_bytes());
    let fill = [
        edid("FillQuest"),
        sub(
            b"VMAD",
            &quest_vmad(
                &[("QF_Fills", vec![("Ready", P::Int(1))])],
                "QF_Fills",
                &[(0, 0, "Fragment_0"), (0, 1, "Fragment_1")],
                FILL_QUEST,
                &[],
            ),
        ),
        sub(b"DNAM", &dnam(QUEST_START_GAME_ENABLED)),
        sub(b"INDX", &indx(0, STAGE_START_UP)),
        // Entry 0: the script variable is set by its VMAD property, and an
        // unknown function (GetIsGhost) passes.
        sub(b"QSDT", &[LOG_COMPLETE_QUEST]),
        ctda(EQ, 1.0, 629, FILL_QUEST, 0),
        sub(b"CIS2", &zstr("::Ready_var")),
        ctda(EQ, 0.0, 237, 0, 0),
        sub(b"QSDT", &[LOG_FAIL_QUEST]),
        // Alias 0: the first living guard in the faction, also forced
        // into alias 9.
        ref_alias(
            0,
            "Guard",
            0,
            &[
                sub(b"ALFI", &i32s(9)),
                ctda(EQ, 1.0, 72, GUARD_NPC, 0),
                ctda(EQ, 1.0, 71, FACT, 0),
            ],
        ),
        // Alias 1: another guard; the only one left is dead.
        ref_alias(
            1,
            "Other",
            ALIAS_OPTIONAL,
            &[ctda(EQ, 1.0, 72, GUARD_NPC, 0)],
        ),
        // Alias 2: the same, dead allowed.
        ref_alias(
            2,
            "Dead",
            ALIAS_ALLOW_DEAD,
            &[ctda(EQ, 1.0, 72, GUARD_NPC, 0)],
        ),
        // Alias 3: the location with the city keyword (OR a failing one).
        loc_alias(
            3,
            "City",
            0,
            &[
                ctda(EQ | OR, 1.0, 562, KW_HOLD + 7, 0),
                ctda(EQ, 1.0, 562, KW_CITY, 0),
            ],
        ),
        // Alias 4: the city's boss marker.
        ref_alias(
            4,
            "Boss marker",
            0,
            &[sub(b"ALFA", &i32s(3)), sub(b"ALRT", &u32s(&[REF_TYPE]))],
        ),
        // Alias 5: the guard's location, up to the one with the hold keyword.
        loc_alias(
            5,
            "Hold",
            0,
            &[sub(b"ALFA", &i32s(0)), sub(b"KNAM", &u32s(&[KW_HOLD]))],
        ),
        // Alias 6: a marker created at the guard.
        ref_alias(
            6,
            "Made",
            0,
            &[
                sub(b"ALCO", &u32s(&[MARKER_BASE])),
                sub(b"ALCA", &alca),
                sub(b"ALCL", &u32s(&[4])),
            ],
        ),
        // Alias 7: the other quest's alias.
        ref_alias(
            7,
            "External",
            ALIAS_ALLOW_REUSE_IN_QUEST,
            &[sub(b"ALEQ", &u32s(&[OTHER_QUEST])), sub(b"ALEA", &i32s(0))],
        ),
        // Alias 8: a linked-ref child of the guard.
        ref_alias(
            8,
            "Near",
            0,
            &[sub(b"ALNA", &i32s(0)), sub(b"ALNT", &u32s(&[0]))],
        ),
        // Alias 9: filled by alias 0.
        ref_alias(9, "Forced", ALIAS_FORCED_BY_ALIASES, &[]),
        // Alias 10: no conditions: left for scripts.
        ref_alias(10, "ForScripts", ALIAS_OPTIONAL, &[]),
        // Alias 11: GetIsAliasRef on the guard alias, run on a reference.
        ref_alias(
            11,
            "Same",
            ALIAS_ALLOW_REUSE_IN_QUEST,
            &[ctda_on(EQ, 1.0, 566, 0, 0, 0, 0, -1)],
        ),
        // Alias 12: a ref of the city with a ref type its LCSR list lacks.
        ref_alias(
            12,
            "Camp",
            0,
            &[sub(b"ALFA", &i32s(3)), sub(b"ALRT", &u32s(&[CAMP_TYPE]))],
        ),
    ]
    .concat();
    let refused = [
        edid("RefusedQuest"),
        sub(b"DNAM", &dnam(QUEST_START_GAME_ENABLED)),
        ref_alias(0, "Nobody", 0, &[ctda(EQ, 1.0, 72, 0x999, 0)]),
    ]
    .concat();
    f.extend(group(
        *b"QUST",
        0,
        &[
            record(b"QUST", 0, OTHER_QUEST, &other),
            record(b"QUST", 0, FILL_QUEST, &fill),
            record(b"QUST", 0, REFUSED_QUEST, &refused),
        ]
        .concat(),
    ));

    let p = PERSISTENT;
    let refs = [
        placed(
            b"ACHR",
            GUARD_A,
            p,
            GUARD_NPC,
            100.0,
            &[sub(b"XLCN", &u32s(&[CITY]))],
        ),
        placed(b"ACHR", GUARD_B, p | STARTS_DEAD, GUARD_NPC, 50.0, &[]),
        placed(
            b"REFR",
            BOSS_MARKER,
            p,
            MARKER_BASE,
            0.0,
            &[sub(b"XLRT", &u32s(&[REF_TYPE]))],
        ),
        // XLCN names a ref type, so the XLRL location is the editor one.
        placed(
            b"REFR",
            BAD_LOC,
            p,
            MARKER_BASE,
            0.0,
            &[
                sub(b"XLCN", &u32s(&[REF_TYPE])),
                sub(b"XLRL", &u32s(&[CITY])),
            ],
        ),
        placed(
            b"REFR",
            LINKER,
            p,
            MARKER_BASE,
            0.0,
            &[
                sub(b"XLKR", &u32s(&[KW_CITY, GUARD_A])),
                sub(b"XLKR", &u32s(&[BOSS_MARKER])),
            ],
        ),
        placed(
            b"REFR",
            CAMP,
            p,
            MARKER_BASE,
            0.0,
            &[
                sub(b"XLRT", &u32s(&[CAMP_TYPE])),
                sub(b"XLCN", &u32s(&[CITY])),
            ],
        ),
    ]
    .concat();
    let label = 0x900u32.to_le_bytes();
    let mut contents = record(b"CELL", 0, 0x900, &edid("FillCell"));
    contents.extend(group(label, 6, &group(label, 8, &refs)));
    let subblock = group(0i32.to_le_bytes(), 3, &contents);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    f
}

pub fn world() -> Arc<World<'static>> {
    world_of(vec![("Fills.esm", plugin())])
}

pub fn runtime() -> (sky_runtime::Runtime, sky_papyrus::MemoryLog) {
    super::runtime_over(world())
}

pub const UPDATE_TYPE: u32 = 0x0100_0852;
pub const UPDATE_QUEST: u32 = 0x0100_0D10;

/// An override of the city that, like vanilla `Update.esm` overrides,
/// carries only its own added special reference (`ACSR`) and no `PNAM`,
/// plus a quest whose alias needs that reference.
pub fn update_plugin() -> Vec<u8> {
    let mut f = tes4(1, 0, &["Fills.esm"], None);
    f.extend(group(
        *b"LCRT",
        0,
        &record(b"LCRT", 0, UPDATE_TYPE, &edid("UpdateType")),
    ));
    let mut acsr = u32s(&[UPDATE_TYPE, LINKER, 0x900]);
    acsr.extend([0u8; 4]);
    f.extend(group(
        *b"LCTN",
        0,
        &record(
            b"LCTN",
            0,
            CITY,
            &[
                edid("City"),
                sub(b"ACSR", &acsr),
                sub(b"KSIZ", &u32s(&[1])),
                sub(b"KWDA", &u32s(&[KW_CITY])),
            ]
            .concat(),
        ),
    ));
    let quest = [
        edid("UpdateQuest"),
        sub(b"DNAM", &dnam(QUEST_START_GAME_ENABLED)),
        loc_alias(0, "City", 0, &[sub(b"ALFL", &u32s(&[CITY]))]),
        ref_alias(
            1,
            "Added",
            0,
            &[sub(b"ALFA", &i32s(0)), sub(b"ALRT", &u32s(&[UPDATE_TYPE]))],
        ),
    ]
    .concat();
    f.extend(group(
        *b"QUST",
        0,
        &record(b"QUST", 0, UPDATE_QUEST, &quest),
    ));
    f
}

pub fn runtime_with_update() -> (sky_runtime::Runtime, sky_papyrus::MemoryLog) {
    super::runtime_over(world_of(vec![
        ("Fills.esm", plugin()),
        ("FillsUpdate.esm", update_plugin()),
    ]))
}
