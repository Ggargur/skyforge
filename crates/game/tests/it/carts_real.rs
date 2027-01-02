//! The opening's cart on the game's own mesh: its rig, its collision
//! driven over a floor and the character it is driven into.

use std::sync::Arc;
use std::time::Duration;

use glam::{Mat4, Vec2, Vec3};
use sky_game::physics::vfs_source;
use sky_physics::CollisionWorld;

const CART: &str = "meshes/furniture/prisonercarriage/prisonercarriage01.nif";

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_prisoner_cart_is_driven_on_its_wheels_and_pushes_a_character_aside() {
    let Some(data) = std::env::var_os("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let data = std::path::PathBuf::from(data);
    let vfs = sky_vfs::Vfs::builder()
        .archive(data.join("Skyrim - Meshes0.bsa"))
        .archive(data.join("Skyrim - Meshes1.bsa"))
        .build()
        .expect("meshes");
    let mut w = CollisionWorld::with_layers(vfs_source(Arc::new(vfs)), 2, Default::default());
    // A floor whose top is at z = 0.
    w.insert_box(Vec3::new(0.0, 0.0, -10.0), Vec3::new(4000.0, 4000.0, 10.0));
    w.add_reference(7, CART, Mat4::IDENTITY);
    assert!(w.settle(Duration::from_secs(60)));
    w.step();
    let rig = w.cart_rig(7).expect("a cart");
    eprintln!("{rig:?}");
    assert!((rig.pole() - 278.0).abs() < 3.0, "{}", rig.pole());
    assert!((rig.wheelbase() - 214.8).abs() < 1.0, "{}", rig.wheelbase());
    assert!((rig.back[0].radius - 52.0).abs() < 2.0);
    assert!(
        (rig.front[0].radius - 43.5).abs() < 2.0,
        "{:?}",
        rig.front[0]
    );

    let (front, back) = (
        Vec2::new(0.0, 1000.0),
        Vec2::new(0.0, 1000.0 - rig.wheelbase()),
    );
    // The cart's own collision is not the ground under it.
    let ground = rig.wheel_points(front, back).map(|p| {
        w.still_ground_below(p.extend(200.0), 1000.0)
            .expect("floor")
    });
    assert!(ground.iter().all(|z| z.abs() < 0.1), "{ground:?}");
    let (position, rotation) = rig.placement(front, back, ground);
    assert!(w.drive_cart(7, position, rotation, 0.0, [1.0, 2.0]));
    w.step();
    let again = w.still_ground_below(back.extend(400.0), 1000.0);
    assert!(again.is_some_and(|z| z.abs() < 0.1), "{again:?}");
    // The wheels rest on the floor.
    for wheel in rig.front.iter().chain(&rig.back) {
        let low = position.z + (rotation * wheel.centre).z - wheel.radius;
        assert!(low.abs() < 2.0, "{low}");
    }
    // Drawn part by part where it was driven.
    let poses = w.take_pose_updates(1.0);
    let chassis = poses.iter().find(|p| p.draw == 7).expect("chassis");
    assert!(chassis.position.distance(position) < 0.5, "{chassis:?}");
    assert!(poses.len() >= 6, "{}", poses.len());

    // A character at the cart's side is pushed out of it, level and not far.
    let side = Vec3::new(
        rig.back[1].centre.x + 10.0,
        position.y + rig.back[1].centre.y,
        0.0,
    );
    let push = w.overlap(7, side, 22.0, 128.0);
    assert!(
        push.x > 0.0 && push.z == 0.0 && push.length() < 60.0,
        "{push}"
    );
    assert_eq!(
        w.overlap(7, Vec3::new(500.0, 500.0, 0.0), 22.0, 128.0),
        Vec3::ZERO
    );
}
