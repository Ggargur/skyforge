//! Truncated and corrupted inputs must produce errors, never panics.

use super::{ShapeSpec, tri_shape, triangle_vertices};
use crate::Nif;
use crate::testutil::{NifBuilder, W};

/// A file exercising most block parsers.
fn rich_file() -> Vec<u8> {
    let mut b = NifBuilder::new();
    let root = b.string("Root");
    let mut w = W::new();
    w.node(root, &[1]);
    b.block("BSFadeNode", w.take());
    let v = triangle_vertices();
    let mut shape = tri_shape(&ShapeSpec {
        num_vertices: 3,
        vertex_bytes: &v,
        triangles: &[[0, 1, 2]],
        shader: 2,
        ..ShapeSpec::default()
    });
    b.block("BSTriShape", shape.take());
    let mut w = W::new();
    w.u32(5).object_net(-1, &[]).u32(0).u32(0);
    w.f32s(&[0.0; 4])
        .i32(3)
        .f32s(&[0.0; 4])
        .u32(0)
        .f32s(&[0.0; 9]);
    w.f32s(&[1.0, 0.5, 0.5]);
    b.block("BSLightingShaderProperty", w.take());
    let mut w = W::new();
    w.u32(2).sized_string("a.dds").sized_string("b.dds");
    b.block("BSShaderTextureSet", w.take());
    let mut w = W::new();
    w.i32(-1).u32(2).sized_string("x").sized_string("yz");
    b.block("NiStringsExtraData", w.take());
    b.build()
}

#[test]
fn rich_file_parses() {
    let nif = Nif::parse(&rich_file()).unwrap();
    assert_eq!(nif.blocks().len(), 5);
    assert!(nif.blocks().iter().all(|b| !b.is_unknown()));
    assert_eq!(
        nif.meshes()
            .collect::<crate::Result<Vec<_>>>()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn every_truncation_is_an_error() {
    let data = rich_file();
    for len in 0..data.len() {
        assert!(
            Nif::parse(&data[..len]).is_err(),
            "prefix of {len} bytes parsed"
        );
    }
}

#[test]
fn random_corruption_never_panics() {
    let data = rich_file();
    // Deterministic xorshift so failures are reproducible.
    let mut s: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        s
    };
    for _ in 0..20_000 {
        let mut d = data.clone();
        for _ in 0..1 + next() % 4 {
            let i = (next() % d.len() as u64) as usize;
            d[i] = (next() & 0xff) as u8;
        }
        if let Ok(nif) = Nif::parse(&d) {
            let _ = nif.meshes().count();
            let _ = nif.walk().count();
        }
    }
}
