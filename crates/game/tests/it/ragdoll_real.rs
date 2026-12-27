//! The human skeleton's weights, as the ragdoll takes them.

use glam::Vec3;
use sky_game::setup::load_cell;
use sky_nif::Nif;
use sky_physics::{Motion, model_collision};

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
