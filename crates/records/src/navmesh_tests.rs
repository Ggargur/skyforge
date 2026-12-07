//! Synthetic `NAVM` and `NAVI` records.

use sky_esp::Record;

use super::*;
use crate::navmesh::*;

fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend((data.len() as u16).to_le_bytes());
    v.extend(data);
    v
}

fn rec(sig: &[u8; 4], form_id: u32, subs: &[Vec<u8>]) -> Vec<u8> {
    let body = subs.concat();
    let mut v = sig.to_vec();
    v.extend((body.len() as u32).to_le_bytes());
    v.extend(0u32.to_le_bytes());
    v.extend(form_id.to_le_bytes());
    v.extend([0u8; 8]);
    v.extend(body);
    v
}

fn body(bytes: &[u8]) -> &'static RecordBody<'static> {
    let bytes: &'static [u8] = Vec::leak(bytes.to_vec());
    let rec = Record::parse(bytes).expect("record");
    Box::leak(Box::new(RecordBody::new(&rec).expect("body")))
}

fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn f32s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn i16s(v: &[i16]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// A unit square of two triangles; triangle 1's far edge links to
/// triangle 7 of navmesh 0x99.
fn square() -> Vec<u8> {
    encode_nvnm(
        0x1234,
        &[
            [0.0, 0.0, 0.0],
            [100.0, 0.0, 0.0],
            [100.0, 100.0, 0.0],
            [0.0, 100.0, 0.0],
        ],
        &[
            NavTriangle {
                vertices: [0, 1, 2],
                edges: [-1, -1, 1],
                flags: 0,
                cover: 0,
            },
            NavTriangle {
                vertices: [0, 2, 3],
                edges: [0, 0, -1],
                flags: TRI_EDGE_LINK << 1,
                cover: 0,
            },
        ],
        &[EdgeLink {
            kind: 0,
            navmesh: FormRef(0x99),
            triangle: 7,
        }],
    )
}

#[test]
fn navmesh_geometry_decodes_and_round_trips() {
    let bytes = rec(
        b"NAVM",
        0x500,
        &[sub(b"NVNM", &square()), sub(b"ONAM", &[1, 2])],
    );
    let b = body(&bytes);
    let v = Navm::decode(b, false).expect("decode");
    let g = v.geometry.as_ref().expect("geometry");
    assert_eq!(g.version, 12);
    assert_eq!(g.cell.cell, Some(FormRef(0x1234)));
    assert_eq!(g.cell.grid, None);
    assert_eq!(g.vertex_count(), 4);
    assert_eq!(g.vertex(2), Some([100.0, 100.0, 0.0]));
    assert_eq!(g.vertex(4), None);
    assert_eq!(g.triangle_count(), 2);
    let t = g.triangle(1).expect("triangle");
    assert!(t.edge_is_link(1) && !t.edge_is_link(0));
    let link = g.edge_link(t.edges[1] as usize).expect("link");
    assert_eq!((link.navmesh, link.triangle), (FormRef(0x99), 7));
    assert_eq!(v.unknown.len(), 1, "ONAM kept raw");
    assert_eq!(Typed::Navm(v).subrecords_raw(), b.data());
}

#[test]
fn exterior_navmesh_has_a_grid_cell() {
    let mut d = u32s(&[12, 0xA5E9_A03C, 0x3C]);
    d.extend(i16s(&[-3, 5]));
    d.extend(u32s(&[0, 0, 0, 0, 0])); // no vertices .. cover
    d.extend(u32s(&[1])); // divisor 1: one grid cell
    d.extend(f32s(&[1.0, 2.0, 0.0, 0.0, 0.0, 9.0, 9.0, 9.0]));
    d.extend(u32s(&[2]));
    d.extend(i16s(&[4, 5]));
    let g = NavMeshGeometry::decode(&d).expect("decode");
    assert_eq!(g.cell.worldspace, FormRef(0x3C));
    assert_eq!(g.cell.grid, Some((5, -3)));
    assert_eq!(g.grid.divisor, 1);
    assert_eq!(g.grid_cells().collect::<Vec<_>>(), vec![vec![4, 5]]);
}

#[test]
fn bad_navmeshes_are_errors_not_panics() {
    let good = square();
    for cut in 0..good.len() {
        assert!(NavMeshGeometry::decode(&good[..cut]).is_err(), "cut {cut}");
    }
    // A triangle pointing past the vertex list.
    let mut bad = good.clone();
    // Header 16 + vertex count 4 + 4 vertices + triangle count 4.
    let at = 16 + 4 + 48 + 4;
    bad[at..at + 2].copy_from_slice(&9i16.to_le_bytes());
    assert!(NavMeshGeometry::decode(&bad).is_err());
    let mut long = good;
    long.push(0);
    assert!(NavMeshGeometry::decode(&long).is_err());
}

#[test]
fn navmesh_info_map_decodes_islands_doors_and_pathing() {
    let mut plain = u32s(&[0x10, 0]);
    plain.extend(f32s(&[1.0, 2.0, 3.0]));
    plain.extend(u32s(&[0, 2, 0x11, 0x12, 0, 1, 7, 0x77]));
    plain.push(0);
    plain.extend(u32s(&[0xA5E9_A03C, 0x3C]));
    plain.extend(i16s(&[-1, -30]));

    let mut island = u32s(&[0x20, 0x20]);
    island.extend(f32s(&[0.0; 3]));
    island.extend(u32s(&[0, 0, 0, 0]));
    island.push(1);
    island.extend(f32s(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]));
    island.extend(u32s(&[1]));
    island.extend(i16s(&[0, 1, 2]));
    island.extend(u32s(&[3]));
    island.extend(f32s(&[0.0; 9]));
    island.extend(u32s(&[0xA5E9_A03C, 0, 0x99]));

    let mut nvpp = u32s(&[1, 2, 0x10, 0x20]);
    nvpp.extend(u32s(&[1, 0x10, 5]));

    let bytes = rec(
        b"NAVI",
        0x12FB4,
        &[
            sub(b"NVER", &u32s(&[12])),
            sub(b"NVMI", &plain),
            sub(b"NVMI", &island),
            sub(b"NVPP", &nvpp),
        ],
    );
    let b = body(&bytes);
    let v = Navi::decode(b, false).expect("decode");
    assert_eq!(v.version, Some(12));
    let a = &v.infos[0];
    assert_eq!(a.merged_to, vec![FormRef(0x11), FormRef(0x12)]);
    assert_eq!(a.linked_doors[0].door, FormRef(0x77));
    assert_eq!(a.cell.grid, Some((-30, -1)));
    let i = v.infos[1].island.as_ref().expect("island");
    assert_eq!((i.triangles.len(), i.vertices.len()), (1, 3));
    assert_eq!(v.infos[1].cell.cell, Some(FormRef(0x99)));
    let p = v.preferred.as_ref().expect("NVPP");
    assert_eq!(p.sets, vec![vec![FormRef(0x10), FormRef(0x20)]]);
    assert_eq!(p.tree, vec![(FormRef(0x10), 5)]);
    assert_eq!(Typed::Navi(v).subrecords_raw(), b.data());
}
