//! Skinning blocks and skinned `meshes()`.

use super::{ShapeSpec, tri_shape};
use crate::blocks::VertexAttributes as A;
use crate::testutil::{NifBuilder, W, vertex_desc};
use crate::{NiSkinData, NiSkinInstance, NiSkinPartition, Nif};

const SKIN_FLAGS: u16 = A::VERTEX | A::UVS | A::SKINNED | A::FULL_PRECISION;

/// Skinned vertex: position, uv, 4 half weights, 4 bone indices (32 bytes).
fn skinned_vertex(w: &mut W, p: [f32; 3], bone: u8) {
    w.vec3(p).f32(0.0).u16(0).u16(0);
    w.u16(0x3c00).u16(0).u16(0).u16(0);
    w.bytes(&[bone, 0, 0, 0]);
}

fn skin_partition(vertices: usize) -> Vec<u8> {
    let desc = vertex_desc(SKIN_FLAGS);
    let mut v = W::new();
    for i in 0..vertices {
        skinned_vertex(&mut v, [i as f32, 0.0, 0.0], (i % 2) as u8);
    }
    let v = v.take();
    let mut w = W::new();
    w.u32(2); // partitions
    w.u32(v.len() as u32)
        .u32(desc.vertex_size() as u32)
        .u64(desc.0);
    w.bytes(&v);
    // Partition 0: vertices 0..3, one triangle, one bone, no strips.
    let parts: [(&[u16], [u16; 3]); 2] = [(&[0, 1, 2], [0, 1, 2]), (&[1, 2, 3], [1, 3, 2])];
    for (map, tri) in parts {
        w.u16(map.len() as u16).u16(1).u16(1).u16(0).u16(1);
        w.u16(0); // bones
        w.u8(1);
        for &m in map {
            w.u16(m);
        }
        w.u8(1).f32s(&[1.0, 1.0, 1.0]); // weights
        w.u8(1).u16(tri[0]).u16(tri[1]).u16(tri[2]); // faces
        w.u8(1).bytes(&[0, 0, 0]); // bone indices
        w.u8(0).u8(1); // lod level, global vb
        w.u64(desc.0).u16(tri[0]).u16(tri[1]).u16(tri[2]); // SSE copy
    }
    w.take()
}

fn skinned_nif() -> Nif {
    let mut b = NifBuilder::new();
    let root = b.string("Root");
    let bone = b.string("Bone");
    let body = b.string("Body");
    let mut w = W::new();
    w.node(root, &[1, 2]);
    b.block("NiNode", w.take()); // 0
    let mut w = W::new();
    w.node(bone, &[]);
    b.block("NiNode", w.take()); // 1
    let mut shape = tri_shape(&ShapeSpec {
        name: body,
        skin: 3,
        flags: SKIN_FLAGS,
        num_vertices: 4,
        triangles: &[[0, 0, 0], [0, 0, 0]],
        inline: false,
        ..ShapeSpec::default()
    });
    b.block("BSTriShape", shape.take()); // 2
    let mut w = W::new();
    w.i32(4).i32(5).i32(0).refs(&[1]).u32(1).u16(1).u16(32);
    b.block("BSDismemberSkinInstance", w.take()); // 3
    let mut w = W::new();
    w.mat33(crate::math::IDENTITY33).vec3([0.0; 3]).f32(1.0);
    w.u32(1).u8(1);
    w.mat33(crate::math::IDENTITY33)
        .vec3([1.0, 2.0, 3.0])
        .f32(1.0);
    w.vec3([0.0; 3]).f32(10.0);
    w.u16(2).u16(0).f32(1.0).u16(1).f32(0.5);
    b.block("NiSkinData", w.take()); // 4
    b.block("NiSkinPartition", skin_partition(4)); // 5
    Nif::parse(&b.build()).unwrap()
}

#[test]
fn skin_instance_and_data() {
    let nif = skinned_nif();
    let inst = nif.get::<NiSkinInstance>(3).unwrap();
    assert_eq!(inst.data, Some(4));
    assert_eq!(inst.skin_partition, Some(5));
    assert_eq!(inst.skeleton_root, Some(0));
    assert_eq!(inst.bones, vec![Some(1)]);
    let parts = inst.dismember_partitions.as_ref().unwrap();
    assert_eq!((parts[0].part_flag, parts[0].body_part), (1, 32));

    let data = nif.get::<NiSkinData>(4).unwrap();
    assert!(data.has_vertex_weights);
    assert_eq!(data.bones.len(), 1);
    assert_eq!(data.bones[0].skin_transform.translation, [1.0, 2.0, 3.0]);
    assert_eq!(data.bones[0].bounding_sphere_radius, 10.0);
    assert_eq!(data.bones[0].vertex_weights, vec![(0, 1.0), (1, 0.5)]);
}

#[test]
fn plain_skin_instance() {
    let mut w = W::new();
    w.i32(1).i32(2).i32(0).refs(&[3, 4]);
    let mut b = NifBuilder::new();
    b.block("NiSkinInstance", w.take());
    let nif = Nif::parse(&b.build()).unwrap();
    let inst = nif.get::<NiSkinInstance>(0).unwrap();
    assert_eq!(inst.bones, vec![Some(3), Some(4)]);
    assert!(inst.dismember_partitions.is_none());
}

#[test]
fn sse_skin_partition_with_global_vertex_buffer() {
    let nif = skinned_nif();
    let p = nif.get::<NiSkinPartition>(5).unwrap();
    assert_eq!(p.vertex_size, 32);
    assert_eq!(p.vertices.len(), 4);
    assert_eq!(p.vertices.positions[3], [3.0, 0.0, 0.0]);
    assert_eq!(p.vertices.bone_weights[0], [1.0, 0.0, 0.0, 0.0]);
    assert_eq!(p.vertices.bone_indices[1], [1, 0, 0, 0]);
    assert_eq!(p.partitions.len(), 2);
    let q = &p.partitions[1];
    assert_eq!(q.vertex_map, vec![1, 2, 3]);
    assert_eq!(q.vertex_weights.len(), 3);
    assert_eq!(q.triangles, vec![[1, 3, 2]]);
    assert_eq!(q.triangles_copy, vec![[1, 3, 2]]);
    assert!(q.global_vb);
    assert_eq!(q.global_triangles(), vec![[1, 3, 2]]);
}

#[test]
fn skinned_mesh_reads_partition_buffer() {
    let nif = skinned_nif();
    let meshes = nif.meshes().collect::<crate::Result<Vec<_>>>().unwrap();
    assert_eq!(meshes.len(), 1);
    let m = &meshes[0];
    assert_eq!(m.name.as_deref(), Some("Body"));
    assert_eq!(m.positions.len(), 4);
    assert_eq!(m.indices, vec![0, 1, 2, 1, 3, 2]);
    assert_eq!(m.bone_indices.len(), 4);
    assert_eq!(m.skin, Some(3));
}

/// SSE partition triangles (and their copy) index the shared vertex
/// buffer directly. Partitions here use scrambled vertex maps, so reading
/// the triangles as partition-local indices would give different results.
#[test]
fn multi_partition_triangles_copy_is_global() {
    let desc = vertex_desc(SKIN_FLAGS);
    let mut v = W::new();
    for i in 0..6 {
        skinned_vertex(&mut v, [i as f32, 0.0, 0.0], 0);
    }
    let v = v.take();
    let mut w = W::new();
    w.u32(3);
    w.u32(v.len() as u32)
        .u32(desc.vertex_size() as u32)
        .u64(desc.0);
    w.bytes(&v);
    let parts: [(&[u16], [u16; 3]); 3] = [
        (&[5, 0, 3], [5, 3, 0]),
        (&[1, 4, 2], [2, 4, 1]),
        (&[3, 4, 5], [5, 4, 3]),
    ];
    for (map, tri) in parts {
        w.u16(3).u16(1).u16(1).u16(0).u16(1);
        w.u16(0);
        w.u8(1);
        for &m in map {
            w.u16(m);
        }
        w.u8(0); // no weights
        w.u8(1).u16(tri[0]).u16(tri[1]).u16(tri[2]);
        w.u8(0); // no bone indices
        w.u8(0).u8(1);
        w.u64(desc.0).u16(tri[0]).u16(tri[1]).u16(tri[2]);
    }
    let mut b = NifBuilder::new();
    let shape = tri_shape(&ShapeSpec {
        skin: 1,
        flags: SKIN_FLAGS,
        num_vertices: 6,
        triangles: &[[0, 0, 0]; 3],
        inline: false,
        ..ShapeSpec::default()
    })
    .take();
    b.block("BSTriShape", shape);
    let mut inst = W::new();
    inst.i32(-1).i32(2).i32(-1).refs(&[]);
    b.block("NiSkinInstance", inst.take());
    b.block("NiSkinPartition", w.take());
    let nif = Nif::parse(&b.build()).unwrap();
    assert!(nif.warnings().is_empty(), "{:?}", nif.warnings());
    let p = nif.get::<NiSkinPartition>(2).unwrap();
    for (part, (_, tri)) in p.partitions.iter().zip(parts) {
        assert_eq!(part.triangles_copy, vec![tri]);
        assert_eq!(part.global_triangles(), vec![tri]);
    }
    let m = nif.mesh(0).unwrap().unwrap();
    assert_eq!(m.indices, vec![5, 3, 0, 2, 4, 1, 5, 4, 3]);
    assert_eq!(m.positions[5], [5.0, 0.0, 0.0]);
}

#[test]
fn strips_and_vertex_map_without_sse_copy() {
    use crate::blocks::SkinPartition;
    let p = SkinPartition {
        num_vertices: 4,
        num_triangles: 2,
        bones: vec![],
        num_weights_per_vertex: 0,
        vertex_map: vec![10, 11, 12, 13],
        vertex_weights: vec![],
        strips: vec![vec![0, 1, 2, 3]],
        triangles: vec![],
        bone_indices: vec![],
        lod_level: 0,
        global_vb: false,
        vertex_desc: Default::default(),
        triangles_copy: vec![],
    };
    assert_eq!(p.global_triangles(), vec![[10, 11, 12], [11, 13, 12]]);
}
