//! A synthetic plugin with map markers, for tests here and downstream
//! (feature `testutil`): a worldspace with four, a child that uses its
//! map data with one of its own, a child that does not, two that have the
//! flag but lie elsewhere, and the discovery settings. Every id is in
//! `Markers.esm`, plugin 0 of [`marker_world`].

use std::sync::Arc;

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;

use crate::testutil::world_of;
use crate::{Result, World};

pub const SKYRIM: u32 = 0x3C;
/// A child of [`SKYRIM`] that uses its map data.
pub const CITY_WORLD: u32 = 0x3D;
/// A child of [`SKYRIM`] that does not.
pub const CAVE_WORLD: u32 = 0x3E;
/// A child that uses its map data, with an `ONAM` offset.
pub const OFFSET_WORLD: u32 = 0x3F;
/// A child that uses its map data but is no small world.
pub const APART_WORLD: u32 = 0x40;
/// On the map but not travelled to (`FNAM` 1), a town with `XRDS` 1000.
pub const TOWN: u32 = 0xC00;
/// Hidden (`FNAM` 0), a cave with no `XRDS`.
pub const CAVE: u32 = 0xC01;
/// Already discovered (`FNAM` 3).
pub const CITY: u32 = 0xC02;
/// Initially disabled, next to [`TOWN`].
pub const RUIN: u32 = 0xC03;
/// A persistent reference that is no marker.
pub const ROCK: u32 = 0xC04;
/// The marker of [`CITY_WORLD`] itself.
pub const INNER: u32 = 0xC05;
/// The heading marker [`CITY`] links to, where fast travel arrives.
pub const HEADING: u32 = 0xC06;
pub const HEADING_AT: [f32; 3] = [-50_300.0, 0.0, 40.0];
/// The heading's rotation about z, radians.
pub const HEADING_TURN: f32 = 1.0;
pub const TOWN_AT: [f32; 3] = [10_000.0, 10_000.0, 0.0];
pub const CAVE_AT: [f32; 3] = [30_000.0, 10_000.0, 0.0];
pub const CITY_AT: [f32; 3] = [-50_000.0, 0.0, 0.0];
pub const RUIN_AT: [f32; 3] = [10_200.0, 10_000.0, 0.0];
pub const INNER_AT: [f32; 3] = [10_000.0, 11_000.0, 0.0];

const PERSISTENT: u32 = 0x400;
const INITIALLY_DISABLED: u32 = 0x800;

pub fn gid(local: u32) -> GlobalFormId {
    GlobalFormId::new(0, local)
}

fn marker(
    id: u32,
    flags: u32,
    at: [f32; 3],
    fnam: u8,
    kind: u8,
    radius: Option<f32>,
    name: &str,
) -> Vec<u8> {
    let mut b = sub(b"NAME", &0x10u32.to_le_bytes());
    b.extend(sub(b"XMRK", &[]));
    b.extend(sub(b"FNAM", &[fnam]));
    b.extend(sub(b"FULL", &zstr(name)));
    b.extend(sub(b"TNAM", &[kind, 0]));
    if let Some(r) = radius {
        b.extend(sub(b"XRDS", &r.to_le_bytes()));
    }
    b.extend(sub(b"DATA", &placement(at)));
    record(b"REFR", flags, id, &b)
}

/// The record with a linked reference (`XLKR`, no keyword) added.
fn linked_to(mut record: Vec<u8>, to: u32) -> Vec<u8> {
    let link = [0u32.to_le_bytes(), to.to_le_bytes()].concat();
    record.extend(sub(b"XLKR", &link));
    // The header's data size follows the four-letter signature.
    let size = (record.len() - 24) as u32;
    record[4..8].copy_from_slice(&size.to_le_bytes());
    record
}

fn heading() -> Vec<u8> {
    let turn = [HEADING_AT, [0.0, 0.0, HEADING_TURN]].concat();
    let turn: Vec<u8> = turn.iter().flat_map(|v| v.to_le_bytes()).collect();
    let body = [sub(b"NAME", &0x34u32.to_le_bytes()), sub(b"DATA", &turn)].concat();
    record(b"REFR", PERSISTENT, HEADING, &body)
}

fn placement(at: [f32; 3]) -> Vec<u8> {
    [at, [0.0; 3]]
        .concat()
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect()
}

/// A worldspace with its persistent cell `cell` holding `refs`, and one
/// empty exterior cell `exterior` at grid (0, 0).
fn worldspace(
    id: u32,
    edid: &str,
    parent: Option<(u16, u8, Option<[f32; 4]>)>,
    cell: u32,
    exterior: u32,
    refs: &[u8],
) -> Vec<u8> {
    let mut body = sub(b"EDID", &zstr(edid));
    if let Some((use_flags, data, onam)) = parent {
        body.extend(sub(b"WNAM", &SKYRIM.to_le_bytes()));
        body.extend(sub(b"PNAM", &use_flags.to_le_bytes()));
        body.extend(sub(b"DATA", &[data]));
        if let Some(o) = onam {
            let o: Vec<u8> = o.iter().flat_map(|v| v.to_le_bytes()).collect();
            body.extend(sub(b"ONAM", &o));
        }
    }
    let mut out = record(b"WRLD", 0, id, &body);
    let label = cell.to_le_bytes();
    let mut children = record(b"CELL", PERSISTENT, cell, &[]);
    children.extend(group(label, 6, &group(label, 8, refs)));
    let xclc = [0i32.to_le_bytes(), 0i32.to_le_bytes(), [0; 4]].concat();
    let grid = record(b"CELL", 0, exterior, &sub(b"XCLC", &xclc));
    children.extend(group([0; 4], 4, &group([0; 4], 5, &grid)));
    out.extend(group(id.to_le_bytes(), 1, &children));
    out
}

fn setting(id: u32, edid: &str, value: [u8; 4]) -> Vec<u8> {
    let body = [sub(b"EDID", &zstr(edid)), sub(b"DATA", &value)].concat();
    record(b"GMST", 0, id, &body)
}

/// `Markers.esm`'s bytes.
pub fn marker_plugin() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    let settings = [
        setting(0xD00, "iMapMarkerRevealDistance", 500i32.to_le_bytes()),
        setting(0xD01, "iMapMarkerVisibleDistance", 12_500i32.to_le_bytes()),
        setting(
            0xD02,
            "iMapMarkerFadeStartDistance",
            10_000i32.to_le_bytes(),
        ),
        setting(0xD03, "fHUDCompassLocationMaxDist", 20_000f32.to_le_bytes()),
    ]
    .concat();
    f.extend(group(*b"GMST", 0, &settings));
    let rock = [
        sub(b"NAME", &0x20u32.to_le_bytes()),
        sub(b"DATA", &placement(TOWN_AT)),
    ]
    .concat();
    let skyrim = [
        marker(TOWN, PERSISTENT, TOWN_AT, 1, 2, Some(1000.0), "Townsville"),
        marker(CAVE, PERSISTENT, CAVE_AT, 0, 4, None, "Deep Cave"),
        linked_to(
            marker(CITY, PERSISTENT, CITY_AT, 3, 1, Some(2000.0), "Old City"),
            HEADING,
        ),
        heading(),
        marker(
            RUIN,
            PERSISTENT | INITIALLY_DISABLED,
            RUIN_AT,
            0,
            7,
            Some(1000.0),
            "Ruin",
        ),
        record(b"REFR", PERSISTENT, ROCK, &rock),
    ]
    .concat();
    let mut worlds = worldspace(SKYRIM, "Skyrim", None, 0xE00, 0xE10, &skyrim);
    worlds.extend(worldspace(
        CITY_WORLD,
        "CityWorld",
        Some((0x04, 0x01, Some([1.0, 0.0, 0.0, 0.0]))),
        0xE01,
        0xE11,
        &marker(INNER, PERSISTENT, INNER_AT, 0, 40, Some(300.0), "Keep"),
    ));
    worlds.extend(worldspace(
        CAVE_WORLD,
        "CaveWorld",
        Some((0x01, 0x01, None)),
        0xE02,
        0xE12,
        &[],
    ));
    worlds.extend(worldspace(
        OFFSET_WORLD,
        "OffsetWorld",
        Some((0x04, 0x01, Some([2.5, -8192.0, 73728.0, 0.0]))),
        0xE03,
        0xE13,
        &[],
    ));
    worlds.extend(worldspace(
        APART_WORLD,
        "ApartWorld",
        Some((0x04, 0x02, None)),
        0xE04,
        0xE14,
        &[],
    ));
    f.extend(group(*b"WRLD", 0, &worlds));
    f
}

/// [`marker_plugin`] alone, as `Markers.esm`.
pub fn marker_world() -> Result<Arc<World<'static>>> {
    world_of(vec![("Markers.esm", marker_plugin())])
}

/// [`marker_world`] with a plugin that deletes [`TOWN`], keeping its data.
pub fn marker_world_without_town() -> Result<Arc<World<'static>>> {
    const DELETED: u32 = 0x20;
    let town = marker(
        TOWN,
        PERSISTENT | DELETED,
        TOWN_AT,
        1,
        2,
        Some(1000.0),
        "Townsville",
    );
    let label = 0xE00u32.to_le_bytes();
    let cell = [
        record(b"CELL", PERSISTENT, 0xE00, &[]),
        group(label, 6, &group(label, 8, &town)),
    ]
    .concat();
    let mut patch = tes4(0, 0, &["Markers.esm"], None);
    patch.extend(group(*b"WRLD", 0, &group(SKYRIM.to_le_bytes(), 1, &cell)));
    world_of(vec![("Markers.esm", marker_plugin()), ("Patch.esp", patch)])
}
