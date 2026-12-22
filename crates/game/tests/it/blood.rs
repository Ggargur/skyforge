//! Blood lies only on what is drawn (#345): the ground and wall decals of
//! a blow go where the drawn triangles are, never on collision alone or
//! on clutter that can be pushed away.

use std::sync::Arc;
use std::time::Duration;

use glam::{Mat4, Vec3};
use sky_game::hit_effects::blood_surfaces;
use sky_game::sink::RecordingScene;
use sky_physics::testutil::{NifWriter, rigid_body};
use sky_physics::{CollisionWorld, LayerMask, ModelSource};
use sky_render::PickMesh;

/// A static box of 2 m (game units: about 140).
fn box_model() -> Vec<u8> {
    let mut w = NifWriter::new();
    w.node(&[], 1, [0.0; 3], 1.0);
    w.collision_object(0, 2);
    w.block("bhkRigidBody", rigid_body(3, 1, [0.0; 3], 0.0, 7));
    w.box_shape([1.0, 1.0, 1.0], 0.0);
    w.bytes()
}

/// A level square at height `z`, `half` out from the origin.
fn square(half: f32, z: f32) -> PickMesh {
    let at = |x: f32, y: f32| Vec3::new(x, y, z);
    PickMesh::from_triangles(
        vec![
            at(-half, -half),
            at(half, -half),
            at(half, half),
            at(-half, half),
        ],
        vec![[0, 1, 2], [0, 2, 3]],
    )
}

/// The box placed so that its collision's top is at z = 0.
fn world() -> CollisionWorld {
    let source: ModelSource = Arc::new(|_: &str| Ok(box_model()));
    let mut w = CollisionWorld::new(source, 1, LayerMask::CHARACTER_DEFAULT);
    w.add_reference(
        1,
        "meshes/floor.nif",
        Mat4::from_translation(Vec3::new(0.0, 0.0, -sky_physics::HAVOK_SCALE)),
    );
    assert!(w.settle(Duration::from_secs(10)));
    w
}

/// Blood from a wound 90 over the floor, spraying toward `-X`.
fn surfaces(drawn: Option<PickMesh>) -> Vec<(Vec3, Vec3)> {
    let mut scene = RecordingScene::default();
    if let Some(m) = drawn {
        scene.picks.insert("meshes/floor.nif".into(), m);
    }
    blood_surfaces(Vec3::new(20.0, 0.0, 90.0), Vec3::X, &world(), &scene)
}

#[test]
fn blood_lies_on_the_drawn_floor_not_on_its_collision() {
    // Drawn a little under its collision (the box's place is the model's
    // origin): the decal goes where the triangles are.
    let got = surfaces(Some(square(200.0, 65.0)));
    let top = 65.0 - sky_physics::HAVOK_SCALE;
    assert_eq!(got.len(), 1, "{got:?}");
    let (point, normal) = got[0];
    assert!((point.z - top).abs() < 0.1, "{point} {top}");
    assert!((normal - Vec3::Z).length() < 1e-3, "{normal}");
}

#[test]
fn collision_with_nothing_drawn_there_takes_no_blood() {
    // A model whose triangles stop short of where the blood would land, or
    // are not known at all.
    assert_eq!(surfaces(Some(square(10.0, 70.0))), Vec::new());
    assert_eq!(surfaces(None), Vec::new());
}
