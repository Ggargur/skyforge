//! Havok collision blocks over synthetic fixtures.

use crate::testutil::{NifBuilder, W};
use crate::{
    Block, Breakable, CmsMaterial, CollisionObject, CompressedMeshData, Constraint, ConstraintKind,
    HavokFilter, HavokShape, Nif, RigidBody, ShapePhantom,
};

fn single(type_name: &str, body: Vec<u8>) -> Nif {
    let mut b = NifBuilder::new();
    b.block(type_name, body);
    let nif = Nif::parse(&b.build()).unwrap();
    assert!(nif.warnings().is_empty(), "{:?}", nif.warnings());
    nif
}

fn shape(type_name: &str, body: Vec<u8>) -> HavokShape {
    single(type_name, body)
        .get::<HavokShape>(0)
        .unwrap()
        .clone()
}

/// `bhkWorldObject` prefix: shape, filter, 20 bytes of cinfo.
fn world_object(w: &mut W, shape: i32, layer: u8) {
    w.i32(shape).u8(layer).u8(0).u16(0);
    w.bytes(&[0; 20]);
}

/// A complete `bhkRigidBody` body with the given filter layer,
/// translation, rotation, mass and motion system.
pub(crate) fn rigid_body(
    shape: i32,
    layer: u8,
    translation: [f32; 3],
    rotation: [f32; 4],
    mass: f32,
    motion: u8,
) -> Vec<u8> {
    let mut w = W::new();
    world_object(&mut w, shape, layer);
    w.u8(1).u8(0).u16(0xffff); // entity cinfo
    w.u32(0).u8(layer).u8(0).u16(0).bytes(&[0; 8]);
    w.u8(1).u8(0).u16(0xffff);
    w.vec3(translation).f32(0.0);
    w.f32s(&rotation);
    w.f32s(&[0.0; 8]); // velocities
    w.f32s(&[0.0; 12]); // inertia
    w.f32s(&[0.0; 4]); // center
    w.f32(mass)
        .f32s(&[0.1, 0.05, 1.0, 1.0, 0.5, 0.0, 0.4, 104.4, 31.57, 0.15]);
    w.u8(motion).u8(1).u8(1).u8(4).u8(0).u8(0).u8(0).u8(0);
    w.bytes(&[0; 12]);
    w.refs(&[]).u16(0);
    w.take()
}

#[test]
fn collision_object_links_node_and_body() {
    let mut w = W::new();
    w.i32(0).u16(0x81).i32(3);
    let nif = single("bhkCollisionObject", w.take());
    let c = nif.get::<CollisionObject>(0).unwrap();
    assert_eq!((c.target, c.flags, c.body), (Some(0), 0x81, Some(3)));

    let mut w = W::new();
    w.i32(0).u16(9).i32(2).f32(1.0).f32(1.0);
    let nif = single("bhkBlendCollisionObject", w.take());
    assert_eq!(nif.get::<CollisionObject>(0).unwrap().body, Some(2));
}

#[test]
fn rigid_body_fields_and_size() {
    let body = rigid_body(5, 4, [1.0, 2.0, 3.0], [0.0, 0.0, 0.0, 1.0], 5.0, 3);
    assert_eq!(body.len(), 250, "vanilla size without constraints");
    let nif = single("bhkRigidBodyT", body);
    let rb = nif.get::<RigidBody>(0).unwrap();
    assert!(rb.transformed);
    assert_eq!(rb.shape, Some(5));
    assert_eq!(rb.filter.layer, 4);
    assert_eq!(rb.translation, [1.0, 2.0, 3.0, 0.0]);
    assert_eq!(rb.rotation, [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(rb.mass, 5.0);
    assert_eq!(rb.friction, 0.5);
    assert_eq!(rb.motion_system, 3);
    assert_eq!(rb.quality_type, 4);
    assert!(rb.constraints.is_empty());

    let nif = single("bhkRigidBody", rigid_body(1, 1, [0.0; 3], [0.0; 4], 0.0, 7));
    assert!(!nif.get::<RigidBody>(0).unwrap().transformed);
}

#[test]
fn primitive_shapes() {
    let mut w = W::new();
    w.u32(7).f32(0.5);
    assert_eq!(
        shape("bhkSphereShape", w.take()),
        HavokShape::Sphere {
            material: 7,
            radius: 0.5
        }
    );

    let mut w = W::new();
    w.u32(7)
        .f32(0.01)
        .bytes(&[0; 8])
        .vec3([1.0, 2.0, 3.0])
        .f32(0.0);
    assert_eq!(
        shape("bhkBoxShape", w.take()),
        HavokShape::Box {
            material: 7,
            radius: 0.01,
            half_extents: [1.0, 2.0, 3.0]
        }
    );

    let mut w = W::new();
    w.u32(7).f32(0.2).bytes(&[0; 8]);
    w.vec3([0.0, 0.0, -1.0])
        .f32(0.2)
        .vec3([0.0, 0.0, 1.0])
        .f32(0.2);
    assert_eq!(
        shape("bhkCapsuleShape", w.take()),
        HavokShape::Capsule {
            material: 7,
            radius: 0.2,
            a: [0.0, 0.0, -1.0],
            b: [0.0, 0.0, 1.0]
        }
    );

    let mut w = W::new();
    w.u32(7).f32(0.01).bytes(&[0; 8]);
    w.f32s(&[0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 2.0, 0.0]).f32(0.5);
    w.bytes(&[0; 12]);
    assert!(matches!(
        shape("bhkCylinderShape", w.take()),
        HavokShape::Cylinder { cylinder_radius, .. } if cylinder_radius == 0.5
    ));
}

#[test]
fn convex_vertices_shape() {
    let mut w = W::new();
    w.u32(1).f32(0.05).bytes(&[0; 24]);
    w.u32(2).f32s(&[0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]);
    w.u32(1).f32s(&[0.0, 0.0, 1.0, -0.5]);
    let HavokShape::ConvexVertices {
        vertices, normals, ..
    } = shape("bhkConvexVerticesShape", w.take())
    else {
        panic!("not convex");
    };
    assert_eq!(vertices.len(), 2);
    assert_eq!(normals, vec![[0.0, 0.0, 1.0, -0.5]]);
}

#[test]
fn transform_list_and_mopp() {
    let mut m = [0.0f32; 16];
    m[0] = 1.0;
    m[5] = 1.0;
    m[10] = 1.0;
    m[12] = 4.0;
    m[15] = 1.0;
    let mut w = W::new();
    w.i32(2).u32(1).f32(0.01).bytes(&[0; 8]).f32s(&m);
    assert_eq!(
        shape("bhkConvexTransformShape", w.take()),
        HavokShape::Transform {
            convex: true,
            shape: Some(2),
            material: 1,
            radius: 0.01,
            transform: m
        }
    );

    let mut w = W::new();
    w.refs(&[1, 2]).u32(9).bytes(&[0; 24]);
    w.u32(2).u8(1).u8(0).u16(0).u8(12).u8(0).u16(0);
    let HavokShape::List {
        shapes, filters, ..
    } = shape("bhkListShape", w.take())
    else {
        panic!("not a list");
    };
    assert_eq!(shapes, vec![Some(1), Some(2)]);
    assert_eq!(filters[1].layer, 12);

    let mut w = W::new();
    w.i32(4).bytes(&[0; 12]).f32(1.0).u32(3);
    w.vec3([0.0; 3]).f32(1.0).u8(1).bytes(&[1, 2, 3]);
    assert_eq!(
        shape("bhkMoppBvTreeShape", w.take()),
        HavokShape::MoppBvTree {
            shape: Some(4),
            scale: 1.0
        }
    );
}

#[test]
fn compressed_mesh_shape_and_data() {
    let mut w = W::new();
    w.i32(0)
        .u32(0)
        .f32(0.005)
        .f32(-71.0)
        .f32s(&[1.0, 1.0, 1.0, 0.0]);
    w.f32(0.005).f32s(&[1.0, 1.0, 1.0, 0.0]).i32(2);
    assert!(matches!(
        shape("bhkCompressedMeshShape", w.take()),
        HavokShape::CompressedMesh { data: Some(2), .. }
    ));

    let nif = single("bhkCompressedMeshShapeData", cms_data());
    let d = nif.get::<CompressedMeshData>(0).unwrap();
    assert_eq!(d.chunks.len(), 1);
    assert_eq!(d.chunk_materials[0].filter.layer, 1);
    let (verts, tris) = d.triangles();
    // Chunk: 4 vertices; a strip of 4 (2 triangles) plus one listed
    // triangle; then one big triangle.
    assert_eq!(verts.len(), 4 + 3);
    assert_eq!(tris, vec![[0, 1, 2], [2, 1, 3], [0, 2, 3], [4, 5, 6]]);
    // Chunk translation (1, 0, 0) + (1000, 0, 0) * 0.001, then the chunk
    // transform moves it up by 2.
    let v = verts[1];
    assert!(
        (v[0] - 2.0).abs() < 1e-5 && (v[2] - 2.0).abs() < 1e-5,
        "{v:?}"
    );
    assert_eq!(verts[4], [10.0, 0.0, 0.0]);
}

#[test]
fn compressed_mesh_triangles_group_by_material() {
    let nif = single("bhkCompressedMeshShapeData", cms_data());
    let mut d = nif.get::<CompressedMeshData>(0).unwrap().clone();
    // One material shared by the chunk and the big triangle: one group
    // with the same geometry as `triangles`.
    let groups = d.triangles_by_material();
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].material, Some(0));
    assert_eq!(groups[0].triangles.len(), 4);
    assert_eq!(groups[0].vertices.len(), 7);

    // A second material (another layer) for the big triangle.
    d.chunk_materials.push(CmsMaterial {
        material: 0,
        filter: HavokFilter {
            layer: 12,
            flags: 0,
            group: 0,
        },
    });
    d.big_tris[0].material = 1;
    let groups = d.triangles_by_material();
    assert_eq!(groups.len(), 2);
    let by = |m| groups.iter().find(|g| g.material == m).unwrap();
    assert_eq!(by(Some(0)).triangles.len(), 3);
    assert_eq!(by(Some(1)).triangles.len(), 1);
    assert_eq!(by(Some(1)).vertices.len(), 3);
    assert_eq!(by(Some(1)).triangles[0], [0, 1, 2]);

    // An index past the table has no material.
    d.big_tris[0].material = 9;
    let groups = d.triangles_by_material();
    assert!(groups.iter().any(|g| g.material.is_none()));
}

/// Synthetic `bhkCompressedMeshShapeData`: one chunk, one big triangle.
fn cms_data() -> Vec<u8> {
    let mut w = W::new();
    w.u32(17).u32(18).u32(0x3ffff).u32(0x1ffff).f32(0.001);
    w.f32s(&[0.0; 4]).f32s(&[1.0; 4]).u8(0).u8(1);
    w.u32(0).u32(0).u32(0);
    w.u32(1).u32(0x1234).u8(1).u8(0).u16(0); // chunk material
    w.u32(0); // named materials
    w.u32(1)
        .f32s(&[0.0, 0.0, 2.0, 0.0])
        .f32s(&[0.0, 0.0, 0.0, 1.0]);
    w.u32(3)
        .f32s(&[10.0, 0.0, 0.0, 0.0])
        .f32s(&[0.0, 10.0, 0.0, 0.0])
        .f32s(&[0.0, 0.0, 10.0, 0.0]);
    w.u32(1).u16(0).u16(1).u16(2).u32(0).u16(0); // big tri
    w.u32(1); // chunks
    w.f32s(&[1.0, 0.0, 0.0, 0.0]).u32(0).u16(0xffff).u16(0);
    let verts: [u16; 12] = [0, 0, 0, 1000, 0, 0, 0, 1000, 0, 1000, 1000, 0];
    w.u32(12);
    for v in verts {
        w.u16(v);
    }
    let idx: [u16; 7] = [0, 1, 2, 3, 0, 2, 3];
    w.u32(7);
    for i in idx {
        w.u16(i);
    }
    w.u32(1).u16(4); // one strip of 4
    w.u32(0); // welding
    w.u32(0); // convex pieces
    w.take()
}

#[test]
fn ni_tri_strips_shape_and_phantom() {
    let mut w = W::new();
    w.u32(1)
        .f32(0.1)
        .bytes(&[0; 20])
        .u32(1)
        .f32s(&[1.0, 1.0, 1.0, 0.0]);
    w.refs(&[3]).u32(1).u8(1).u8(0).u16(0);
    assert!(matches!(
        shape("bhkNiTriStripsShape", w.take()),
        HavokShape::NiTriStrips { ref strips, .. } if strips == &[Some(3)]
    ));

    let mut w = W::new();
    world_object(&mut w, 1, 12);
    w.bytes(&[0; 8]).f32s(&[0.0; 16]);
    let nif = single("bhkSimpleShapePhantom", w.take());
    let p = nif.get::<ShapePhantom>(0).unwrap();
    assert_eq!(p.shape, Some(1));
    assert_eq!(
        p.filter,
        HavokFilter {
            layer: 12,
            flags: 0,
            group: 0
        }
    );
}

#[test]
fn older_streams_keep_havok_blocks_raw() {
    let mut b = NifBuilder::new();
    b.bs_version = 83;
    b.block("bhkSphereShape", vec![0; 8]);
    let nif = Nif::parse(&b.build()).unwrap();
    assert!(matches!(nif.block(0), Some(Block::Havok { .. })));
}

#[test]
fn only_stream_100_havok_layouts_are_decoded() {
    // Only stream 100 (Skyrim SE) is known to use this layout; others stay
    // raw instead of being misread.
    for stream in [101, 102] {
        let mut b = NifBuilder::new();
        b.bs_version = stream;
        b.block("bhkSphereShape", vec![0; 8]);
        let nif = Nif::parse(&b.build()).unwrap();
        assert!(
            matches!(nif.block(0), Some(Block::Havok { .. })),
            "stream {stream}"
        );
    }
}

#[test]
fn only_bit_six_of_the_filter_flags_means_no_collision() {
    // nif.xml's CollisionFilterFlags: 0x40 no collision, 0x80 linked group,
    // 0x20 MOPP scaled, the low five bits a part number.
    let f = |flags| HavokFilter {
        layer: 4,
        flags,
        group: 0,
    };
    assert!(f(0x40).no_collision());
    assert!(f(0x45).no_collision());
    assert!(!f(0x80).no_collision());
    assert!(!f(0x86).no_collision());
    assert!(!f(0x20).no_collision());
}

/// `bhkConstraintCInfo` of a constraint between blocks `a` and `b`.
fn constraint_cinfo(w: &mut W, a: i32, b: i32) {
    w.u32(2).i32(a).i32(b).u32(1);
}

fn hinge_frame(w: &mut W, pivot: [f32; 3]) {
    w.f32s(&[1.0, 0.0, 0.0, 0.0]);
    w.f32s(&[0.0, 1.0, 0.0, 0.0]);
    w.f32s(&[0.0, 0.0, 1.0, 0.0]);
    w.f32s(&pivot).f32(0.0);
}

fn constraint(type_name: &str, body: Vec<u8>) -> Constraint {
    single(type_name, body)
        .get::<Constraint>(0)
        .unwrap()
        .clone()
}

#[test]
fn ball_and_socket_and_stiff_spring_constraints() {
    let mut w = W::new();
    constraint_cinfo(&mut w, 3, 4);
    w.f32s(&[0.0, 0.0, 1.0, 0.0, 0.0, 0.0, -1.0, 0.0]);
    let c = constraint("bhkBallAndSocketConstraint", w.take());
    assert_eq!((c.entity_a, c.entity_b, c.priority), (Some(3), Some(4), 1));
    assert_eq!(
        c.kind,
        ConstraintKind::BallAndSocket {
            pivot_a: [0.0, 0.0, 1.0, 0.0],
            pivot_b: [0.0, 0.0, -1.0, 0.0]
        }
    );
    assert_eq!((c.strength, c.breakable), (None, None));

    let mut w = W::new();
    constraint_cinfo(&mut w, 1, -1);
    w.f32s(&[0.0; 8]).f32(0.75);
    let c = constraint("bhkStiffSpringConstraint", w.take());
    assert_eq!(c.entity_b, None);
    assert!(matches!(c.kind, ConstraintKind::StiffSpring { length, .. } if length == 0.75));
}

#[test]
fn limited_hinge_with_a_motor() {
    let mut w = W::new();
    constraint_cinfo(&mut w, 1, 2);
    hinge_frame(&mut w, [0.5, 0.0, 0.0]);
    hinge_frame(&mut w, [0.0, 0.0, 0.25]);
    w.f32s(&[-1.0, 1.5, 10.0]);
    // A position motor: 25 bytes.
    w.u8(1).f32s(&[0.0; 6]).u8(0);
    let c = constraint("bhkLimitedHingeConstraint", w.take());
    let ConstraintKind::LimitedHinge {
        a,
        b,
        min_angle,
        max_angle,
        max_friction,
        motor,
    } = c.kind
    else {
        panic!("{:?}", c.kind);
    };
    assert_eq!(a.pivot, [0.5, 0.0, 0.0, 0.0]);
    assert_eq!(b.pivot, [0.0, 0.0, 0.25, 0.0]);
    assert_eq!(a.axis, [1.0, 0.0, 0.0, 0.0]);
    assert_eq!(
        (min_angle, max_angle, max_friction, motor),
        (-1.0, 1.5, 10.0, 1)
    );
}

#[test]
fn ragdoll_constraint() {
    let mut w = W::new();
    constraint_cinfo(&mut w, 1, 2);
    w.f32s(&[0.0; 32]);
    w.f32s(&[0.5, -0.2, 0.3, -0.4, 0.6, 2.0]);
    w.u8(0);
    let c = constraint("bhkRagdollConstraint", w.take());
    assert!(matches!(
        c.kind,
        ConstraintKind::Ragdoll { cone_max_angle, twist_max_angle, max_friction, motor: 0, .. }
            if cone_max_angle == 0.5 && twist_max_angle == 0.6 && max_friction == 2.0
    ));
}

#[test]
fn malleable_and_breakable_wrap_another_constraint() {
    // Malleable: type, its own cinfo, a plain hinge, strength.
    let mut w = W::new();
    constraint_cinfo(&mut w, 1, 2);
    w.u32(1);
    constraint_cinfo(&mut w, 1, 2);
    hinge_frame(&mut w, [0.0; 3]);
    hinge_frame(&mut w, [0.0; 3]);
    w.f32(0.5);
    let c = constraint("bhkMalleableConstraint", w.take());
    assert!(matches!(c.kind, ConstraintKind::Hinge { .. }));
    assert_eq!(c.strength, Some(0.5));

    // Breakable around a malleable ball and socket.
    let mut w = W::new();
    constraint_cinfo(&mut w, 5, 6);
    w.u32(13);
    constraint_cinfo(&mut w, 5, 6);
    w.u32(0);
    constraint_cinfo(&mut w, 5, 6);
    w.f32s(&[0.0; 8]).f32(0.25);
    w.f32(40.0).u8(1);
    let c = constraint("bhkBreakableConstraint", w.take());
    assert!(matches!(c.kind, ConstraintKind::BallAndSocket { .. }));
    assert_eq!(c.strength, Some(0.25));
    assert_eq!(
        c.breakable,
        Some(Breakable {
            threshold: 40.0,
            remove_when_broken: true
        })
    );
    assert_eq!((c.entity_a, c.entity_b), (Some(5), Some(6)));
}

#[test]
fn ball_socket_chain() {
    let mut w = W::new();
    w.u32(4); // two pairs
    w.f32s(&[0.0; 16]);
    w.f32s(&[1.0, 0.6, 1e-8, 0.1]);
    w.refs(&[1, 2, 3]);
    constraint_cinfo(&mut w, 1, 2);
    let c = constraint("bhkBallSocketConstraintChain", w.take());
    let ConstraintKind::Chain {
        entities, pivots, ..
    } = &c.kind
    else {
        panic!("{:?}", c.kind);
    };
    assert_eq!(entities, &[Some(1), Some(2), Some(3)]);
    assert_eq!(pivots.len(), 2);
}

#[test]
fn an_unknown_wrapped_constraint_type_is_an_error() {
    let mut w = W::new();
    constraint_cinfo(&mut w, 1, 2);
    w.u32(42);
    constraint_cinfo(&mut w, 1, 2);
    w.f32(1.0).u8(0);
    let mut b = NifBuilder::new();
    b.block("bhkBreakableConstraint", w.take());
    let nif = Nif::parse(&b.build()).unwrap();
    assert!(!nif.warnings().is_empty());
}
