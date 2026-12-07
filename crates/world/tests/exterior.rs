//! Exterior assembly over synthetic worldspaces built in code.

use sky_esp::Plugin;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::{GlobalFormId, LoadOrder, PluginInfo};
use sky_world::{
    DEFAULT_LAND_DIFFUSE, PARENT_USE_LAND, PARENT_USE_WATER, World, grid_of, normalize_texture_path,
};

const PERSISTENT: u32 = 0x400;

fn f32s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn refr(id: u32, base: u32, flags: u32, pos: [f32; 3]) -> Vec<u8> {
    let mut b = sub(b"NAME", &base.to_le_bytes());
    b.extend(sub(b"DATA", &f32s(&[pos, [0.0; 3]].concat())));
    record(b"REFR", flags, id, &b)
}

fn xclc(x: i32, y: i32) -> Vec<u8> {
    let mut d = x.to_le_bytes().to_vec();
    d.extend(y.to_le_bytes());
    d.extend(0u32.to_le_bytes());
    sub(b"XCLC", &d)
}

/// LAND with a flat VHGT at `offset` steps, one BTXT on quadrant 0 and one
/// ATXT layer (with VTXT) on quadrant 3.
fn land(id: u32, offset: f32, base: u32, layer: u32) -> Vec<u8> {
    let mut vhgt = offset.to_le_bytes().to_vec();
    vhgt.extend([0u8; 1089]);
    vhgt.extend([0u8; 3]);
    let mut btxt = base.to_le_bytes().to_vec();
    btxt.extend([0, 0, 0, 0]);
    let mut atxt = layer.to_le_bytes().to_vec();
    atxt.extend([3, 0]);
    atxt.extend(0u16.to_le_bytes());
    let mut vtxt = 288u16.to_le_bytes().to_vec();
    vtxt.extend([0, 0]);
    vtxt.extend(0.5f32.to_le_bytes());
    let body = [
        sub(b"DATA", &0x1Fu32.to_le_bytes()),
        sub(b"VHGT", &vhgt),
        sub(b"BTXT", &btxt),
        sub(b"ATXT", &atxt),
        sub(b"VTXT", &vtxt),
    ]
    .concat();
    record(b"LAND", 0, id, &body)
}

/// An exterior CELL record plus its temporary children.
fn ext_cell(id: u32, x: i32, y: i32, temporary: &[Vec<u8>]) -> Vec<u8> {
    let mut v = record(b"CELL", 0, id, &xclc(x, y));
    let label = id.to_le_bytes();
    v.extend(group(label, 6, &group(label, 9, &temporary.concat())));
    v
}

fn block(cells: &[u8]) -> Vec<u8> {
    group([0; 4], 4, &group([0; 4], 5, cells))
}

/// Base.esm: STAT 0x800, TXST 0x810/0x811, LTEX 0x820 (→0x810) and 0x821
/// (→0x811), worldspace 0x3C "Tamriel" with persistent cell 0xD74 and
/// exterior cells (0,0) = 0x900 and (1,0) = 0x901.
fn base_esm() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    f.extend(group(
        *b"STAT",
        0,
        &record(
            b"STAT",
            0,
            0x800,
            &[
                sub(b"EDID", &zstr("Rock")),
                sub(b"MODL", &zstr("Landscape\\Rock.nif")),
            ]
            .concat(),
        ),
    ));
    let txst = |id: u32, d: &str, n: &str| {
        record(
            b"TXST",
            0,
            id,
            &[sub(b"TX00", &zstr(d)), sub(b"TX01", &zstr(n))].concat(),
        )
    };
    f.extend(group(
        *b"TXST",
        0,
        &[
            txst(0x810, "Landscape\\Grass01.dds", "Landscape\\Grass01_n.dds"),
            txst(0x811, "Landscape\\Snow01.DDS", "Landscape\\Snow01_n.dds"),
        ]
        .concat(),
    ));
    let ltex = |id: u32, t: u32| record(b"LTEX", 0, id, &sub(b"TNAM", &t.to_le_bytes()));
    f.extend(group(
        *b"LTEX",
        0,
        &[ltex(0x820, 0x810), ltex(0x821, 0x811)].concat(),
    ));

    let wrld = record(
        b"WRLD",
        0,
        0x3C,
        &[
            sub(b"EDID", &zstr("Tamriel")),
            sub(b"DNAM", &f32s(&[100.0, -500.0])),
        ]
        .concat(),
    );
    // Persistent cell: one ref at (5000, 100) → grid (1, 0), one at
    // (-10, -10) → grid (-1, -1).
    let mut children = record(b"CELL", PERSISTENT, 0xD74, &[]);
    let label = 0xD74u32.to_le_bytes();
    children.extend(group(
        label,
        6,
        &group(
            label,
            8,
            &[
                refr(0xA10, 0x800, PERSISTENT, [5000.0, 100.0, 0.0]),
                refr(0xA11, 0x800, PERSISTENT, [-10.0, -10.0, 0.0]),
            ]
            .concat(),
        ),
    ));
    let cells = [
        ext_cell(
            0x900,
            0,
            0,
            &[
                land(0x950, 2.0, 0x820, 0x821),
                refr(0xA01, 0x800, 0, [10.0, 20.0, 30.0]),
            ],
        ),
        ext_cell(0x901, 1, 0, &[land(0x951, 0.0, 0, 0x821)]),
    ]
    .concat();
    children.extend(block(&cells));
    let mut wrld_group = wrld;
    wrld_group.extend(group(0x3Cu32.to_le_bytes(), 1, &children));
    f.extend(group(*b"WRLD", 0, &wrld_group));
    f
}

/// Mod.esp: overrides cell (0,0)'s LAND with a higher one and moves the
/// persistent ref 0xA10 into cell (0,0).
fn mod_esp() -> Vec<u8> {
    let mut f = tes4(0, 0, &["Base.esm"], None);
    let wrld = record(b"WRLD", 0, 0x3C, &sub(b"EDID", &zstr("Tamriel")));
    let mut children = record(b"CELL", PERSISTENT, 0xD74, &[]);
    let label = 0xD74u32.to_le_bytes();
    children.extend(group(
        label,
        6,
        &group(
            label,
            8,
            &refr(0xA10, 0x800, PERSISTENT, [100.0, 100.0, 0.0]),
        ),
    ));
    children.extend(block(&ext_cell(
        0x900,
        0,
        0,
        &[land(0x950, 10.0, 0x821, 0x820)],
    )));
    let mut wrld_group = wrld;
    wrld_group.extend(group(0x3Cu32.to_le_bytes(), 1, &children));
    f.extend(group(*b"WRLD", 0, &wrld_group));
    f
}

fn build<'a>(files: &'a [(&str, Vec<u8>)]) -> World<'a> {
    let infos = files
        .iter()
        .map(|(n, d)| PluginInfo::from_bytes(*n, d).unwrap_or_else(|e| panic!("{n}: {e}")))
        .collect();
    let names: Vec<String> = files.iter().map(|(n, _)| (*n).to_owned()).collect();
    let (order, report) = LoadOrder::build(infos, &names);
    assert!(report.is_clean(), "{report:?}");
    let plugins = files
        .iter()
        .map(|(_, d)| Plugin::from_bytes(d).expect("plugin"))
        .collect();
    World::build(order, plugins).expect("world")
}

fn gid(local: u32) -> GlobalFormId {
    GlobalFormId::new(0, local)
}

fn refs(c: &sky_world::ExteriorCell) -> Vec<u32> {
    let mut v: Vec<u32> = c
        .scene
        .instances
        .iter()
        .map(|i| i.reference.local_id())
        .collect();
    v.sort_unstable();
    v
}

#[test]
fn worldspace_and_grid_lookup() {
    let files = [("Base.esm", base_esm())];
    let w = build(&files);
    let tam = w.worldspace_id("tamriel").expect("worldspace");
    assert_eq!(tam, gid(0x3C));
    assert_eq!(w.worldspace(tam).unwrap().edid, "Tamriel");
    assert_eq!(w.exterior_id(tam, 0, 0), Some(gid(0x900)));
    assert_eq!(w.exterior_id(tam, 1, 0), Some(gid(0x901)));
    assert_eq!(w.exterior_id(tam, 5, 5), None);
    let mut grids: Vec<_> = w.exterior_grids(tam).collect();
    grids.sort_unstable();
    assert_eq!(grids, [(0, 0), (1, 0)]);
    let s = w.stats();
    assert_eq!((s.worldspaces, s.exterior_cells), (1, 2));
    assert!(w.exterior(tam, 5, 5).unwrap().is_none());
}

#[test]
fn persistent_refs_go_to_the_cell_their_position_falls_in() {
    let files = [("Base.esm", base_esm())];
    let w = build(&files);
    let tam = gid(0x3C);
    let c00 = w.exterior(tam, 0, 0).unwrap().expect("cell");
    assert_eq!(refs(&c00), [0xA01]);
    let c10 = w.exterior(tam, 1, 0).unwrap().expect("cell");
    assert_eq!(refs(&c10), [0xA10]);
    assert!(c10.scene.instances[0].flags.persistent);
    assert_eq!(&*c10.scene.instances[0].model, "meshes/landscape/rock.nif");
    assert_eq!(grid_of(-10.0, -10.0), (-1, -1));
    assert_eq!(grid_of(4096.0, 0.0), (1, 0));
}

#[test]
fn landscape_resolves_heights_and_textures() {
    let files = [("Base.esm", base_esm())];
    let w = build(&files);
    let tam = gid(0x3C);
    let c = w.exterior(tam, 0, 0).unwrap().expect("cell");
    let land = c.land.expect("land");
    let h = land.heights.expect("heights");
    assert_eq!(h.len(), 1089);
    assert!(h.iter().all(|&z| z == 16.0));
    let q0 = &land.quadrants[0];
    assert_eq!(q0.base.diffuse, "textures/landscape/grass01.dds");
    assert_eq!(
        q0.base.normal.as_deref(),
        Some("textures/landscape/grass01_n.dds")
    );
    // Quadrants without a BTXT use the engine default.
    assert_eq!(land.quadrants[1].base.diffuse, DEFAULT_LAND_DIFFUSE);
    let q3 = &land.quadrants[3];
    assert_eq!(q3.layers.len(), 1);
    assert_eq!(
        q3.layers[0].texture.diffuse,
        "textures/landscape/snow01.dds"
    );
    assert_eq!(q3.layers[0].opacity[288], 0.5);
    assert_eq!(q3.layers[0].opacity[0], 0.0);
    // A null BTXT is the default texture too.
    let c10 = w.exterior(tam, 1, 0).unwrap().expect("cell");
    assert_eq!(
        c10.land.expect("land").quadrants[0].base.diffuse,
        DEFAULT_LAND_DIFFUSE
    );
}

#[test]
fn overrides_win_for_land_and_moved_persistent_refs() {
    let files = [("Base.esm", base_esm()), ("Mod.esp", mod_esp())];
    let w = build(&files);
    let tam = gid(0x3C);
    let c00 = w.exterior(tam, 0, 0).unwrap().expect("cell");
    assert_eq!(refs(&c00), [0xA01, 0xA10], "moved persistent ref");
    let c10 = w.exterior(tam, 1, 0).unwrap().expect("cell");
    assert!(refs(&c10).is_empty());
    let land = c00.land.expect("land");
    assert!(land.heights.expect("heights").iter().all(|&z| z == 80.0));
    assert_eq!(
        land.quadrants[0].base.diffuse,
        "textures/landscape/snow01.dds"
    );
}

#[test]
fn texture_paths_are_normalised() {
    assert_eq!(
        normalize_texture_path("Landscape\\Dirt02.DDS"),
        "textures/landscape/dirt02.dds"
    );
    assert_eq!(normalize_texture_path("textures\\a.dds"), "textures/a.dds");
}

/// Child.esm: worldspace "Child" (parent Tamriel, `parent_flags`) with its
/// own cells (0,0) and (2,0) without LAND, (1,0) with its own LAND (offset
/// 4 steps = 32 units) and no DNAM.
fn child_esm(parent_flags: u16) -> Vec<u8> {
    let mut f = tes4(1, 0, &["Base.esm"], None);
    let wrld = record(
        b"WRLD",
        0,
        0x0100_003D,
        &[
            sub(b"EDID", &zstr("Child")),
            sub(b"WNAM", &0x3Cu32.to_le_bytes()),
            sub(b"PNAM", &parent_flags.to_le_bytes()),
        ]
        .concat(),
    );
    let cells = [
        ext_cell(0x0100_0910, 0, 0, &[]),
        ext_cell(0x0100_0911, 1, 0, &[land(0x0100_0951, 4.0, 0, 0)]),
        ext_cell(0x0100_0912, 2, 0, &[]),
    ]
    .concat();
    let mut wrld_group = wrld;
    wrld_group.extend(group(0x0100_003Du32.to_le_bytes(), 1, &block(&cells)));
    f.extend(group(*b"WRLD", 0, &wrld_group));
    f
}

fn heights(c: &sky_world::ExteriorCell) -> Option<Vec<f32>> {
    c.land.as_ref().and_then(|l| l.heights.clone())
}

#[test]
fn a_child_worldspace_takes_the_land_of_cells_without_any_from_its_parent() {
    let files = [
        ("Base.esm", base_esm()),
        ("Child.esm", child_esm(PARENT_USE_LAND | PARENT_USE_WATER)),
    ];
    let w = build(&files);
    let child = w.worldspace_id("Child").expect("child");
    // (0,0) has no LAND of its own: Tamriel's (0,0), a flat 16.
    let c = w.exterior(child, 0, 0).unwrap().expect("cell");
    assert_eq!(c.land.as_ref().map(|l| l.id), Some(gid(0x950)));
    assert!(heights(&c).unwrap().iter().all(|&z| z == 16.0));
    // The same grid cell: Tamriel's (1, 0) is another LAND.
    let c = w.exterior(child, 1, 0).unwrap().expect("cell");
    assert_eq!(
        c.land.as_ref().map(|l| l.id),
        Some(GlobalFormId::new(1, 0x951))
    );
    assert!(heights(&c).unwrap().iter().all(|&z| z == 32.0), "own land");
    // Tamriel has no cell (2, 0): nothing to inherit.
    let c = w.exterior(child, 2, 0).unwrap().expect("cell");
    assert!(c.land.is_none());
    // The water default comes from the parent too (the child has no DNAM).
    let info = w.worldspace(child).unwrap();
    assert_eq!(info.default_water_height, Some(-500.0));
    assert_eq!(info.default_land_height, Some(100.0));
}

#[test]
fn without_the_use_land_bit_a_child_keeps_its_own_cells_bare() {
    let files = [
        ("Base.esm", base_esm()),
        ("Child.esm", child_esm(PARENT_USE_WATER)),
    ];
    let w = build(&files);
    let child = w.worldspace_id("Child").expect("child");
    let c = w.exterior(child, 0, 0).unwrap().expect("cell");
    assert!(c.land.is_none());
    let info = w.worldspace(child).unwrap();
    assert_eq!(info.default_water_height, Some(-500.0));
    assert_eq!(info.default_land_height, None);
}

/// xEdit's `WRLD` `PNAM` flag order (`Use Land Data` is bit 0, `Use Climate
/// Data` bit 4: vanilla Whiterun has 0x7F, which hid a wrong 0x20).
#[test]
fn parent_flag_bits_follow_xedit() {
    assert_eq!(PARENT_USE_LAND, 0x01);
    assert_eq!(PARENT_USE_WATER, 0x08);
    assert_eq!(sky_world::PARENT_USE_CLIMATE, 0x10);
    assert_eq!(sky_world::PARENT_USE_SKY_CELL, 0x40);
}
