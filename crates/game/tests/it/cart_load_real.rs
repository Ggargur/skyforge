//! A save made on the opening's cart: loaded into a new session and over the
//! running game, the ride goes on to Helgen with the player on the cart
//! (#642). The player's cart stands in the cell of its record only at the
//! start of the road; a save farther on has it in a cell that does not list
//! it.

use glam::Vec3;
use sky_game::session::Input;
use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::opening_unbroken_real::{done, new_game, run_to, save_as, step};
use crate::view_real::session_in;

/// `MQ101Cart2Ref`, the cart the player rides.
const CART: GlobalFormId = GlobalFormId(0x000B_B970);
/// Where the player's cart stops, inside Helgen's gate (a run's).
const STOP: Vec3 = Vec3::new(14534.0, -81163.0, 8214.0);

/// Presses F9 in `r` over the save `name` of `from`, whose saves both read.
fn load(r: &mut Headless, from: &std::path::Path, name: &str) {
    std::fs::copy(from.join(name), from.join("quicksave.skysave")).expect("copied");
    step(r, &Input::press(KeyCode::F9));
}

/// Runs on until the cart is at its stop with the player on it.
fn ride_in(r: &mut Headless, what: &str) {
    let mut frames = 0;
    let there = |r: &Headless| {
        let rt = r.session.runtime().expect("scripts");
        let at = rt.position(CART).map(Vec3::from).expect("placed");
        done(&r.session, 41) && at.distance(STOP) < 200.0
    };
    while !there(r) {
        let rt = r.session.runtime().expect("scripts");
        assert!(
            frames < 4000,
            "{what}: the cart stands at {:?}",
            rt.position(CART)
        );
        step(r, &Input::default());
        frames += 1;
    }
    let rt = r.session.runtime().expect("scripts");
    let me = rt.player();
    assert_eq!(rt.vehicle_of(me), Some(CART), "{what}");
    assert!(r.session.cart_pose(CART).is_some(), "{what}: not drawn");
    let at = Vec3::from(rt.position(me).expect("placed"));
    assert!(at.distance(STOP) < 200.0, "{what}: the player is at {at}");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_save_on_the_cart_rides_on_to_the_gate() {
    let Some(mut r) = new_game() else {
        return;
    };
    // Just after the start, past the cell the cart is placed in, among the
    // bends and at the gate.
    let places = [15, 20, 35, 40];
    for stage in places {
        run_to(&mut r, stage);
        // At the start the cart is not yet under way.
        for _ in 0..30 {
            step(&mut r, &Input::default());
        }
        save_as(&mut r, &format!("s{stage}"));
    }
    for stage in places {
        let what = format!("s{stage} in a new session");
        let mut fresh = session_in(&r);
        fresh.until("the data", 120, |s, _| s.runtime().is_some());
        load(&mut fresh, r.dir.path(), &format!("s{stage}"));
        fresh.until(&what, 120, |s, _| {
            let me = s.runtime().map(|rt| rt.player());
            !s.world_paused() && me.is_some_and(|me| s.ride_pose(me).is_some())
        });
        ride_in(&mut fresh, &what);
    }
    // Over the running game, which has gone on to the gate.
    ride_in(&mut r, "the unbroken ride");
    for stage in [20, 35] {
        let what = format!("s{stage} over the running game");
        let dir = r.dir.path().to_path_buf();
        load(&mut r, &dir, &format!("s{stage}"));
        let mut frames = 0;
        while done(&r.session, 41) || r.session.world_paused() {
            assert!(frames < 6000, "{what}: no load");
            step(&mut r, &Input::default());
            frames += 1;
        }
        ride_in(&mut r, &what);
    }
}
