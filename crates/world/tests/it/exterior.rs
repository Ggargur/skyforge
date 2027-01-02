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

/// `XCLC` with land flags (the low byte hides quadrants).
fn xclc_flags(x: i32, y: i32, flags: u32) -> Vec<u8> {
    let mut d = x.to_le_bytes().to_vec();
    d.extend(y.to_le_bytes());
    d.extend(flags.to_le_bytes());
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
    hiding_cell(id, x, y, 0, temporary)
}

/// [`ext_cell`] with `XCLC` land flags `flags`.
fn hiding_cell(id: u32, x: i32, y: i32, flags: u32, temporary: &[Vec<u8>]) -> Vec<u8> {
    let mut v = record(b"CELL", 0, id, &xclc_flags(x, y, flags));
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

/// Mod2.esp: moves the persistent ref 0xA10 (placed at grid (1, 0) in
/// Base.esm) into cell (0,0)'s own references, positioned in grid (1, 0).
fn mod_moves_into_cell_esp() -> Vec<u8> {
    let mut f = tes4(0, 0, &["Base.esm"], None);
    let wrld = record(b"WRLD", 0, 0x3C, &sub(b"EDID", &zstr("Tamriel")));
    let children = block(&ext_cell(
        0x900,
        0,
        0,
        &[refr(0xA10, 0x800, 0, [5000.0, 100.0, 0.0])],
    ));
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

/// Hiding.esm: worldspace "Hiding" (parent Tamriel, use land) whose cell
/// (0,0) has no LAND and hides its two northern quadrants (with the
/// garbage upper bytes vanilla has), and whose cell (1,0) has its own LAND
/// and hides the south-west quadrant.
fn hiding_esm() -> Vec<u8> {
    let mut f = tes4(1, 0, &["Base.esm"], None);
    let wrld = record(
        b"WRLD",
        0,
        0x0100_003E,
        &[
            sub(b"EDID", &zstr("Hiding")),
            sub(b"WNAM", &0x3Cu32.to_le_bytes()),
            sub(b"PNAM", &PARENT_USE_LAND.to_le_bytes()),
        ]
        .concat(),
    );
    let cells = [
        hiding_cell(0x0100_0920, 0, 0, 0x0024_be0c, &[]),
        hiding_cell(
            0x0100_0921,
            1,
            0,
            0x0053_d401,
            &[land(0x0100_0952, 4.0, 0, 0)],
        ),
    ]
    .concat();
    let mut wrld_group = wrld;
    wrld_group.extend(group(0x0100_003Eu32.to_le_bytes(), 1, &block(&cells)));
    f.extend(group(*b"WRLD", 0, &wrld_group));
    f
}

fn hidden(land: &sky_world::Landscape) -> [bool; 4] {
    std::array::from_fn(|q| land.quadrants[q].hidden)
}

/// Issue #148: the cell's `XCLC` land flags hide quadrants of the land it
/// shows, its own or the parent's (Whiterun's Plains District shows
/// Tamriel's land with every quadrant hidden: the city's ground meshes
/// stand in for it).
#[test]
fn the_cell_hides_quadrants_of_the_land_it_shows() {
    let files = [("Base.esm", base_esm()), ("Hiding.esm", hiding_esm())];
    let w = build(&files);
    let hiding = w.worldspace_id("Hiding").expect("Hiding");
    let tam = w.worldspace_id("Tamriel").expect("Tamriel");

    let c = w.exterior(hiding, 0, 0).unwrap().expect("cell");
    let land = c.land.expect("Tamriel's land");
    assert_eq!(land.id, gid(0x950));
    assert_eq!(hidden(&land), [false, false, true, true]);
    let land = w.exterior_land(hiding, 0, 0).unwrap().expect("land");
    assert_eq!(hidden(&land), [false, false, true, true]);

    let land = w.exterior_land(hiding, 1, 0).unwrap().expect("own land");
    assert_eq!(land.id, GlobalFormId::new(1, 0x952));
    assert_eq!(hidden(&land), [true, false, false, false]);

    // The parent's own cell hides nothing.
    let land = w.exterior_land(tam, 0, 0).unwrap().expect("land");
    assert_eq!(hidden(&land), [false; 4]);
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
    assert_eq!(sky_world::PARENT_USE_LOD, 0x02);
    assert_eq!(sky_world::PARENT_USE_MAP, 0x04);
    assert_eq!(sky_world::PARENT_USE_IMAGE_SPACE, 0x20);
    assert_eq!(sky_world::PARENT_USE_SKY_CELL, 0x40);
}

/// A worldspace record with a parent and a bare exterior cell (0,0).
fn bare_world(id: u32, name: &str, parent: u32, flags: u16, cell: u32) -> Vec<u8> {
    let wrld = record(
        b"WRLD",
        0,
        id,
        &[
            sub(b"EDID", &zstr(name)),
            sub(b"WNAM", &parent.to_le_bytes()),
            sub(b"PNAM", &flags.to_le_bytes()),
        ]
        .concat(),
    );
    let mut g = wrld;
    g.extend(group(
        id.to_le_bytes(),
        1,
        &block(&ext_cell(cell, 0, 0, &[])),
    ));
    g
}

fn plugin_with_worlds(masters: &[&str], worlds: &[Vec<u8>]) -> Vec<u8> {
    let mut f = tes4(1, 0, masters, None);
    f.extend(group(*b"WRLD", 0, &worlds.concat()));
    f
}

fn grand_esm() -> Vec<u8> {
    plugin_with_worlds(
        &["Base.esm", "Child.esm"],
        &[bare_world(
            0x0200_0040,
            "Grand",
            0x0100_003D,
            PARENT_USE_LAND,
            0x0200_0930,
        )],
    )
}

#[test]
fn land_is_inherited_through_two_levels() {
    // Grand (0,0) -> Child (0,0, bare) -> Tamriel (0,0): Tamriel's LAND.
    let files = [
        ("Base.esm", base_esm()),
        ("Child.esm", child_esm(PARENT_USE_LAND)),
        ("Grand.esm", grand_esm()),
    ];
    let w = build(&files);
    let grand = w.worldspace_id("Grand").expect("grand");
    let c = w.exterior(grand, 0, 0).unwrap().expect("cell");
    assert_eq!(c.land.as_ref().map(|l| l.id), Some(gid(0x950)));
    assert!(heights(&c).unwrap().iter().all(|&z| z == 16.0));
    // The default land height comes all the way up as well; the water
    // height does not (no level asks for it).
    let info = w.worldspace(grand).unwrap();
    assert_eq!(info.default_land_height, Some(100.0));
    assert_eq!(info.default_water_height, None);
}

#[test]
fn a_chain_that_breaks_at_a_level_without_the_bit_stops_there() {
    // Grand inherits from Child, but Child does not inherit land.
    let files = [
        ("Base.esm", base_esm()),
        ("Child.esm", child_esm(PARENT_USE_WATER)),
        ("Grand.esm", grand_esm()),
    ];
    let w = build(&files);
    let grand = w.worldspace_id("Grand").expect("grand");
    let c = w.exterior(grand, 0, 0).unwrap().expect("cell");
    assert!(c.land.is_none());
}

#[test]
fn a_parent_loop_or_a_dangling_parent_means_no_land_not_an_error() {
    let worlds = [
        // P -> Q -> P, and D -> a record that does not exist.
        bare_world(
            0x0100_0050,
            "LoopP",
            0x0100_0051,
            PARENT_USE_LAND,
            0x0100_0940,
        ),
        bare_world(
            0x0100_0051,
            "LoopQ",
            0x0100_0050,
            PARENT_USE_LAND,
            0x0100_0941,
        ),
        bare_world(
            0x0100_0052,
            "Dangling",
            0x0100_00FF,
            PARENT_USE_LAND,
            0x0100_0942,
        ),
    ];
    let files = [
        ("Base.esm", base_esm()),
        ("Loop.esm", plugin_with_worlds(&["Base.esm"], &worlds)),
    ];
    let w = build(&files);
    for name in ["LoopP", "LoopQ", "Dangling"] {
        let id = w.worldspace_id(name).expect(name);
        let c = w.exterior(id, 0, 0).unwrap().expect("cell");
        assert!(c.land.is_none(), "{name}");
        assert!(w.worldspace(id).is_ok(), "{name}");
    }
}

#[test]
fn a_child_with_the_lod_bit_draws_its_parents_lod() {
    let files = [
        ("Base.esm", base_esm()),
        ("Child.esm", child_esm(sky_world::PARENT_USE_LOD)),
    ];
    let w = build(&files);
    let child = w.worldspace_id("Child").expect("child");
    assert_eq!(w.lod_worldspace(child).unwrap().edid, "Tamriel");
    let tamriel = w.worldspace_id("Tamriel").expect("tamriel");
    assert_eq!(w.lod_worldspace(tamriel).unwrap().edid, "Tamriel");
}

#[test]
fn without_the_lod_bit_a_child_keeps_its_own_lod() {
    let files = [
        ("Base.esm", base_esm()),
        ("Child.esm", child_esm(PARENT_USE_LAND | PARENT_USE_WATER)),
    ];
    let w = build(&files);
    let child = w.worldspace_id("Child").expect("child");
    assert_eq!(w.lod_worldspace(child).unwrap().edid, "Child");
}

#[test]
fn lod_is_inherited_through_two_levels_and_stops_where_the_bit_is_off() {
    let grand = |child_flags: u16| {
        [
            ("Base.esm", base_esm()),
            ("Child.esm", child_esm(child_flags)),
            (
                "Grand.esm",
                plugin_with_worlds(
                    &["Base.esm", "Child.esm"],
                    &[bare_world(
                        0x0200_0040,
                        "Grand",
                        0x0100_003D,
                        sky_world::PARENT_USE_LOD,
                        0x0200_0930,
                    )],
                ),
            ),
        ]
    };
    let files = grand(sky_world::PARENT_USE_LOD);
    let w = build(&files);
    let g = w.worldspace_id("Grand").expect("grand");
    assert_eq!(w.lod_worldspace(g).unwrap().edid, "Tamriel");
    let files = grand(PARENT_USE_LAND);
    let w = build(&files);
    let g = w.worldspace_id("Grand").expect("grand");
    assert_eq!(w.lod_worldspace(g).unwrap().edid, "Child");
}

#[test]
fn a_lod_parent_loop_ends_at_a_worldspace_of_the_loop() {
    let worlds = [
        bare_world(
            0x0100_0050,
            "LoopP",
            0x0100_0051,
            sky_world::PARENT_USE_LOD,
            0x0100_0940,
        ),
        bare_world(
            0x0100_0051,
            "LoopQ",
            0x0100_0050,
            sky_world::PARENT_USE_LOD,
            0x0100_0941,
        ),
        bare_world(
            0x0100_0052,
            "Dangling",
            0x0100_00FF,
            sky_world::PARENT_USE_LOD,
            0x0100_0942,
        ),
    ];
    let files = [
        ("Base.esm", base_esm()),
        ("Loop.esm", plugin_with_worlds(&["Base.esm"], &worlds)),
    ];
    let w = build(&files);
    for name in ["LoopP", "LoopQ"] {
        let id = w.worldspace_id(name).expect(name);
        let lod = w.lod_worldspace(id).expect(name).edid;
        assert!(lod == "LoopP" || lod == "LoopQ", "{name}: {lod}");
    }
    let d = w.worldspace_id("Dangling").expect("dangling");
    assert_eq!(w.lod_worldspace(d).unwrap().edid, "Dangling");
}

#[test]
fn a_persistent_ref_moved_into_a_cell_is_resident_of_that_cell_only() {
    let files = [
        ("Base.esm", base_esm()),
        ("Mod2.esp", mod_moves_into_cell_esp()),
    ];
    let w = build(&files);
    let (c00, c10) = (gid(0x900), gid(0x901));
    // Stands in (0,0) by its winning record, though positioned in (1,0).
    assert!(w.cell_residents(c00).contains(&gid(0xA10)));
    assert!(!w.cell_residents(c10).contains(&gid(0xA10)));
    // Untouched, it stands where its position puts it.
    let base = [("Base.esm", base_esm())];
    let w = build(&base);
    assert!(w.cell_residents(c10).contains(&gid(0xA10)));
    assert!(!w.cell_residents(c00).contains(&gid(0xA10)));
}
