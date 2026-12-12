//! `BSTriShape` family, legacy geometry and `meshes()` on static shapes.

use super::{STATIC_FLAGS, ShapeSpec, tri_shape, triangle_vertices};
use crate::blocks::VertexAttributes as A;
use crate::testutil::{NifBuilder, W};
use crate::{BSTriShape, Block, GeometryKind, NiGeometry, Nif, NifError, TriShapeKind};

fn triangle_shape(name: i32) -> W {
    let v = triangle_vertices();
    tri_shape(&ShapeSpec {
        name,
        num_vertices: 3,
        vertex_bytes: &v,
        triangles: &[[0, 1, 2]],
        shader: 1,
        ..ShapeSpec::default()
    })
}

#[test]
fn bs_tri_shape_decodes_vertices_and_triangles() {
    let mut b = NifBuilder::new();
    let name = b.string("Tri");
    b.block("BSTriShape", triangle_shape(name).take());
    let nif = Nif::parse(&b.build()).unwrap();
    let s = nif.get::<BSTriShape>(0).unwrap();
    assert_eq!(s.kind, TriShapeKind::BSTriShape);
    assert_eq!(s.name(), Some("Tri"));
    assert_eq!(s.shader_property, Some(1));
    assert_eq!(s.alpha_property, None);
    assert_eq!(s.vertex_desc.attributes().0, STATIC_FLAGS);
    assert_eq!(s.num_vertices, 3);
    assert_eq!(s.num_triangles, 1);
    assert_eq!(s.data_size, 3 * 24 + 6);
    assert_eq!(s.vertices.len(), 3);
    assert_eq!(s.vertices.positions[1], [1.0, 0.0, 0.0]);
    assert_eq!(s.vertices.uvs[2], [0.0, 1.0]);
    let n = s.vertices.normals[0];
    assert!(
        n[0].abs() < 0.01 && n[1].abs() < 0.01 && (n[2] - 1.0).abs() < 1e-6,
        "{n:?}"
    );
    assert_eq!(s.triangles, vec![[0, 1, 2]]);
}

#[test]
fn sse_positions_are_floats_without_full_precision_flag() {
    let mut v = W::new();
    for p in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 2.0, 0.0]] {
        v.f32s(&p).f32(0.0);
    }
    let v = v.take();
    let mut body = tri_shape(&ShapeSpec {
        flags: A::VERTEX,
        num_vertices: 3,
        vertex_bytes: &v,
        triangles: &[[0, 1, 2]],
        ..ShapeSpec::default()
    });
    let mut b = NifBuilder::new();
    b.block("BSTriShape", body.take());
    let nif = Nif::parse(&b.build()).unwrap();
    let s = nif.get::<BSTriShape>(0).unwrap();
    assert_eq!(
        s.vertices.positions,
        vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 2.0, 0.0]]
    );
}

#[test]
fn data_size_mismatch_degrades_the_shape() {
    let mut w = triangle_shape(-1).take();
    // data size sits right after num vertices; corrupt it.
    let p = 72 + 16 + 12 + 8 + 2 + 2; // av object, bound, refs, desc, counts
    w[p..p + 4].copy_from_slice(&999u32.to_le_bytes());
    let mut b = NifBuilder::new();
    b.block("BSTriShape", w);
    let nif = Nif::parse(&b.build()).unwrap();
    assert!(nif.block(0).unwrap().is_unknown());
    assert!(matches!(
        &nif.warnings()[0].error,
        NifError::InBlock { source, .. }
            if matches!(**source, NifError::Invalid { what: "BSTriShape data size", value: 999 })
    ));
}

#[test]
fn subclasses_trailing_fields() {
    let mut w = triangle_shape(-1);
    w.u32(48)
        .f32s(&[1.0, 2.0, 3.0, 0.0, 4.0, 5.0, 6.0, 0.0, 7.0, 8.0, 9.0, 0.0]);
    let mut b = NifBuilder::new();
    b.block("BSDynamicTriShape", w.take());
    let nif = Nif::parse(&b.build()).unwrap();
    let s = nif.get::<BSTriShape>(0).unwrap();
    assert!(matches!(&s.kind, TriShapeKind::BSDynamicTriShape { vertices } if vertices.len() == 3));
    let m = nif.meshes().collect::<crate::Result<Vec<_>>>().unwrap();
    assert_eq!(
        m[0].positions,
        vec![[1.0, 2.0, 3.0], [4.0, 5.0, 6.0], [7.0, 8.0, 9.0]]
    );

    let mut w = triangle_shape(-1);
    w.u32(1).u32(0).u32(0);
    let mut b = NifBuilder::new();
    b.block("BSMeshLODTriShape", w.take());
    let nif = Nif::parse(&b.build()).unwrap();
    assert_eq!(
        nif.get::<BSTriShape>(0).unwrap().kind,
        TriShapeKind::BSMeshLODTriShape {
            lod_sizes: [1, 0, 0]
        }
    );
}

#[test]
fn meshes_from_bs_tri_shape() {
    let mut b = NifBuilder::new();
    let root = b.string("Root");
    let tri = b.string("Tri");
    let mut w = W::new();
    w.node(root, &[1]);
    b.block("BSFadeNode", w.take());
    b.block("BSTriShape", triangle_shape(tri).take());
    let nif = Nif::parse(&b.build()).unwrap();
    let meshes = nif.meshes().collect::<crate::Result<Vec<_>>>().unwrap();
    assert_eq!(meshes.len(), 1);
    let m = &meshes[0];
    assert_eq!(m.block, 1);
    assert_eq!(m.name.as_deref(), Some("Tri"));
    assert_eq!(
        m.positions,
        vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]
    );
    assert_eq!(m.uvs, vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]);
    assert_eq!(m.normals.len(), 3);
    assert_eq!(m.indices, vec![0, 1, 2]);
    assert_eq!(m.shader_property, Some(1));
    assert!(m.bone_weights.is_empty());
}

#[test]
fn bad_shape_does_not_lose_the_other_meshes() {
    let v = triangle_vertices();
    let mut b = NifBuilder::new();
    let mut w = W::new();
    w.node(-1, &[1, 2]);
    b.block("NiNode", w.take());
    let mut bad = tri_shape(&ShapeSpec {
        num_vertices: 3,
        vertex_bytes: &v,
        triangles: &[[0, 1, 3]],
        ..ShapeSpec::default()
    });
    b.block("BSTriShape", bad.take());
    b.block("BSTriShape", triangle_shape(-1).take());
    let nif = Nif::parse(&b.build()).unwrap();
    let results: Vec<_> = nif.meshes().collect();
    assert_eq!(results.len(), 2);
    assert!(matches!(
        &results[0],
        Err(NifError::InBlock { block: 1, source, .. })
            if matches!(**source, NifError::Invalid { what: "triangle index", value: 3 })
    ));
    assert_eq!(results[1].as_ref().unwrap().block, 2);
}

/// `NiTriShapeData` with 3 vertices, normals, one UV set and one triangle.
fn tri_shape_data() -> Vec<u8> {
    let mut w = W::new();
    w.i32(0).u16(3).u8(0).u8(0);
    w.u8(1)
        .vec3([0.0; 3])
        .vec3([2.0, 0.0, 0.0])
        .vec3([0.0, 2.0, 0.0]);
    w.u16(1).u32(0); // vector flags (1 UV set), material crc
    w.u8(1);
    for _ in 0..3 {
        w.vec3([0.0, 0.0, 1.0]);
    }
    w.vec3([0.5, 0.5, 0.0]).f32(1.5);
    w.u8(1);
    for _ in 0..3 {
        w.f32s(&[1.0, 0.0, 0.0, 1.0]);
    }
    w.f32s(&[0.0, 0.0, 1.0, 0.0, 0.0, 1.0]);
    w.u16(0).i32(-1); // consistency, additional data
    w.u16(1); // num triangles
    w.u32(3).u8(1).u16(0).u16(1).u16(2);
    w.u16(0); // match groups
    w.take()
}

#[test]
fn legacy_bslod_tri_shape_and_data() {
    let mut b = NifBuilder::new();
    let name = b.string("Leaves");
    let mut w = W::new();
    w.av_object(name, &[], [0.0; 3], 1.0);
    w.i32(1).i32(-1); // data, skin
    w.u32(0).i32(0).u8(0); // materials, active, needs update
    w.i32(-1).i32(-1); // shader, alpha
    w.u32(1).u32(0).u32(0);
    b.block("BSLODTriShape", w.take());
    b.block("NiTriShapeData", tri_shape_data());
    let nif = Nif::parse(&b.build()).unwrap();
    let g = nif.get::<NiGeometry>(0).unwrap();
    assert_eq!(
        g.kind,
        GeometryKind::BSLODTriShape {
            lod_sizes: [1, 0, 0]
        }
    );
    assert_eq!(g.data, Some(1));
    assert!(matches!(nif.block(1), Some(Block::GeometryData(d)) if d.radius == 1.5));
    let m = nif.meshes().collect::<crate::Result<Vec<_>>>().unwrap();
    assert_eq!(m.len(), 1);
    assert_eq!(m[0].name.as_deref(), Some("Leaves"));
    assert_eq!(m[0].positions[1], [2.0, 0.0, 0.0]);
    assert_eq!(m[0].uvs[2], [0.0, 1.0]);
    assert_eq!(m[0].colors[0], [255, 0, 0, 255]);
    assert_eq!(m[0].indices, vec![0, 1, 2]);
}

/// The 3D index alternate textures name shapes by: geometry in the order
/// the traversal first reaches it (a shape under two nodes counts once,
/// the children of a node in their order, not block order), then the
/// unreachable ones; particle systems count (even one that does not
/// decode), nodes do not.
#[test]
fn shape_blocks_count_each_geometry_once_in_traversal_order() {
    let mut b = NifBuilder::new();
    let mut w = W::new();
    // 0 root -> [3, 5, 1]; 1 node -> [2, 3]; 2, 3 shapes; 4 unreachable
    // shape; 5 a particle system.
    w.node(-1, &[3, 5, 1]);
    b.block("NiNode", w.take());
    let mut w = W::new();
    w.node(-1, &[2, 3]);
    b.block("NiNode", w.take());
    b.block("BSTriShape", triangle_shape(-1).take());
    b.block("BSTriShape", triangle_shape(-1).take());
    b.block("BSTriShape", triangle_shape(-1).take());
    b.block("NiParticleSystem", vec![0; 4]);
    let nif = Nif::parse(&b.build()).unwrap();
    assert_eq!(nif.shape_blocks(), [3, 5, 2, 4]);
    let meshes: Vec<u32> = nif.meshes().map(|m| m.unwrap().block).collect();
    assert_eq!(
        meshes,
        [3, 2, 3, 4],
        "meshes repeat a shape per path, skip particles"
    );
}
