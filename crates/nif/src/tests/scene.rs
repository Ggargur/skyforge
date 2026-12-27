//! Roots, typed access and traversal.

use crate::testutil::{NifBuilder, W};
use crate::{Block, ExtraData, NiNode, Nif};

/// Root(0) → [A(1) → [C(3)], B(2)], plus an extra-data block (4).
fn tree() -> Nif {
    let mut b = NifBuilder::new();
    let names: Vec<i32> = ["Root", "A", "B", "C"]
        .iter()
        .map(|s| b.string(s))
        .collect();
    let mut w = W::new();
    w.av_object(names[0], &[4], [10.0, 0.0, 0.0], 2.0)
        .refs(&[1, 2])
        .refs(&[]);
    b.block("BSFadeNode", w.take());
    let mut w = W::new();
    w.av_object(names[1], &[], [1.0, 0.0, 0.0], 1.0)
        .refs(&[3])
        .refs(&[]);
    b.block("NiNode", w.take());
    let mut w = W::new();
    w.node(names[2], &[]);
    b.block("NiNode", w.take());
    let mut w = W::new();
    w.av_object(names[3], &[], [0.0, 1.0, 0.0], 1.0)
        .refs(&[])
        .refs(&[]);
    b.block("NiNode", w.take());
    let mut w = W::new();
    w.i32(-1).u32(0x82);
    b.block("BSXFlags", w.take());
    Nif::parse(&b.build()).unwrap()
}

#[test]
fn roots_and_typed_access() {
    let nif = tree();
    let roots: Vec<u32> = nif.roots().map(|(i, _)| i).collect();
    assert_eq!(roots, vec![0]);
    assert_eq!(nif.get::<NiNode>(1).unwrap().name(), Some("A"));
    assert!(nif.get::<ExtraData>(1).is_none());
    assert!(nif.get::<NiNode>(99).is_none());
    let root = nif.get::<NiNode>(0).unwrap();
    assert!(
        nif.get_ref::<ExtraData>(root.av.net.extra_data[0])
            .is_some()
    );
    assert_eq!(nif.children(0), &[Some(1), Some(2)]);
    assert!(nif.children(4).is_empty());
    assert!(nif.block(0).unwrap().as_node().is_some());
}

#[test]
fn walk_is_depth_first_with_accumulated_transforms() {
    let nif = tree();
    let visits: Vec<_> = nif.walk().collect();
    let order: Vec<(u32, usize, Option<u32>)> = visits
        .iter()
        .map(|v| (v.index, v.depth, v.parent))
        .collect();
    assert_eq!(
        order,
        vec![
            (0, 0, None),
            (1, 1, Some(0)),
            (3, 2, Some(1)),
            (2, 1, Some(0))
        ]
    );
    // The root's own transform (t=10, s=2) is not applied: C = A(t=1) *
    // C(t=(0,1,0)) → (1, 1, 0).
    let c = visits.iter().find(|v| v.index == 3).unwrap();
    assert_eq!(c.transform.translation, [1.0, 1.0, 0.0]);
    assert_eq!(c.transform.scale, 1.0);
    // Composed in, it would be Root(t=10, s=2) * A * C → (12, 2, 0).
    let raw: Vec<_> = nif.walk_with_roots().collect();
    let c = raw.iter().find(|v| v.index == 3).unwrap();
    assert_eq!(c.transform.translation, [12.0, 2.0, 0.0]);
    assert_eq!(c.transform.scale, 2.0);
}

#[test]
fn walk_terminates_on_cycles_and_bad_refs() {
    let mut b = NifBuilder::new();
    let mut w = W::new();
    w.node(-1, &[1, 7]);
    b.block("NiNode", w.take());
    let mut w = W::new();
    w.node(-1, &[0, 1]);
    b.block("NiNode", w.take());
    let nif = Nif::parse(&b.build()).unwrap();
    let idx: Vec<u32> = nif.walk().map(|v| v.index).collect();
    assert_eq!(idx, vec![0, 1]);
    assert!(
        nif.meshes()
            .collect::<crate::Result<Vec<_>>>()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn walk_handles_non_node_roots() {
    let mut b = NifBuilder::new();
    b.block("NiFoo", vec![]);
    let nif = Nif::parse(&b.build()).unwrap();
    let v: Vec<_> = nif.walk().collect();
    assert_eq!(v.len(), 1);
    assert!(matches!(v[0].block, Block::Unknown { .. }));
}

#[test]
fn shared_block_is_visited_once_per_parent_path() {
    // Root(0) → [A(1, t=(1,0,0)), B(2, t=(0,5,0))]; both A and B → S(3).
    let mut b = NifBuilder::new();
    let mut w = W::new();
    w.node(-1, &[1, 2]);
    b.block("NiNode", w.take());
    for t in [[1.0, 0.0, 0.0], [0.0, 5.0, 0.0]] {
        let mut w = W::new();
        w.av_object(-1, &[], t, 1.0).refs(&[3]).refs(&[]);
        b.block("NiNode", w.take());
    }
    let mut w = W::new();
    w.av_object(-1, &[], [0.0, 0.0, 2.0], 1.0)
        .refs(&[])
        .refs(&[]);
    b.block("NiNode", w.take());
    let nif = Nif::parse(&b.build()).unwrap();
    let s: Vec<_> = nif.walk().filter(|v| v.index == 3).collect();
    assert_eq!(s.len(), 2);
    assert_eq!(s[0].parent, Some(1));
    assert_eq!(s[0].transform.translation, [1.0, 0.0, 2.0]);
    assert_eq!(s[1].parent, Some(2));
    assert_eq!(s[1].transform.translation, [0.0, 5.0, 2.0]);
}

#[test]
fn diamond_chains_cannot_explode_the_walk() {
    // 24 stacked diamonds: 2^24 root-to-leaf paths.
    let levels = 24;
    let mut b = NifBuilder::new();
    for l in 0..levels {
        let top = 3 * l;
        let mut w = W::new();
        w.node(-1, &[top + 1, top + 2]);
        b.block("NiNode", w.take());
        for _ in 0..2 {
            let mut w = W::new();
            w.node(-1, &[top + 3]);
            b.block("NiNode", w.take());
        }
    }
    let mut w = W::new();
    w.node(-1, &[]);
    b.block("NiNode", w.take());
    let nif = Nif::parse(&b.build()).unwrap();
    let n = nif.walk().count();
    assert!(
        n <= crate::scene::max_visits(nif.blocks().len()),
        "{n} visits"
    );
}

#[test]
fn mesh_uses_the_first_path_transform() {
    use super::{ShapeSpec, tri_shape, triangle_vertices};
    let v = triangle_vertices();
    let shape = || {
        tri_shape(&ShapeSpec {
            num_vertices: 3,
            vertex_bytes: &v,
            triangles: &[[0, 1, 2]],
            ..ShapeSpec::default()
        })
        .take()
    };
    let mut b = NifBuilder::new();
    let mut w = W::new();
    w.node(-1, &[1]);
    b.block("NiNode", w.take());
    let mut w = W::new();
    w.av_object(-1, &[], [3.0, 0.0, 0.0], 1.0)
        .refs(&[2])
        .refs(&[]);
    b.block("NiNode", w.take());
    b.block("BSTriShape", shape());
    b.block("BSTriShape", shape());
    let nif = Nif::parse(&b.build()).unwrap();
    let m = nif.mesh(2).unwrap().unwrap();
    assert_eq!(m.transform.translation, [3.0, 0.0, 0.0]);
    // Block 3 is not reachable from a root: identity transform.
    let m = nif.mesh(3).unwrap().unwrap();
    assert_eq!(m.transform, crate::Transform::IDENTITY);
    assert!(nif.mesh(0).unwrap().is_none());
    assert!(nif.mesh(1).unwrap().is_none());
}

#[test]
fn bsx_flags_read_from_the_root_and_editor_marker_bit() {
    let nif = tree();
    assert_eq!(nif.bsx_flags(), Some(0x82));
    assert!(!nif.is_editor_marker());
}

#[test]
fn editor_marker_is_bit_5_of_bsx_flags() {
    let mut b = NifBuilder::new();
    let name = b.string("Root");
    let mut w = W::new();
    w.av_object(name, &[1], [0.0; 3], 1.0).refs(&[]).refs(&[]);
    b.block("BSFadeNode", w.take());
    let mut w = W::new();
    w.i32(-1).u32(0x23);
    b.block("BSXFlags", w.take());
    let nif = Nif::parse(&b.build()).unwrap();
    assert!(nif.is_editor_marker());
    let mut b = NifBuilder::new();
    let name = b.string("Root");
    let mut w = W::new();
    w.av_object(name, &[], [0.0; 3], 1.0).refs(&[]).refs(&[]);
    b.block("BSFadeNode", w.take());
    let nif = Nif::parse(&b.build()).unwrap();
    assert_eq!(nif.bsx_flags(), None);
    assert!(!nif.is_editor_marker());
}

/// Root(0, rotated 90 degrees about z and moved) → shape(1) at (1, 0, 0).
fn rotated_root() -> Nif {
    use super::{ShapeSpec, tri_shape, triangle_vertices};
    let v = triangle_vertices();
    let mut b = NifBuilder::new();
    let mut w = W::new();
    let rot_z90 = [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    w.av_object_rotated(-1, &[], [50.0, 60.0, 70.0], rot_z90, 2.0)
        .refs(&[1])
        .refs(&[]);
    b.block("BSFadeNode", w.take());
    b.block(
        "BSTriShape",
        tri_shape(&ShapeSpec {
            num_vertices: 3,
            vertex_bytes: &v,
            triangles: &[[0, 1, 2]],
            translation: [1.0, 0.0, 0.0],
            ..ShapeSpec::default()
        })
        .take(),
    );
    Nif::parse(&b.build()).unwrap()
}

#[test]
fn the_roots_own_transform_is_replaced_by_the_placement() {
    // The engine sets the root's local transform to the reference's
    // placement, so whatever the file stores there (several hundred
    // vanilla wall and floor pieces carry a 90 degree turn) never shows.
    let nif = rotated_root();
    let visits: Vec<_> = nif.walk().collect();
    assert_eq!(visits[0].transform, crate::Transform::IDENTITY);
    assert_eq!(visits[1].transform.translation, [1.0, 0.0, 0.0]);
    assert_eq!(visits[1].transform.rotation, crate::math::IDENTITY33);
    assert_eq!(visits[1].transform.scale, 1.0);
    let m = nif.mesh(1).unwrap().unwrap();
    assert_eq!(m.transform.translation, [1.0, 0.0, 0.0]);
    assert_eq!(nif.transform_of(1).unwrap().translation, [1.0, 0.0, 0.0]);
    let from_meshes: Vec<_> = nif.meshes().collect::<crate::Result<_>>().unwrap();
    assert_eq!(from_meshes[0].transform.translation, [1.0, 0.0, 0.0]);
}

#[test]
fn walk_with_roots_keeps_the_stored_root_transform() {
    let nif = rotated_root();
    let visits: Vec<_> = nif.walk_with_roots().collect();
    assert_eq!(visits[0].transform.translation, [50.0, 60.0, 70.0]);
    assert_eq!(visits[0].transform.scale, 2.0);
    // Shape at (1,0,0) under Rz(90) * 2 + (50,60,70) → (50, 62, 70).
    let t = visits[1].transform.apply([0.0; 3]);
    assert!(
        (t[0] - 50.0).abs() < 1e-4 && (t[1] - 62.0).abs() < 1e-4,
        "{t:?}"
    );
}

/// A node, its switch of two children (with `index` active) and the
/// children: the switch is block 0.
fn switch(index: u32) -> Nif {
    let mut b = NifBuilder::new();
    let name = b.string("Plant");
    let mut w = W::new();
    w.node(name, &[1, 2]).u16(3).u32(index);
    b.block("NiSwitchNode", w.take());
    for _ in 0..2 {
        let mut w = W::new();
        w.node(name, &[]);
        b.block("NiNode", w.take());
    }
    Nif::parse(&b.build()).unwrap()
}

#[test]
fn a_switch_draws_its_active_child_and_a_picked_plant_its_second() {
    assert_eq!(switch(0).undrawn(None), [false, false, true]);
    assert_eq!(switch(1).undrawn(None), [false, true, false]);
    for tree in [false, true] {
        assert_eq!(switch(0).undrawn(Some(tree)), [false, true, false]);
    }
    // Out of range: neither.
    assert_eq!(switch(9).undrawn(None), [false, true, true]);
}

#[test]
fn a_picked_plant_with_no_switch_keeps_its_mesh_and_a_tree_does_not() {
    let nif = tree();
    assert!(nif.undrawn(None).iter().all(|&off| !off));
    assert!(nif.undrawn(Some(false)).iter().all(|&off| !off));
    assert!(nif.undrawn(Some(true)).iter().all(|&off| off));
}
