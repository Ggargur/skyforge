//! Cell assembly over synthetic plugins built in code.

use sky_esp::Plugin;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::{GlobalFormId, LoadOrder, PluginInfo};
use sky_world::{ChildKind, Error, SkipReason, World, normalize_model_path, rotation_matrix};

const DELETED: u32 = 0x20;
const DISABLED: u32 = 0x800;
const PERSISTENT: u32 = 0x400;

fn f32s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn stat(id: u32, edid: &str, model: Option<&str>) -> Vec<u8> {
    let mut body = sub(b"EDID", &zstr(edid));
    if let Some(m) = model {
        body.extend(sub(b"MODL", &zstr(m)));
    }
    record(b"STAT", 0, id, &body)
}

fn ligh(id: u32, radius: u32, model: Option<&str>) -> Vec<u8> {
    let mut body = sub(b"EDID", &zstr("L"));
    if let Some(m) = model {
        body.extend(sub(b"MODL", &zstr(m)));
    }
    let mut data = 0i32.to_le_bytes().to_vec();
    data.extend(radius.to_le_bytes());
    data.extend(0x00FF_8040u32.to_le_bytes());
    data.extend(0u32.to_le_bytes());
    data.extend(f32s(&[1.5, 90.0, 5.0, 0.0, 0.0, 0.0]));
    data.extend(7u32.to_le_bytes());
    data.extend(1.0f32.to_le_bytes());
    record(b"LIGH", 0, id, &[body, sub(b"DATA", &data)].concat())
}

struct Refr {
    id: u32,
    base: u32,
    flags: u32,
    pos: [f32; 3],
    rot: [f32; 3],
    scale: Option<f32>,
    xesp: Option<(u32, u8)>,
    xrds: Option<f32>,
    /// Raw subrecords added before `DATA`.
    extra: Vec<u8>,
}

impl Refr {
    fn new(id: u32, base: u32) -> Self {
        Refr {
            id,
            base,
            flags: 0,
            pos: [1.0, 2.0, 3.0],
            rot: [0.0; 3],
            scale: None,
            xesp: None,
            xrds: None,
            extra: Vec::new(),
        }
    }
    fn bytes(&self) -> Vec<u8> {
        let mut b = sub(b"NAME", &self.base.to_le_bytes());
        if let Some(r) = self.xrds {
            b.extend(sub(b"XRDS", &r.to_le_bytes()));
        }
        if let Some(s) = self.scale {
            b.extend(sub(b"XSCL", &s.to_le_bytes()));
        }
        if let Some((p, f)) = self.xesp {
            let mut d = p.to_le_bytes().to_vec();
            d.extend([f, 0, 0, 0]);
            b.extend(sub(b"XESP", &d));
        }
        b.extend(&self.extra);
        b.extend(sub(b"DATA", &f32s(&[self.pos, self.rot].concat())));
        record(b"REFR", self.flags, self.id, &b)
    }
}

/// CELL record plus its children, wrapped in the interior block structure.
fn cell(id: u32, edid: &str, xcll: bool, persistent: &[Refr], temporary: &[Refr]) -> Vec<u8> {
    let mut body = sub(b"EDID", &zstr(edid));
    body.extend(sub(b"DATA", &[1, 0]));
    if xcll {
        let mut l = 0x0010_2030u32.to_le_bytes().to_vec();
        l.extend(0x0040_5060u32.to_le_bytes());
        l.extend(0x0070_8090u32.to_le_bytes());
        l.extend(f32s(&[100.0, 2000.0]));
        l.extend(30i32.to_le_bytes());
        l.extend((-20i32).to_le_bytes());
        l.extend(f32s(&[0.5, 1000.0, 1.25]));
        body.extend(sub(b"XCLL", &l));
    }
    let mut sub_contents = record(b"CELL", 0, id, &body);
    sub_contents.extend(children(id, persistent, temporary));
    let subblock = group(3i32.to_le_bytes(), 3, &sub_contents);
    let block = group(0i32.to_le_bytes(), 2, &subblock);
    group(*b"CELL", 0, &block)
}

fn children(id: u32, persistent: &[Refr], temporary: &[Refr]) -> Vec<u8> {
    let label = id.to_le_bytes();
    let mut inner = Vec::new();
    if !persistent.is_empty() {
        let c: Vec<u8> = persistent.iter().flat_map(Refr::bytes).collect();
        inner.extend(group(label, 8, &c));
    }
    if !temporary.is_empty() {
        let c: Vec<u8> = temporary.iter().flat_map(Refr::bytes).collect();
        inner.extend(group(label, 9, &c));
    }
    group(label, 6, &inner)
}

/// An override of a cell: CELL record (no EDID change) with own child groups.
fn cell_override(raw_id: u32, edid: &str, persistent: &[Refr], temporary: &[Refr]) -> Vec<u8> {
    let mut contents = record(b"CELL", 0, raw_id, &sub(b"EDID", &zstr(edid)));
    contents.extend(children(raw_id, persistent, temporary));
    let subblock = group(3i32.to_le_bytes(), 3, &contents);
    group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock))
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

fn gid(plugin: u32, local: u32) -> GlobalFormId {
    GlobalFormId::new(plugin, local)
}

/// Base.esm: STAT 0x800, LIGH 0x801 (with mesh) and 0x802 (no mesh), STAT
/// without a model 0x803, and the cell 0x900 "TestCell".
fn base_esm() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    let mut statics = stat(0x800, "Wall", Some("Architecture\\Whiterun\\Wall01.NIF"));
    statics.extend(stat(0x803, "Marker", None));
    f.extend(group(*b"STAT", 0, &statics));
    let mut lights = ligh(0x801, 256, Some("meshes\\Lights\\Torch.nif"));
    lights.extend(ligh(0x802, 128, None));
    f.extend(group(*b"LIGH", 0, &lights));

    let mut deleted = Refr::new(0xA03, 0x800);
    deleted.flags = DELETED;
    let mut disabled = Refr::new(0xA04, 0x800);
    disabled.flags = DISABLED;
    disabled.xesp = Some((0x14, 1));
    let mut torch = Refr::new(0xA05, 0x801);
    torch.xrds = Some(64.0);
    torch.extra = sub(b"XLIG", &f32s(&[0.0, 0.75, 0.0, 0.0]));
    let mut wall = Refr::new(0xA01, 0x800);
    wall.pos = [10.0, 20.0, 30.0];
    wall.rot = [0.1, 0.2, 0.3];
    wall.scale = Some(2.0);
    let mut persistent = Refr::new(0xA02, 0x800);
    persistent.flags = PERSISTENT;
    let temporary = [
        wall,
        deleted,
        disabled,
        torch,
        Refr::new(0xA06, 0x802),
        Refr::new(0xA07, 0x803),
        Refr::new(0xA08, 0x7FFF),
    ];
    f.extend(cell(0x900, "TestCell", true, &[persistent], &temporary));
    f
}

#[test]
fn assembles_instances_lights_and_flags() {
    let files = [("Base.esm", base_esm())];
    let w = build(&files);
    let s = w.interior("TestCell").expect("cell");
    assert_eq!(s.edid, "TestCell");

    let l = s.lighting.as_ref().expect("xcll");
    assert_eq!(l.ambient, 0x0010_2030);
    assert_eq!(l.fog_far, 2000.0);
    assert_eq!(l.directional_rot_z, -20);
    assert_eq!(l.ambient_cube, None);

    // Deleted ref excluded; persistent first (file order), then temporary.
    let refs: Vec<u32> = s.instances.iter().map(|i| i.reference.local_id()).collect();
    assert_eq!(refs, [0xA02, 0xA01, 0xA04, 0xA05]);

    let wall = &s.instances[1];
    assert_eq!(&*wall.model, "meshes/architecture/whiterun/wall01.nif");
    assert_eq!(wall.base, gid(0, 0x800));
    assert_eq!(wall.transform.position, [10.0, 20.0, 30.0]);
    assert_eq!(wall.transform.rotation, [0.1, 0.2, 0.3]);
    assert_eq!(wall.transform.scale, 2.0);
    assert!(!wall.flags.initially_disabled);
    assert!(wall.flags.enable_parent.is_none());
    assert_eq!(s.instances[0].transform.scale, 1.0);
    assert!(s.instances[0].flags.persistent);

    // Disabled refs are kept but flagged, with the enable parent.
    let dis = &s.instances[2];
    assert!(dis.flags.initially_disabled);
    let ep = dis.flags.enable_parent.expect("xesp");
    assert_eq!(ep.parent, gid(0, 0x14));
    assert!(ep.opposite_state);

    // Light with mesh: instance and light; radius and fade offsets.
    assert_eq!(s.lights.len(), 2);
    let torch = &s.lights[0];
    assert_eq!(torch.reference.local_id(), 0xA05);
    assert_eq!(torch.radius_offset, Some(64.0));
    assert_eq!(torch.effective_radius(), torch.data.radius as f32 + 64.0);
    assert_eq!(torch.fade_offset, 0.75);
    assert_eq!(torch.effective_fade(), torch.fade + 0.75);
    assert_eq!(torch.data.radius, 256);
    assert_eq!(torch.data.color, 0x00FF_8040);
    assert_eq!(torch.model.as_deref(), Some("meshes/lights/torch.nif"));
    assert_eq!(&*s.instances[3].model, "meshes/lights/torch.nif");
    let bare = &s.lights[1];
    assert_eq!(bare.radius_offset, None);
    assert_eq!(bare.effective_radius(), 128.0);
    assert!(bare.model.is_none());

    // Skipped: base without model (informational) and unresolved base.
    let reasons: Vec<_> = s.skipped.iter().map(|k| k.reason.clone()).collect();
    assert_eq!(
        reasons,
        [
            SkipReason::NoModel(sky_esp::Signature(*b"STAT")),
            SkipReason::UnresolvedBase
        ]
    );
    assert_eq!(s.problems().count(), 1);
}

/// `XPRM` + `XTRI` of a primitive reference.
fn primitive(half: [f32; 3], kind: u32, layer: Option<u32>) -> Vec<u8> {
    let mut d = f32s(&half);
    d.extend(f32s(&[1.0, 0.0, 0.0, 0.0]));
    d.extend(kind.to_le_bytes());
    let mut b = sub(b"XPRM", &d);
    if let Some(l) = layer {
        b.extend(sub(b"XTRI", &l.to_le_bytes()));
    }
    b
}

#[test]
fn primitive_references_without_a_model_become_primitive_instances() {
    let mut f = tes4(1, 0, &[], None);
    f.extend(group(*b"STAT", 0, &stat(0x803, "Trigger", None)));
    let with = |id, extra| Refr {
        extra,
        ..Refr::new(id, 0x803)
    };
    let refs = [
        with(0xA01, primitive([64.0, 32.0, 16.0], 1, Some(12))),
        with(0xA02, primitive([50.0, 50.0, 50.0], 2, Some(15))),
        // A portal box, a primitive with no layer, and none at all: skipped.
        with(0xA03, primitive([64.0, 32.0, 16.0], 3, Some(12))),
        with(0xA04, primitive([64.0, 32.0, 16.0], 1, None)),
        with(0xA05, Vec::new()),
        // An activator's box without a layer is a trigger box.
        Refr {
            extra: primitive([64.0, 32.0, 16.0], 1, None),
            ..Refr::new(0xA06, 0x804)
        },
    ];
    let acti = record(b"ACTI", 0, 0x804, &sub(b"EDID", &zstr("Box")));
    f.extend(group(*b"ACTI", 0, &acti));
    f.extend(cell(0x900, "TestCell", false, &[], &refs));
    let files = [("Base.esm", f)];
    let w = build(&files);
    let s = w.interior("TestCell").unwrap();
    let models: Vec<&str> = s.instances.iter().map(|i| &*i.model).collect();
    assert_eq!(
        models,
        [
            "primitive:box:64,32,16:12",
            "primitive:sphere:50:15",
            "primitive:box:64,32,16:12"
        ]
    );
    assert!(s.instances.iter().all(|i| i.is_primitive()));
    assert_eq!(s.instances[0].reference, gid(0, 0xA01));
    assert_eq!(s.skipped.len(), 3);
}

#[test]
fn lookup_is_case_insensitive_and_reports_missing_cells() {
    let files = [("Base.esm", base_esm())];
    let w = build(&files);
    assert!(w.interior("TESTCELL").is_ok());
    assert!(w.interior("testcell").is_ok());
    assert!(matches!(
        w.interior("Nope"),
        Err(Error::CellNotFound(n)) if n == "Nope"
    ));
    assert_eq!(w.interior_id("testcell"), Some(gid(0, 0x900)));
    assert_eq!(w.interior_edids().collect::<Vec<_>>(), ["TestCell"]);
}

#[test]
fn index_stats_and_child_groups() {
    let files = [("Base.esm", base_esm())];
    let w = build(&files);
    let st = w.stats();
    assert_eq!(st.plugins, 1);
    assert_eq!(st.interior_cells, 1);
    // 3 STAT-like + 2 LIGH + CELL + 8 REFR... counted by distinct ids.
    assert_eq!(st.records, 2 + 2 + 1 + 8);
    assert_eq!(w.winner(gid(0, 0x800)), Some(0));
    assert_eq!(w.winner(gid(0, 0x1)), None);
    let kinds: Vec<_> = w.cell_groups(gid(0, 0x900)).collect();
    assert_eq!(
        kinds,
        [(0, ChildKind::Persistent), (0, ChildKind::Temporary)]
    );
}

/// Mod.esp (master Base.esm): overrides the STAT model, moves a ref, deletes
/// a ref, adds a new ref through its own cell-children group, and re-enables
/// the disabled ref.
fn mod_esp() -> Vec<u8> {
    let mut f = tes4(0, 0, &["Base.esm"], None);
    f.extend(group(
        *b"STAT",
        0,
        &stat(0x0000_0800, "Wall", Some("architecture\\new\\wall02.nif")),
    ));
    let mut moved = Refr::new(0x0000_0A01, 0x0000_0800);
    moved.pos = [99.0, 98.0, 97.0];
    moved.scale = Some(2.0);
    let mut deleted = Refr::new(0x0000_0A02, 0x0000_0800);
    deleted.flags = DELETED | PERSISTENT;
    let mut reenabled = Refr::new(0x0000_0A04, 0x0000_0800);
    reenabled.flags = 0;
    let added = Refr::new(0x0100_0900, 0x0000_0800);
    f.extend(cell_override(
        0x0000_0900,
        "TestCell",
        &[deleted],
        &[moved, reenabled, added],
    ));
    f
}

#[test]
fn later_plugins_win_overrides() {
    let files = [("Base.esm", base_esm()), ("Mod.esp", mod_esp())];
    let w = build(&files);
    assert_eq!(w.winner(gid(0, 0x800)), Some(1));
    assert_eq!(w.winner(gid(0, 0xA01)), Some(1));
    assert_eq!(w.winner(gid(0, 0x801)), Some(0));

    let s = w.interior("TestCell").expect("cell");
    let by_ref = |local: u32, plugin: u32| {
        s.instances
            .iter()
            .find(|i| i.reference == gid(plugin, local))
    };
    // Persistent 0xA02 deleted by the override.
    assert!(by_ref(0xA02, 0).is_none());
    // 0xA01 moved; base model overridden.
    let moved = by_ref(0xA01, 0).expect("moved");
    assert_eq!(moved.transform.position, [99.0, 98.0, 97.0]);
    assert_eq!(&*moved.model, "meshes/architecture/new/wall02.nif");
    // 0xA04 no longer disabled, enable parent gone.
    let re = by_ref(0xA04, 0).expect("reenabled");
    assert!(!re.flags.initially_disabled);
    assert!(re.flags.enable_parent.is_none());
    // New ref defined by Mod.esp itself.
    let added = by_ref(0x900, 1).expect("added");
    assert_eq!(added.base, gid(0, 0x800));
    // Untouched refs stay; no duplicates of overridden refs.
    assert!(by_ref(0xA05, 0).is_some());
    let mut ids: Vec<_> = s.instances.iter().map(|i| i.reference).collect();
    let n = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), n);
    // Cell has groups from both plugins.
    let plugins: Vec<usize> = w.cell_groups(gid(0, 0x900)).map(|(p, _)| p).collect();
    assert_eq!(plugins, [0, 0, 1, 1]);
}

#[test]
fn ref_moved_to_another_cell_by_override_is_not_placed_here() {
    let mut other = tes4(0, 0, &["Base.esm"], None);
    // Mod.esp defines cell 0x01000900 "Other" containing an override of
    // Base's ref 0xA01, i.e. the ref now lives there.
    let moved = Refr::new(0x0000_0A01, 0x0000_0800);
    other.extend(cell(0x0100_0900, "Other", false, &[], &[moved]));
    let files = [("Base.esm", base_esm()), ("Mod.esp", other)];
    let w = build(&files);
    let here = w.interior("TestCell").expect("cell");
    assert!(here.instances.iter().all(|i| i.reference != gid(0, 0xA01)));
    let there = w.interior("Other").expect("other");
    assert_eq!(there.instances.len(), 1);
    assert_eq!(there.instances[0].reference, gid(0, 0xA01));
    assert!(there.lighting.is_none());
    // `cell_refs` agrees: the moved ref is listed in its new cell only.
    let refs = w.cell_refs(gid(0, 0x900)).expect("refs");
    assert!(!refs.contains(&gid(0, 0xA01)));
    assert!(refs.contains(&gid(0, 0xA02)));
    assert_eq!(w.cell_refs(gid(1, 0x900)).expect("refs"), [gid(0, 0xA01)]);
}

#[test]
fn cell_refs_lists_every_placed_reference_of_a_cell() {
    let files = [("Base.esm", base_esm()), ("Mod.esp", mod_esp())];
    let w = build(&files);
    let refs: Vec<_> = w
        .cell_refs(gid(0, 0x900))
        .expect("refs")
        .iter()
        .map(|g| (g.plugin_index(), g.local_id()))
        .collect();
    // Deleted references included (callers check flags); every ref once.
    assert_eq!(
        refs,
        [
            (0, 0xA02),
            (0, 0xA01),
            (0, 0xA03),
            (0, 0xA04),
            (0, 0xA05),
            (0, 0xA06),
            (0, 0xA07),
            (0, 0xA08),
            (1, 0x900)
        ]
    );
    assert!(w.cell_refs(gid(0, 0x777)).expect("none").is_empty());
}

#[test]
fn every_version_of_a_record_in_load_order() {
    let files = [("Base.esm", base_esm()), ("Mod.esp", mod_esp())];
    let w = build(&files);
    let plugins = |id| {
        w.with_record_versions(id, |info, _| info.plugin)
            .map(|r| r.expect("versions"))
    };
    assert_eq!(plugins(gid(0, 0x800)), Some(vec![0, 1]));
    assert_eq!(plugins(gid(0, 0x801)), Some(vec![0]));
    assert_eq!(plugins(gid(0, 0x777)), None);
}

#[test]
fn build_rejects_plugin_count_mismatch() {
    let d = base_esm();
    let info = PluginInfo::from_bytes("Base.esm", &d).expect("info");
    let (order, _) = LoadOrder::build(vec![info], &[]);
    assert!(matches!(
        World::build(order, Vec::new()),
        Err(Error::PluginCountMismatch { .. })
    ));
}

#[test]
fn model_path_normalisation() {
    assert_eq!(
        normalize_model_path("Architecture\\Whiterun\\Wall01.NIF"),
        "meshes/architecture/whiterun/wall01.nif"
    );
    assert_eq!(
        normalize_model_path("Meshes\\Lights\\Torch.nif"),
        "meshes/lights/torch.nif"
    );
    assert_eq!(normalize_model_path("/a/b.nif"), "meshes/a/b.nif");
}

#[test]
fn rotation_is_clockwise_positive_rx_ry_rz_of_negated_angles() {
    let close = |v: [f32; 3], w: [f32; 3]| v.iter().zip(w).all(|(a, b)| (a - b).abs() < 1e-6);
    let col = |m: [[f32; 3]; 3], c: usize| [m[0][c], m[1][c], m[2][c]];
    let half = std::f32::consts::FRAC_PI_2;
    // Z is a compass heading: +Y (north) turned by +90 degrees faces +X
    // (east), and +X turns to -Y.
    let m = rotation_matrix([0.0, 0.0, half]);
    assert!(close(col(m, 1), [1.0, 0.0, 0.0]));
    assert!(close(col(m, 0), [0.0, -1.0, 0.0]));
    // Z is applied first, then X about the world axis: +Y turns east to
    // +X, which X leaves alone; +X turns to -Y, which X (clockwise about
    // +X) takes up to +Z.
    let m = rotation_matrix([half, 0.0, half]);
    assert!(close(col(m, 1), [1.0, 0.0, 0.0]));
    assert!(close(col(m, 0), [0.0, 0.0, 1.0]));
    // Y after Z: +X turns to -Y, which Y leaves alone; +Z tips clockwise
    // about +Y, to -X.
    let m = rotation_matrix([0.0, half, half]);
    assert!(close(col(m, 0), [0.0, -1.0, 0.0]));
    assert!(close(col(m, 2), [-1.0, 0.0, 0.0]));
    // X after Y: +Z tips to -X under Y, which X leaves alone.
    let m = rotation_matrix([half, half, 0.0]);
    assert!(close(col(m, 2), [-1.0, 0.0, 0.0]));
    let t = sky_world::Transform {
        rotation: [half, half, 0.0],
        ..Default::default()
    };
    assert_eq!(t.rotation_matrix(), m);
}

#[test]
fn mod_index_beyond_master_count_means_the_plugin_itself() {
    // Vanilla AE Skyrim.esm has no masters yet uses mod index 1.
    let mut f = tes4(1, 0, &[], None);
    f.extend(group(*b"STAT", 0, &stat(0x0100_0800, "S", Some("a.nif"))));
    let r = Refr::new(0x0100_0A00, 0x0100_0800);
    f.extend(cell(0x0100_0900, "Odd", false, &[], &[r]));
    let files = [("Odd.esm", f)];
    let w = build(&files);
    let s = w.interior("Odd").expect("cell");
    assert_eq!(s.instances.len(), 1);
    assert_eq!(s.instances[0].base, gid(0, 0x800));
    assert_eq!(&*s.instances[0].model, "meshes/a.nif");
}

#[test]
fn records_by_signature_and_raw_record_access() {
    let files = [("Base.esm", base_esm()), ("Mod.esp", mod_esp())];
    let w = build(&files);
    let stats = w.ids_with_signature(*b"STAT");
    assert_eq!(stats, [gid(0, 0x800), gid(0, 0x803)]);
    // Overridden refs appear once; deleted ones are still indexed.
    let refs = w.ids_with_signature(*b"REFR");
    assert!(refs.contains(&gid(1, 0x900)));
    assert_eq!(refs.iter().filter(|&&r| r == gid(0, 0xA01)).count(), 1);
    // The winning record's header facts and body.
    let (info, len) = w
        .with_record(gid(0, 0xA02), |info, body| (info, body.data().len()))
        .expect("present")
        .expect("decodes");
    assert_eq!(info.signature.0, *b"REFR");
    assert_eq!(info.plugin, 1);
    assert_ne!(info.flags & DELETED, 0);
    assert!(len > 0);
    assert!(w.with_record(gid(0, 0x7777), |_, _| ()).is_none());
}

/// #110: a water activator's `WNAM` (its water type) comes with its
/// instances; other bases have none, and a null `WNAM` is none.
#[test]
fn water_activators_carry_their_water_type() {
    let acti = |id: u32, wnam: Option<u32>| {
        let mut body = sub(b"EDID", &zstr("Stream"));
        body.extend(sub(b"MODL", &zstr("Water\\Stream01.nif")));
        if let Some(w) = wnam {
            body.extend(sub(b"WNAM", &w.to_le_bytes()));
        }
        record(b"ACTI", 0, id, &body)
    };
    let mut f = tes4(1, 0, &[], None);
    f.extend(group(*b"STAT", 0, &stat(0x800, "Wall", Some("Wall.nif"))));
    let mut actis = acti(0x810, Some(0x820));
    actis.extend(acti(0x811, None));
    actis.extend(acti(0x812, Some(0)));
    f.extend(group(*b"ACTI", 0, &actis));
    let refs = [
        Refr::new(0xA01, 0x810),
        Refr::new(0xA02, 0x811),
        Refr::new(0xA03, 0x812),
        Refr::new(0xA04, 0x800),
    ];
    f.extend(cell(0x900, "Creek", false, &[], &refs));
    let files = [("Base.esm", f)];
    let w = build(&files);
    let s = w.interior("Creek").expect("cell");
    let water: Vec<_> = s.instances.iter().map(|i| i.water_type).collect();
    assert_eq!(water, [Some(gid(0, 0x820)), None, None, None]);
    assert_eq!(w.water_type_of(gid(0, 0x810)), Some(gid(0, 0x820)));
    assert_eq!(w.water_type_of(gid(0, 0x800)), None);
}

#[test]
fn an_interior_takes_the_inherited_lighting_from_its_template() {
    // XCLL of 92 bytes: ambient 1, directional 2, its own cube, inherit
    // flags "ambient" only.
    let mut xcll = [1u32, 2, 3].map(u32::to_le_bytes).concat();
    xcll.extend([0; 28]);
    xcll.extend([7u32; 6].map(u32::to_le_bytes).concat());
    xcll.extend([0; 24]);
    xcll.extend(1u32.to_le_bytes());
    let mut data = [10u32, 20, 30].map(u32::to_le_bytes).concat();
    data.extend([0; 80]);
    let template = record(
        b"LGTM",
        0,
        0x900,
        &[
            sub(b"DATA", &data),
            sub(b"DALC", &[5u32; 6].map(u32::to_le_bytes).concat()),
        ]
        .concat(),
    );
    let cell = |id: u32, edid: &str, template: u32| {
        let body = [
            sub(b"EDID", &zstr(edid)),
            sub(b"DATA", &[1, 0]),
            sub(b"XCLL", &xcll),
            sub(b"LTMP", &template.to_le_bytes()),
        ]
        .concat();
        record(b"CELL", 0, id, &body)
    };
    let cells = [
        cell(0x801, "Templated", 0x900),
        // A template that is not there leaves the cell's own lighting.
        cell(0x802, "Dangling", 0x999),
    ]
    .concat();
    let block = group(0i32.to_le_bytes(), 2, &group(3i32.to_le_bytes(), 3, &cells));
    let esm = [
        tes4(1, 0, &[], None),
        group(*b"LGTM", 0, &template),
        group(*b"CELL", 0, &block),
    ]
    .concat();
    let files = [("Skyrim.esm", esm)];
    let world = build(&files);
    let l = world.interior("Templated").unwrap().lighting.unwrap();
    assert_eq!(
        (l.ambient, l.directional, l.ambient_cube),
        (10, 2, Some([5; 6]))
    );
    let l = world.interior("Dangling").unwrap().lighting.unwrap();
    assert_eq!((l.ambient, l.ambient_cube), (1, Some([7; 6])));
}
