//! The human skeleton's weights, as the ragdoll takes them.

use std::sync::Arc;

use glam::{Mat4, Vec3};
use sky_game::physics::vfs_source;
use sky_game::setup::load_cell;
use sky_nif::Nif;
use sky_physics::{CollisionWorld, Motion, model_collision};

/// The trunk is several times heavier to turn than the capsules it is
/// drawn with, and damped little: the file says both.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_human_skeleton_gives_its_inertia_and_damping() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(std::path::PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let setup = load_cell(&data, None, None, "QASmoke").expect("cell");
    let path = "meshes/actors/character/character assets/skeleton.nif";
    let nif = Nif::parse(&setup.vfs.read(path).expect("skeleton")).expect("nif");
    let model = model_collision(&nif);
    let bodies: Vec<_> = model
        .parts
        .iter()
        .filter(|p| p.motion == Motion::Dynamic && p.rigid_body.is_some())
        .collect();
    assert_eq!(bodies.len(), 18);
    let mut heaviest_turn = 0.0f32;
    for p in &bodies {
        let i = p.inertia.expect("an authored inertia");
        // Turned into the model's axes, it is still a tensor: symmetric,
        // and each axis resists.
        assert!(i.abs_diff_eq(i.transpose(), 1e-4), "{i}");
        let moments = Vec3::new(i.x_axis.x, i.y_axis.y, i.z_axis.z);
        assert!(moments.min_element() > 0.0, "{i}");
        assert!(p.body.angular_damping <= 0.25, "{}", p.body.angular_damping);
        heaviest_turn = heaviest_turn.max(moments.max_element());
    }
    assert!((heaviest_turn - 0.253).abs() < 0.01, "{heaviest_turn}");
}

/// Long chains and many legs: with the solver's default iterations the
/// dragon, cow, mudcrab and sabrecat were still creeping after half a
/// minute, their joints never settling (the wolf, giant and mammoth rest
/// without the extra ones).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn dropped_skeletons_come_to_rest() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(std::path::PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let setup = load_cell(&data, None, None, "QASmoke").expect("cell");
    let restless: Vec<&str> = [
        ("wolf", 1.3),
        ("dragon", 0.0),
        ("cow", 0.0),
        ("mudcrab", 1.3),
        ("sabrecat", 0.0),
        ("giant", 1.3),
        ("mammoth", 1.3),
    ]
    .into_iter()
    .filter(|&(actor, turn)| {
        let path = format!("meshes/actors/{actor}/character assets/skeleton.nif");
        let source = vfs_source(Arc::clone(&setup.vfs));
        let mut w = CollisionWorld::with_layers(source, 2, Default::default());
        w.insert_box(Vec3::new(0.0, 0.0, -50.0), Vec3::new(3000.0, 3000.0, 50.0));
        let xf =
            Mat4::from_translation(Vec3::new(0.0, 0.0, 30.0)) * Mat4::from_rotation_x(turn * 0.2);
        let bodies = w.add_actor_ragdoll(1, &path, xf, &|_| None, Vec3::ZERO);
        assert!(bodies > 1, "{path}");
        w.push_ragdoll(1, Vec3::new(150.0 * turn, 100.0, 50.0));
        for _ in 0..30 * 60 {
            w.step();
        }
        !w.ragdoll_asleep(1)
    })
    .map(|(actor, _)| actor)
    .collect();
    assert!(restless.is_empty(), "never at rest: {restless:?}");
}
