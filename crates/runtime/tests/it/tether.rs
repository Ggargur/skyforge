//! Carts tied to horses: the natives, how a cart trails its horse, and a
//! save.
use crate::common;

use common::*;

use sky_papyrus::{ObjRef, Value};
use sky_runtime::tether::{CartGeometry, JUMP, Trail};
use sky_runtime::{Runtime, form_handle};

const G: CartGeometry = CartGeometry {
    pole: 280.0,
    wheelbase: 215.0,
    front_radius: 43.0,
    back_radius: 52.0,
};

fn dist(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// The horse walks `path` in steps of `step` units, starting at its head.
fn walk(path: &[[f32; 2]], step: f32) -> Trail {
    let mut t = Trail::behind(path[0], 0.0, &G);
    for leg in path.windows(2) {
        let n = (dist(leg[0], leg[1]) / step).ceil() as u32;
        for i in 1..=n {
            let k = i as f32 / n as f32;
            let at = [0, 1].map(|j| leg[0][j] + (leg[1][j] - leg[0][j]) * k);
            t.advance(at, 0.0, &G);
        }
    }
    t
}

#[test]
fn a_cart_follows_straight_and_round_a_corner_at_its_lengths() {
    let t = walk(&[[0.0, 0.0], [0.0, 1000.0]], 6.0).drawn(&G);
    assert!(dist(t.front, [0.0, 720.0]) < 0.1, "{t:?}");
    assert!(dist(t.back, [0.0, 505.0]) < 0.1, "{t:?}");
    // The back wheels turned by the 1000 units gone.
    let turned = (1000.0 / G.back_radius).rem_euclid(std::f32::consts::TAU);
    assert!((t.spin[1] - turned).abs() < 0.05, "{t:?}");

    // East after north: the axles cut the corner and end up in line.
    let corner = [[0.0, 0.0], [0.0, 1000.0], [3000.0, 1000.0]];
    let mid = walk(&corner[..2], 6.0);
    let mut turning = mid;
    turning.advance([100.0, 1000.0], 0.0, &G);
    assert!(turning.drawn(&G).back[0] < turning.drawn(&G).front[0] + 0.1);
    let end = walk(&corner, 6.0).drawn(&G);
    assert!((dist(end.front, end.hitch) - G.pole).abs() < 0.1);
    assert!((dist(end.back, end.front) - G.wheelbase).abs() < 0.1);
    assert!((end.back[1] - 1000.0).abs() < 2.0, "{end:?}");
}

#[test]
fn the_same_path_gives_the_same_cart_whatever_the_frame_time() {
    let path = [[0.0, 0.0], [0.0, 400.0], [300.0, 700.0], [900.0, 700.0]];
    let (slow, fast) = (walk(&path, 37.0).drawn(&G), walk(&path, 1.3).drawn(&G));
    assert!(dist(slow.front, fast.front) < 0.5, "{slow:?} {fast:?}");
    assert!(dist(slow.back, fast.back) < 0.5, "{slow:?} {fast:?}");
}

#[test]
fn a_stopped_horse_leaves_the_cart_and_a_horse_moved_away_takes_it() {
    let mut t = walk(&[[0.0, 0.0], [0.0, 500.0]], 6.0);
    let still = t.drawn(&G);
    for _ in 0..100 {
        t.advance([0.0, 500.0], 0.0, &G);
    }
    assert_eq!(t.drawn(&G), still);
    // Far off, heading east: straight behind it at once.
    let far = [10_000.0 + JUMP, 0.0];
    t.advance(far, std::f32::consts::FRAC_PI_2, &G);
    assert!(dist(t.front, [far[0] - G.pole, 0.0]) < 0.1, "{t:?}");
    assert!(dist(t.back, [far[0] - G.pole - G.wheelbase, 0.0]) < 0.1);
}

#[test]
fn a_trail_a_save_may_hold_is_followed_to_its_end() {
    let t = Trail::behind([0.0, 0.0], 0.0, &G);
    // A whole step carried (3.9999998 and a little more round up to it) and
    // a horse that stands.
    let mut full = Trail { carry: 4.0, ..t };
    full.advance([0.0, 0.0], 0.0, &G);
    assert!(full.is_sound() && full.hitch == [0.0, 0.0], "{full:?}");
    // So far out that a step of 4 units changes no coordinate.
    let mut far = Trail::behind([9.0e8, 0.0], 0.0, &G);
    far.advance([9.0e8 + 128.0, 0.0], 0.0, &G);
    assert!(far.is_sound() && far.hitch[0] == 9.0e8 + 128.0, "{far:?}");
    // A horse that is nowhere leaves the cart.
    let mut lost = t;
    lost.advance([f32::NAN, 0.0], 0.0, &G);
    lost.advance([0.0, 0.0], f32::NAN, &G);
    assert_eq!(lost, t);
}

#[test]
fn a_cart_put_elsewhere_is_no_longer_where_its_trail_left_it() {
    let t = walk(&[[0.0, 0.0], [0.0, 500.0]], 6.0);
    let left = t.drawn(&G).front;
    assert!(!t.moved([left[0] + 3.0, left[1]], &G), "{left:?}");
    assert!(t.moved([left[0] + 200.0, left[1]], &G));
}

fn booted() -> Runtime {
    let (mut rt, _log) = common::social::runtime();
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt
}

#[test]
fn tether_to_horse_and_set_motion_type_tie_hold_and_are_saved() {
    let mut rt = booted();
    let (cart, horse) = (gid(common::social::PLAIN_DOOR), gid(common::social::GUARD));
    let call = |rt: &mut Runtime, name: &str, args: Vec<Value>| {
        let cart = ObjRef::new(form_handle(cart), "ObjectReference");
        let id = rt.vm_mut().call_method(cart, name, args);
        rt.run_ops(1_000_000);
        rt.vm_mut().take_result(id).expect("finished")
    };
    let pulled = Value::Object(ObjRef::new(form_handle(horse), "Actor"));
    call(&mut rt, "TetherToHorse", vec![pulled.clone()]);
    let tied = |rt: &Runtime| rt.tethers().first().map(|(c, t)| (*c, t.horse, t.held));
    assert_eq!(tied(&rt), Some((cart, horse, false)));
    // `Motion_Keyframed` holds it; `Motion_Dynamic` lets it follow.
    call(&mut rt, "SetMotionType", vec![Value::Int(4)]);
    assert_eq!(tied(&rt), Some((cart, horse, true)));

    rt.set_trail(cart, walk(&[[0.0, 0.0], [0.0, 90.0]], 6.0));
    let snap = rt.snapshot();
    let mut back = booted();
    back.restore(&snap);
    assert_eq!(back.tethers(), rt.tethers());
    // The save would be refused with this one.
    let nowhere = Trail::behind([f32::NAN, 0.0], 0.0, &G);
    back.set_trail(cart, nowhere);
    assert_eq!(back.tethers(), rt.tethers());

    call(&mut rt, "SetMotionType", vec![Value::Int(1)]);
    assert_eq!(tied(&rt), Some((cart, horse, false)));
    // A disabled cart is not moved, so its horse does not wait for the ground.
    assert!(rt.draws_cart(horse));
    rt.set_disabled(cart, true);
    assert!(!rt.draws_cart(horse));
    rt.set_disabled(cart, false);
    // Two carts cannot pull each other round.
    let guard = ObjRef::new(form_handle(horse), "ObjectReference");
    let door = Value::Object(ObjRef::new(form_handle(cart), "ObjectReference"));
    rt.vm_mut().call_method(guard, "TetherToHorse", vec![door]);
    rt.run_ops(1_000_000);
    assert_eq!(rt.tethers().len(), 1);
    // Tying it to nothing unties it.
    call(&mut rt, "TetherToHorse", vec![Value::None]);
    assert_eq!(rt.tethers(), []);
}
