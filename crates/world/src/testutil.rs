//! A synthetic plugin with doors, for tests here and downstream (feature
//! `testutil`): an inn (interior) with a load door to a town exterior, a
//! locked load door to a cellar (interior), a door that swings, a wall,
//! a chest, an innkeeper and a bottle.
//!
//! Every id is in `Doors.esm`, plugin 0 of [`doors_world`].

use std::sync::Arc;

use sky_esp::Plugin;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::{GlobalFormId, LoadOrder, PluginInfo};

use crate::{Error, Result, World};

pub const LOAD_DOOR_BASE: u32 = 0x800;
pub const SWING_DOOR_BASE: u32 = 0x801;
pub const WALL_BASE: u32 = 0x802;
pub const CHEST_BASE: u32 = 0x803;
pub const INNKEEPER_BASE: u32 = 0x804;
pub const BOTTLE_BASE: u32 = 0x805;

pub const INN: u32 = 0x900;
pub const CELLAR: u32 = 0x901;
pub const TOWN: u32 = 0x3C;
pub const TOWN_PERSISTENT: u32 = 0xD00;
pub const TOWN_CELL: u32 = 0x910;
/// Grid of [`TOWN_CELL`].
pub const TOWN_GRID: (i32, i32) = (1, 2);

/// Inn: load door to the town, arriving at [`TOWN_ARRIVAL`].
pub const INN_FRONT_DOOR: u32 = 0xA00;
pub const INN_SWING_DOOR: u32 = 0xA01;
pub const INN_WALL: u32 = 0xA02;
/// Inn: locked (level 50) load door to the cellar.
pub const INN_CELLAR_DOOR: u32 = 0xA03;
pub const INN_CHEST: u32 = 0xA04;
pub const INNKEEPER: u32 = 0xA05;
pub const INN_BOTTLE: u32 = 0xA06;
/// Town: the inn's door outside, leading back in to [`INN_ARRIVAL`].
pub const TOWN_INN_DOOR: u32 = 0xA10;
/// Town: a persistent load door (in the worldspace's persistent cell).
pub const TOWN_GATE: u32 = 0xA11;
/// Cellar: the door back up to the inn.
pub const CELLAR_DOOR: u32 = 0xA20;
/// Cellar: a deleted load door (a door linked to it leads nowhere).
pub const GHOST_DOOR: u32 = 0xA21;
/// A deleted interior cell holding [`GONE_DOOR`].
pub const GONE_CELL: u32 = 0x902;
pub const GONE_DOOR: u32 = 0xA30;
/// An interior cell whose `XCLL` is malformed, so assembling it fails,
/// holding [`BAD_DOOR`].
pub const BAD_CELL: u32 = 0x903;
pub const BAD_DOOR: u32 = 0xA40;
/// Town: the exterior cell east of [`TOWN_CELL`], whose `XCLL` is
/// malformed so loading it fails.
pub const BROKEN_CELL: u32 = 0x911;
pub const BROKEN_GRID: (i32, i32) = (TOWN_GRID.0 + 1, TOWN_GRID.1);

/// Where the inn's front door puts the player (feet) and its angles.
pub const TOWN_ARRIVAL: ([f32; 3], [f32; 3]) = ([5000.0, 9000.0, 10.0], [0.0, 0.0, 1.0]);
/// Where the town's inn door puts the player.
pub const INN_ARRIVAL: ([f32; 3], [f32; 3]) = ([10.0, 20.0, 0.0], [0.0, 0.0, 0.5]);
/// Where the cellar door (in the inn) puts the player.
pub const CELLAR_ARRIVAL: ([f32; 3], [f32; 3]) = ([0.0, 0.0, -100.0], [0.0, 0.0, 0.0]);
/// XTEL flag bits stored on the inn's front door (`0x1` "no alarm").
pub const FRONT_DOOR_XTEL_FLAGS: u32 = 1;
/// Lock level of [`INN_CELLAR_DOOR`].
pub const CELLAR_LOCK_LEVEL: u8 = 50;

const PERSISTENT: u32 = 0x400;
const DELETED: u32 = 0x20;

/// The global id of a `Doors.esm` local id.
pub fn gid(local: u32) -> GlobalFormId {
    GlobalFormId::new(0, local)
}

fn f32s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// `XTEL`: destination door, position, rotation, flags (32 bytes), plus
/// the SSE trailing form id when `extra` is given (36 bytes).
pub fn xtel(door: u32, at: ([f32; 3], [f32; 3]), flags: u32, extra: Option<u32>) -> Vec<u8> {
    let mut d = door.to_le_bytes().to_vec();
    d.extend(f32s(&at.0));
    d.extend(f32s(&at.1));
    d.extend(flags.to_le_bytes());
    if let Some(e) = extra {
        d.extend(e.to_le_bytes());
    }
    d
}

/// `XLOC` (SSE, 20 bytes): level, key, flags.
pub fn xloc(level: u8) -> Vec<u8> {
    let mut d = vec![level, 0, 0, 0];
    d.extend(0u32.to_le_bytes());
    d.extend([0u8; 12]);
    d
}

fn base(sig: &[u8; 4], id: u32, edid: &str, full: Option<&str>, model: Option<&str>) -> Vec<u8> {
    let mut b = sub(b"EDID", &zstr(edid));
    if let Some(f) = full {
        b.extend(sub(b"FULL", &zstr(f)));
    }
    if let Some(m) = model {
        b.extend(sub(b"MODL", &zstr(m)));
    }
    record(sig, 0, id, &b)
}

fn placed(
    sig: &[u8; 4],
    id: u32,
    flags: u32,
    base: u32,
    pos: [f32; 3],
    extra: &[Vec<u8>],
) -> Vec<u8> {
    let mut b = sub(b"NAME", &base.to_le_bytes());
    for e in extra {
        b.extend(e);
    }
    b.extend(sub(b"DATA", &f32s(&[pos, [0.0; 3]].concat())));
    record(sig, flags, id, &b)
}

/// [`BAD_CELL`] with its door.
fn bad_cell() -> Vec<u8> {
    let body = [
        sub(b"EDID", &zstr("Bad")),
        sub(b"DATA", &[1, 0]),
        sub(b"XCLL", &[0; 3]),
    ]
    .concat();
    let mut v = record(b"CELL", 0, BAD_CELL, &body);
    let label = BAD_CELL.to_le_bytes();
    let door = placed(b"REFR", BAD_DOOR, 0, LOAD_DOOR_BASE, [0.0; 3], &[]);
    v.extend(group(label, 6, &group(label, 9, &door)));
    v
}

fn interior(id: u32, edid: &str, full: &str, refs: &[u8]) -> Vec<u8> {
    interior_owned(id, edid, full, None, refs)
}

/// An interior cell, owned by `owner` (`XOWN`) when given.
fn interior_owned(id: u32, edid: &str, full: &str, owner: Option<u32>, refs: &[u8]) -> Vec<u8> {
    let mut body = [
        sub(b"EDID", &zstr(edid)),
        sub(b"FULL", &zstr(full)),
        sub(b"DATA", &[1, 0]),
    ]
    .concat();
    if let Some(o) = owner {
        body.extend(sub(b"XOWN", &o.to_le_bytes()));
    }
    let mut v = record(b"CELL", 0, id, &body);
    let label = id.to_le_bytes();
    v.extend(group(label, 6, &group(label, 9, refs)));
    v
}

/// The town's location, part of [`HOLD_LOCATION`], in
/// [`located_doors_world`].
pub const TOWN_LOCATION: u32 = 0x920;
pub const HOLD_LOCATION: u32 = 0x921;
/// Inn, in [`located_doors_world`]: a temporary actor who persists with
/// [`TOWN_LOCATION`].
pub const INN_PATRON: u32 = 0xA07;

/// `Doors.esm`'s bytes.
pub fn doors_plugin() -> Vec<u8> {
    plugin(false)
}

/// [`doors_world`], its town cell in [`TOWN_LOCATION`] and
/// [`INN_PATRON`] in the inn.
pub fn located_doors_world() -> Result<Arc<World<'static>>> {
    world_of(vec![("Doors.esm", plugin(true))])
}

/// [`doors_plugin`], with the locations when `located`.
fn plugin(located: bool) -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    f.extend(group(
        *b"STAT",
        0,
        &base(b"STAT", WALL_BASE, "Wall", None, Some("Walls\\Wall.nif")),
    ));
    f.extend(group(
        *b"DOOR",
        0,
        &[
            base(
                b"DOOR",
                LOAD_DOOR_BASE,
                "LoadDoor",
                Some("Door"),
                Some("Doors\\LoadDoor.nif"),
            ),
            base(
                b"DOOR",
                SWING_DOOR_BASE,
                "SwingDoor",
                Some("Swing Door"),
                Some("Doors\\SwingDoor.nif"),
            ),
        ]
        .concat(),
    ));
    f.extend(group(
        *b"CONT",
        0,
        &base(
            b"CONT",
            CHEST_BASE,
            "Chest",
            Some("Chest"),
            Some("Clutter\\Chest.nif"),
        ),
    ));
    f.extend(group(
        *b"MISC",
        0,
        &base(
            b"MISC",
            BOTTLE_BASE,
            "Bottle",
            Some("Bottle"),
            Some("Clutter\\Bottle.nif"),
        ),
    ));
    f.extend(group(
        *b"NPC_",
        0,
        &base(b"NPC_", INNKEEPER_BASE, "Innkeeper", Some("Hulda"), None),
    ));

    let patron = placed(
        b"ACHR",
        INN_PATRON,
        0,
        INNKEEPER_BASE,
        [60.0, 60.0, 0.0],
        &[sub(b"XLCN", &TOWN_LOCATION.to_le_bytes())],
    );
    if located {
        let town = [
            sub(b"EDID", &zstr("Town")),
            sub(b"PNAM", &HOLD_LOCATION.to_le_bytes()),
        ]
        .concat();
        let locations = [
            record(b"LCTN", 0, TOWN_LOCATION, &town),
            record(b"LCTN", 0, HOLD_LOCATION, &sub(b"EDID", &zstr("Hold"))),
        ];
        f.extend(group(*b"LCTN", 0, &locations.concat()));
    }

    let inn_refs = [
        placed(
            b"REFR",
            INN_FRONT_DOOR,
            0,
            LOAD_DOOR_BASE,
            [0.0; 3],
            &[sub(
                b"XTEL",
                &xtel(TOWN_INN_DOOR, TOWN_ARRIVAL, FRONT_DOOR_XTEL_FLAGS, Some(0)),
            )],
        ),
        placed(
            b"REFR",
            INN_SWING_DOOR,
            0,
            SWING_DOOR_BASE,
            [200.0, 0.0, 0.0],
            &[],
        ),
        placed(b"REFR", INN_WALL, 0, WALL_BASE, [100.0, 0.0, 0.0], &[]),
        placed(
            b"REFR",
            INN_CELLAR_DOOR,
            0,
            LOAD_DOOR_BASE,
            [0.0, 300.0, 0.0],
            &[
                sub(b"XTEL", &xtel(CELLAR_DOOR, CELLAR_ARRIVAL, 0, None)),
                sub(b"XLOC", &xloc(CELLAR_LOCK_LEVEL)),
            ],
        ),
        placed(b"REFR", INN_CHEST, 0, CHEST_BASE, [0.0, -200.0, 0.0], &[]),
        placed(
            b"ACHR",
            INNKEEPER,
            0,
            INNKEEPER_BASE,
            [50.0, 50.0, 0.0],
            &[],
        ),
        placed(b"REFR", INN_BOTTLE, 0, BOTTLE_BASE, [60.0, 0.0, 40.0], &[]),
        if located { patron } else { Vec::new() },
    ]
    .concat();
    let cellar_refs = placed(
        b"REFR",
        CELLAR_DOOR,
        0,
        LOAD_DOOR_BASE,
        [0.0; 3],
        &[sub(
            b"XTEL",
            &xtel(
                INN_CELLAR_DOOR,
                ([0.0, 250.0, 0.0], [0.0, 0.0, 3.0]),
                0,
                Some(0),
            ),
        )],
    );
    let cellar_refs = [
        cellar_refs,
        placed(b"REFR", GHOST_DOOR, DELETED, LOAD_DOOR_BASE, [0.0; 3], &[]),
    ]
    .concat();
    let gone_refs = placed(b"REFR", GONE_DOOR, 0, LOAD_DOOR_BASE, [0.0; 3], &[]);
    let mut gone = interior(GONE_CELL, "Gone", "Gone", &gone_refs);
    // The record header's flags sit after the signature and size.
    gone[8..12].copy_from_slice(&DELETED.to_le_bytes());
    let cells = [
        interior(INN, "Inn", "The Inn", &inn_refs),
        // The innkeeper's own: private to the player.
        interior_owned(
            CELLAR,
            "InnCellar",
            "Cellar",
            Some(INNKEEPER_BASE),
            &cellar_refs,
        ),
        gone,
        bad_cell(),
    ]
    .concat();
    let subblock = group(0i32.to_le_bytes(), 3, &cells);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));

    // The town: worldspace, persistent cell, one exterior cell.
    let wrld = record(
        b"WRLD",
        0,
        TOWN,
        &[sub(b"EDID", &zstr("Town")), sub(b"FULL", &zstr("Town"))].concat(),
    );
    let mut children = record(b"CELL", PERSISTENT, TOWN_PERSISTENT, &[]);
    let label = TOWN_PERSISTENT.to_le_bytes();
    children.extend(group(
        label,
        6,
        &group(
            label,
            8,
            &placed(
                b"REFR",
                TOWN_GATE,
                PERSISTENT,
                LOAD_DOOR_BASE,
                [4200.0, 100.0, 0.0],
                &[sub(b"XTEL", &xtel(INN_FRONT_DOOR, INN_ARRIVAL, 0, None))],
            ),
        ),
    ));
    let mut xclc = TOWN_GRID.0.to_le_bytes().to_vec();
    xclc.extend(TOWN_GRID.1.to_le_bytes());
    xclc.extend(0u32.to_le_bytes());
    let mut town = sub(b"XCLC", &xclc);
    if located {
        town.extend(sub(b"XLCN", &TOWN_LOCATION.to_le_bytes()));
    }
    let mut cell = record(b"CELL", 0, TOWN_CELL, &town);
    let label = TOWN_CELL.to_le_bytes();
    cell.extend(group(
        label,
        6,
        &group(
            label,
            9,
            &placed(
                b"REFR",
                TOWN_INN_DOOR,
                0,
                LOAD_DOOR_BASE,
                [5000.0, 9000.0, 0.0],
                &[sub(b"XTEL", &xtel(INN_FRONT_DOOR, INN_ARRIVAL, 0, None))],
            ),
        ),
    ));
    let mut xclc = BROKEN_GRID.0.to_le_bytes().to_vec();
    xclc.extend(BROKEN_GRID.1.to_le_bytes());
    xclc.extend(0u32.to_le_bytes());
    let broken = record(
        b"CELL",
        0,
        BROKEN_CELL,
        &[sub(b"XCLC", &xclc), sub(b"XCLL", &[0; 3])].concat(),
    );
    children.extend(group(
        [0; 4],
        4,
        &group([0; 4], 5, &[cell, broken].concat()),
    ));
    let mut w = wrld;
    w.extend(group(TOWN.to_le_bytes(), 1, &children));
    f.extend(group(*b"WRLD", 0, &w));
    f
}

/// A world over `files` in this load order. The bytes are leaked so the
/// world can be `'static` (tests only).
pub fn world_of(files: Vec<(&str, Vec<u8>)>) -> Result<Arc<World<'static>>> {
    let mut infos = Vec::new();
    let mut plugins = Vec::new();
    let names: Vec<String> = files.iter().map(|(n, _)| (*n).to_owned()).collect();
    for (name, data) in files {
        let bytes: &'static [u8] = Vec::leak(data);
        infos.push(PluginInfo::from_bytes(name, bytes)?);
        plugins.push(Plugin::from_bytes(bytes)?);
    }
    let (order, report) = LoadOrder::build(infos, &names);
    if !report.is_clean() {
        return Err(Error::BadLoadOrder(format!("{:?}", report.issues)));
    }
    Ok(Arc::new(World::build(order, plugins)?))
}

/// [`doors_plugin`] alone, as `Doors.esm`.
pub fn doors_world() -> Result<Arc<World<'static>>> {
    world_of(vec![("Doors.esm", doors_plugin())])
}

/// Four interiors, as `Ways.esm`: from the first, a short way to the third
/// through the second, and a longer one through the fourth into the second.
/// Door `0x{cell}{n}` is door `n` of that cell (cells 1 to 4). Door 0x32
/// leads to 0x11, which leads elsewhere.
pub fn ways_world() -> Result<Arc<World<'static>>> {
    ways_world_with(&[])
}

/// The Minimal Use door base of [`ways_world_with`].
pub const MINIMAL_DOOR_BASE: u32 = 0x700;

/// [`ways_world`] with the doors in `minimal` placed from a Minimal Use
/// base.
pub fn ways_world_with(minimal: &[u32]) -> Result<Arc<World<'static>>> {
    let doors: [&[(u32, u32)]; 4] = [
        &[(0x11, 0x21), (0x12, 0x41)],
        &[(0x21, 0x11), (0x22, 0x31), (0x23, 0x42)],
        &[(0x31, 0x22), (0x32, 0x11)],
        &[(0x41, 0x12), (0x42, 0x23)],
    ];
    let cells: Vec<u8> = (1u32..)
        .zip(doors)
        .flat_map(|(cell, doors)| {
            let refs: Vec<u8> = doors
                .iter()
                .flat_map(|&(id, to)| {
                    let link = xtel(to, ([0.0; 3], [0.0; 3]), 0, None);
                    let link = sub(b"XTEL", &link);
                    let base = if minimal.contains(&id) {
                        MINIMAL_DOOR_BASE
                    } else {
                        LOAD_DOOR_BASE
                    };
                    placed(b"REFR", id, 0, base, [0.0; 3], &[link])
                })
                .collect();
            interior(cell, "Room", "Room", &refs)
        })
        .collect();
    let mut f = tes4(1, 0, &[], None);
    // Minimal Use and Automatic.
    let fnam = sub(b"FNAM", &[0x0a]);
    let door = record(b"DOOR", 0, MINIMAL_DOOR_BASE, &fnam);
    f.extend(group(*b"DOOR", 0, &door));
    let subblock = group(0i32.to_le_bytes(), 3, &cells);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    world_of(vec![("Ways.esm", f)])
}
