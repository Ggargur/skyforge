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
    // C = Root(t=10, s=2) * A(t=1) * C(t=(0,1,0)) → (10 + 2*1, 2*1, 0)
    let c = visits.iter().find(|v| v.index == 3).unwrap();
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
    assert!(nif.meshes().unwrap().is_empty());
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
