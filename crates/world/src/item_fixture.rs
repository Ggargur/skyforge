//! A synthetic plugin with items, for tests here and downstream (feature
//! `testutil`): one item of each kind, leveled lists, a chest that starts
//! with some of them, an NPC that carries some, and a room where they lie
//! about, one of them owned.
//!
//! Every id is in `Items.esm`, plugin 0 of [`items_world`].

use std::sync::Arc;

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;

use crate::testutil::world_of;
use crate::{Result, World};

pub const SWORD: u32 = 0x810;
pub const CUIRASS: u32 = 0x811;
pub const POTION: u32 = 0x812;
pub const POISON: u32 = 0x813;
pub const APPLE: u32 = 0x814;
pub const BOOK: u32 = 0x815;
pub const KEY: u32 = 0x816;
pub const TORCH: u32 = 0x817;
/// A light that cannot be carried: no item.
pub const LANTERN: u32 = 0x818;
pub const COIN: u32 = 0x819;
pub const ARROW: u32 = 0x81A;
pub const GEM: u32 = 0x81B;
/// A creature's weapon: not playable.
pub const CLAW: u32 = 0x81C;
/// A skill book: one level in Destruction (actor value 20).
pub const SKILL_BOOK: u32 = 0x81D;
/// A spell tome teaching [`FLAMES`].
pub const TOME: u32 = 0x81E;
/// A spell (`SPEL`).
pub const FLAMES: u32 = 0x81F;

/// One of [`SWORD`] and [`CUIRASS`].
pub const LVL_GEAR: u32 = 0x820;
/// Five [`COIN`]s a roll, rolled once for each of its count.
pub const LVL_COINS: u32 = 0x821;
/// Use all: two [`POTION`]s (level 1), a [`BOOK`] (level 5) and a roll
/// of [`LVL_GEAR`] (level 1).
pub const LVL_ALL: u32 = 0x822;
/// Never gives anything (chance none 100).
pub const LVL_NOTHING: u32 = 0x823;

/// Ten [`COIN`]s, [`LVL_ALL`], three of [`LVL_COINS`] and
/// [`LVL_NOTHING`]; respawns.
pub const CHEST: u32 = 0x830;
pub const NPC: u32 = 0x840;
pub const OUTFIT: u32 = 0x841;
/// Clothes (`ARMO`) no one has to begin with, and the outfit of them.
pub const RAGS: u32 = 0x842;
pub const RAGS_OUTFIT: u32 = 0x843;
/// An explosion.
pub const BOOM: u32 = 0x850;
/// Plants: an apple bush, a purse (rolls [`LVL_COINS`]) and one that
/// gives nothing in spring (season 0).
pub const BUSH: u32 = 0x860;
pub const PURSE: u32 = 0x861;
pub const WINTER_BUSH: u32 = 0x862;

pub const ROOM: u32 = 0x900;
/// [`SWORD`], owned by [`NPC`].
pub const ROOM_SWORD: u32 = 0xA00;
pub const ROOM_POTION: u32 = 0xA01;
pub const ROOM_CHEST: u32 = 0xA02;
pub const ROOM_TORCH: u32 = 0xA03;
/// Twelve [`ARROW`]s (`XCNT`).
pub const ROOM_ARROWS: u32 = 0xA04;
pub const ROOM_NPC: u32 = 0xA05;
/// [`BUSH`], [`NPC`]'s own; [`PURSE`]; [`WINTER_BUSH`].
pub const ROOM_BUSH: u32 = 0xA06;
pub const ROOM_PURSE: u32 = 0xA07;
pub const ROOM_WINTER_BUSH: u32 = 0xA08;
/// [`ROOM_CHEST`]'s position.
pub const CHEST_AT: [f32; 3] = [100.0, 0.0, 0.0];

/// The global id of an `Items.esm` local id.
pub fn iid(local: u32) -> GlobalFormId {
    GlobalFormId::new(0, local)
}

fn le(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn vw(value: u32, weight: f32) -> Vec<u8> {
    [value.to_le_bytes(), weight.to_le_bytes()].concat()
}

fn rec(sig: &[u8; 4], flags: u32, id: u32, edid: &str, name: &str, rest: &[Vec<u8>]) -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr(edid));
    b.extend(sub(b"FULL", &zstr(name)));
    for r in rest {
        b.extend(r);
    }
    record(sig, flags, id, &b)
}

fn lvlo(level: u16, form: u32, count: u16) -> Vec<u8> {
    let mut d = level.to_le_bytes().to_vec();
    d.extend([0, 0]);
    d.extend(form.to_le_bytes());
    d.extend(count.to_le_bytes());
    d.extend([0, 0]);
    sub(b"LVLO", &d)
}

fn lvli(id: u32, chance_none: u8, flags: u8, entries: &[Vec<u8>]) -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr(&format!("Lvl{id:X}")));
    b.extend(sub(b"LVLD", &[chance_none]));
    b.extend(sub(b"LVLF", &[flags]));
    for e in entries {
        b.extend(e);
    }
    record(b"LVLI", 0, id, &b)
}

fn light(id: u32, edid: &str, flags: u32) -> Vec<u8> {
    let mut d = vec![0u8; 12];
    d.extend(flags.to_le_bytes());
    d.extend([0u8; 24]);
    d.extend(vw(2, 1.0));
    rec(b"LIGH", 0, id, edid, edid, &[sub(b"DATA", &d)])
}

fn alch(id: u32, edid: &str, name: &str, flags: u32) -> Vec<u8> {
    let mut enit = 17u32.to_le_bytes().to_vec();
    enit.extend(flags.to_le_bytes());
    enit.extend([0u8; 12]);
    rec(
        b"ALCH",
        0,
        id,
        edid,
        name,
        &[sub(b"DATA", &0.5f32.to_le_bytes()), sub(b"ENIT", &enit)],
    )
}

fn placed(id: u32, base: u32, pos: [f32; 3], extra: &[Vec<u8>]) -> Vec<u8> {
    let mut b = sub(b"NAME", &base.to_le_bytes());
    for e in extra {
        b.extend(e);
    }
    let data: Vec<u8> = pos
        .iter()
        .chain(&[0.0; 3])
        .flat_map(|x: &f32| x.to_le_bytes())
        .collect();
    b.extend(sub(b"DATA", &data));
    record(if base == NPC { b"ACHR" } else { b"REFR" }, 0, id, &b)
}

/// `Items.esm`'s bytes.
pub fn items_plugin() -> Vec<u8> {
    items_plugin_with(&[])
}

/// `Items.esm`'s bytes, with `chest_extra` subrecords (a `VMAD`) on
/// [`ROOM_CHEST`].
pub fn items_plugin_with(chest_extra: &[Vec<u8>]) -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    let mut weap_data = vw(25, 9.0);
    weap_data.extend(7u16.to_le_bytes());
    let mut dnam = vec![1u8, 0, 0, 0];
    dnam.extend([0u8; 96]);
    let mut claw_dnam = dnam.clone();
    claw_dnam[12] = 0x80;
    f.extend(group(
        *b"WEAP",
        0,
        &[
            rec(
                b"WEAP",
                0,
                SWORD,
                "IronSword",
                "Iron Sword",
                &[sub(b"DATA", &weap_data), sub(b"DNAM", &dnam)],
            ),
            rec(
                b"WEAP",
                0,
                CLAW,
                "Claw",
                "Claw",
                &[sub(b"DATA", &weap_data), sub(b"DNAM", &claw_dnam)],
            ),
        ]
        .concat(),
    ));
    let mut bod2 = (1u32 << 2).to_le_bytes().to_vec();
    bod2.extend(1u32.to_le_bytes());
    let cuirass = rec(
        b"ARMO",
        0,
        CUIRASS,
        "IronCuirass",
        "Iron Armor",
        &[
            sub(b"BOD2", &bod2),
            sub(b"DATA", &vw(125, 30.0)),
            sub(b"DNAM", &2500i32.to_le_bytes()),
        ],
    );
    let rags = rec(
        b"ARMO",
        0,
        RAGS,
        "Rags",
        "Rags",
        &[sub(b"BOD2", &bod2), sub(b"DATA", &vw(1, 1.0))],
    );
    f.extend(group(*b"ARMO", 0, &[cuirass, rags].concat()));
    let mut ammo = le(&[0, 0]);
    ammo.extend(8.0f32.to_le_bytes());
    ammo.extend(1u32.to_le_bytes());
    ammo.extend(0.0f32.to_le_bytes());
    f.extend(group(
        *b"AMMO",
        0,
        &rec(
            b"AMMO",
            0,
            ARROW,
            "IronArrow",
            "Iron Arrow",
            &[sub(b"DATA", &ammo)],
        ),
    ));
    f.extend(group(
        *b"ALCH",
        0,
        &[
            alch(POTION, "Potion", "Potion of Healing", 0),
            alch(POISON, "Poison", "Weak Poison", 0x2_0000),
            alch(APPLE, "Apple", "Red Apple", 2),
        ]
        .concat(),
    ));
    let book_data = |flags: u8, teaches: u32, value: u32| {
        let mut d = vec![flags, 0, 0, 0];
        d.extend(teaches.to_le_bytes());
        d.extend(vw(value, 1.0));
        d
    };
    f.extend(group(
        *b"BOOK",
        0,
        &[
            rec(
                b"BOOK",
                0,
                BOOK,
                "Book",
                "A Book",
                &[
                    sub(
                        b"DESC",
                        &zstr("<p>Page one.</p>[pagebreak]<p>Page two.</p>"),
                    ),
                    sub(b"DATA", &book_data(0, u32::MAX, 30)),
                ],
            ),
            // Actor value 20: Destruction.
            rec(
                b"BOOK",
                0,
                SKILL_BOOK,
                "SkillBook",
                "A Skill Book",
                &[sub(b"DATA", &book_data(1, 20, 50))],
            ),
            rec(
                b"BOOK",
                0,
                TOME,
                "SpellTomeFlames",
                "Spell Tome: Flames",
                &[sub(b"DATA", &book_data(4, FLAMES, 25))],
            ),
        ]
        .concat(),
    ));
    f.extend(group(
        *b"SPEL",
        0,
        &rec(b"SPEL", 0, FLAMES, "Flames", "Flames", &[]),
    ));
    f.extend(group(
        *b"KEYM",
        0,
        &rec(
            b"KEYM",
            0,
            KEY,
            "Key",
            "Chest Key",
            &[sub(b"DATA", &vw(0, 0.0))],
        ),
    ));
    f.extend(group(
        *b"LIGH",
        0,
        &[light(TORCH, "Torch", 2), light(LANTERN, "Lantern", 0)].concat(),
    ));
    f.extend(group(
        *b"MISC",
        0,
        &rec(
            b"MISC",
            0,
            COIN,
            "Coin",
            "Coin",
            &[sub(b"DATA", &vw(1, 0.0))],
        ),
    ));
    f.extend(group(
        *b"SLGM",
        0,
        &rec(
            b"SLGM",
            0,
            GEM,
            "Gem",
            "Petty Soul Gem",
            &[sub(b"DATA", &vw(10, 0.1))],
        ),
    ));
    f.extend(group(
        *b"LVLI",
        0,
        &[
            lvli(LVL_GEAR, 0, 0, &[lvlo(1, SWORD, 1), lvlo(1, CUIRASS, 1)]),
            lvli(LVL_COINS, 0, 2, &[lvlo(1, COIN, 5)]),
            lvli(
                LVL_ALL,
                0,
                4,
                &[lvlo(1, POTION, 2), lvlo(5, BOOK, 1), lvlo(1, LVL_GEAR, 1)],
            ),
            lvli(LVL_NOTHING, 100, 0, &[lvlo(1, SWORD, 1)]),
        ]
        .concat(),
    ));
    let plant = |id, name, ingredient: u32, chance: [u8; 4]| {
        let fields = [
            sub(b"PFIG", &ingredient.to_le_bytes()),
            sub(b"PFPC", &chance),
        ];
        rec(b"FLOR", 0, id, name, name, &fields)
    };
    let plants = [
        plant(BUSH, "Bush", APPLE, [100; 4]),
        plant(PURSE, "Purse", LVL_COINS, [0; 4]),
        plant(WINTER_BUSH, "WinterBush", APPLE, [0, 100, 100, 100]),
    ];
    f.extend(group(*b"FLOR", 0, &plants.concat()));
    f.extend(group(
        *b"EXPL",
        0,
        &rec(b"EXPL", 0, BOOM, "Boom", "Boom", &[]),
    ));
    let mut cont_data = vec![2u8];
    cont_data.extend(0.0f32.to_le_bytes());
    f.extend(group(
        *b"CONT",
        0,
        &rec(
            b"CONT",
            0,
            CHEST,
            "Chest",
            "Chest",
            &[
                sub(b"CNTO", &le(&[COIN, 10])),
                sub(b"CNTO", &le(&[LVL_ALL, 1])),
                sub(b"CNTO", &le(&[LVL_COINS, 3])),
                sub(b"CNTO", &le(&[LVL_NOTHING, 1])),
                sub(b"DATA", &cont_data),
            ],
        ),
    ));
    let outfit = |id, name, armor| {
        let body = [sub(b"EDID", &zstr(name)), sub(b"INAM", &le(&[armor]))];
        record(b"OTFT", 0, id, &body.concat())
    };
    let outfits = [
        outfit(OUTFIT, "Outfit", CUIRASS),
        outfit(RAGS_OUTFIT, "RagsOutfit", RAGS),
    ];
    f.extend(group(*b"OTFT", 0, &outfits.concat()));
    f.extend(group(
        *b"NPC_",
        0,
        &rec(
            b"NPC_",
            0,
            NPC,
            "Owner",
            "Owner",
            &[
                sub(b"CNTO", &le(&[SWORD, 1])),
                sub(b"CNTO", &le(&[LVL_COINS, 2])),
                sub(b"DOFT", &le(&[OUTFIT])),
            ],
        ),
    ));
    let refs = [
        placed(ROOM_SWORD, SWORD, [0.0; 3], &[sub(b"XOWN", &le(&[NPC]))]),
        placed(ROOM_POTION, POTION, [10.0, 0.0, 0.0], &[]),
        placed(ROOM_CHEST, CHEST, CHEST_AT, chest_extra),
        placed(ROOM_TORCH, TORCH, [20.0, 0.0, 0.0], &[]),
        placed(
            ROOM_ARROWS,
            ARROW,
            [30.0, 0.0, 0.0],
            &[sub(b"XCNT", &12i32.to_le_bytes())],
        ),
        placed(ROOM_NPC, NPC, [40.0, 0.0, 0.0], &[]),
        placed(
            ROOM_BUSH,
            BUSH,
            [50.0, 0.0, 0.0],
            &[sub(b"XOWN", &le(&[NPC]))],
        ),
        placed(ROOM_PURSE, PURSE, [60.0, 0.0, 0.0], &[]),
        placed(ROOM_WINTER_BUSH, WINTER_BUSH, [70.0, 0.0, 0.0], &[]),
    ]
    .concat();
    let body = [
        sub(b"EDID", &zstr("ItemRoom")),
        sub(b"FULL", &zstr("Item Room")),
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

/// [`items_plugin`] alone, as `Items.esm`.
pub fn items_world() -> Result<Arc<World<'static>>> {
    world_of(vec![("Items.esm", items_plugin())])
}
