//! How a cart lies on a slope and how its parts turn.

use glam::{Affine3A, Vec2, Vec3};
use sky_physics::{CartRig, CartWheel};

fn rig() -> CartRig {
    let wheel = |node, x, y, radius| CartWheel {
        node,
        centre: Vec3::new(x, y, radius),
        radius,
    };
    CartRig {
        bar_node: 1,
        bar: Vec3::new(0.0, 0.0, 40.0),
        front: [wheel(2, -75.0, 0.0, 43.0), wheel(3, 75.0, 0.0, 43.0)],
        back: [wheel(4, -75.0, -215.0, 52.0), wheel(5, 75.0, -215.0, 52.0)],
        hitch_y: 280.0,
    }
}

#[test]
fn every_wheel_of_a_cart_rests_on_the_ground_uphill_and_down() {
    let rig = rig();
    let (front, back) = (Vec2::new(100.0, 215.0), Vec2::new(100.0, 0.0));
    // Up and down the road, and one side higher than the other.
    for (rise, lean) in [(40.0, 0.0), (-40.0, 0.0), (0.0, 10.0)] {
        let ground = [rise + lean, rise - lean, lean, -lean];
        let (position, rotation) = rig.placement(front, back, ground);
        for (w, z) in rig.front.iter().chain(&rig.back).zip(ground) {
            let low = position + rotation * w.centre - Vec3::Z * w.radius;
            assert!((low.z - z).abs() < 3.0, "{rise} {lean}: {low} over {z}");
        }
    }
}

#[test]
fn the_front_wheels_turn_with_the_pole_and_the_back_ones_do_not() {
    let rig = rig();
    // A quarter turn to the right takes the left front wheel ahead.
    let left = rig.part(2, std::f32::consts::FRAC_PI_2, [0.0; 2]);
    let at = left.transform_point3(rig.front[0].centre);
    assert!(at.distance(Vec3::new(0.0, 75.0, 43.0)) < 0.1, "{at}");
    let back = rig.part(4, 1.0, [0.0; 2]);
    let centre = rig.back[0].centre;
    assert!(back.transform_point3(centre).distance(centre) < 0.1);
    // The chassis is the model itself.
    assert_eq!(rig.part(0, 1.0, [1.0, 2.0]), Affine3A::IDENTITY);
}
