//! The view from the opening's cart on the real data: the seat turns with
//! the cart, so `SetSittingRotation`'s degrees and `SittingAngleLimit` are
//! about the way the seated player faces now, through the road's bends and
//! a save and load on the way.

use std::path::Path;

use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::exterior::open_worldspace;
use sky_game::session::{Input, Pointer, Session, SessionConfig};
use sky_game::sink::{NoRender, RecordingScene};
use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{Place, start};
use crate::opening_unbroken_real::{done, new_game, run_to, save_as, step};

/// Degrees from `b` to `a`, the short way.
fn apart(a: f32, b: f32) -> f32 {
    let d = (a - b).to_radians();
    d.sin().atan2(d.cos()).to_degrees()
}

/// The cart's heading, the seat's and the view's, in degrees.
fn headings(r: &Headless) -> (f32, f32, f32) {
    let rt = r.session.runtime().expect("scripts");
    let pose = r.session.ride_pose(rt.player()).expect("riding");
    let ahead = pose.transform_vector3(glam::Vec3::Y);
    (
        ahead.y.atan2(ahead.x).to_degrees(),
        rt.seat_heading().expect("a seat").to_degrees(),
        r.session.camera().yaw.to_degrees(),
    )
}

/// The seat stays where it is on the cart, and the view where
/// `SetSittingRotation(-55)` put it: 55 degrees to the left of the face.
fn holds(r: &Headless, on_cart: f32) {
    let (cart, seat, view) = headings(r);
    let off = apart(seat, cart);
    // The face sways a few degrees with the cart idle.
    assert!(apart(off, on_cart).abs() < 8.0, "seat {off} from the cart");
    let turned = apart(view, seat);
    assert!((turned - 55.0).abs() < 1.0, "view {turned} from the seat");
}

/// A session over `r`'s saves that started no game of its own.
pub(crate) fn session_in(r: &Headless) -> Headless {
    let data = std::env::var("SKYRIM_DATA").expect("checked");
    let setup = open_worldspace(Path::new(&data), None, None, "Tamriel", (0, 0)).expect("Tamriel");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = r.dir.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(|_| FakeAudio::default()));
    config.ui.on = false;
    config.lod = false;
    Headless {
        session: Session::exterior(setup, config),
        scene: RecordingScene::default(),
        dir: tempfile::tempdir().expect("temp dir"),
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_seat_turns_with_the_cart_and_the_view_keeps_its_turn() {
    let Some(mut r) = new_game() else {
        return;
    };
    run_to(&mut r, 15);
    for _ in 0..30 {
        step(&mut r, &Input::default());
    }
    let (cart, seat, _) = headings(&r);
    // The passenger sits facing across the cart.
    let on_cart = apart(seat, cart);
    assert!((on_cart + 95.0).abs() < 10.0, "{on_cart}");
    holds(&r, on_cart);
    let (mut frames, mut least, mut most) = (0, cart, cart);
    while !done(&r.session, 20) {
        assert!(frames < 6000, "no stage 20");
        step(&mut r, &Input::default());
        holds(&r, on_cart);
        frames += 1;
    }
    save_as(&mut r, "cart");
    let saved = headings(&r);
    // Through the bends: the road turns the cart more than the 150 degrees
    // the look is held to.
    while !done(&r.session, 35) {
        assert!(frames < 12_000, "no stage 35");
        step(&mut r, &Input::default());
        holds(&r, on_cart);
        let turn = apart(headings(&r).0, cart);
        (least, most) = (least.min(cart + turn), most.max(cart + turn));
        frames += 1;
    }
    assert!(most - least > 90.0, "the road did not bend: {least} {most}");

    std::fs::copy(r.dir.path().join("cart"), r.save_path()).expect("copied");
    step(&mut r, &Input::press(KeyCode::F9));
    let mut frames = 0;
    while done(&r.session, 35) || r.session.world_paused() {
        assert!(frames < 6000, "the save did not load");
        step(&mut r, &Input::default());
        frames += 1;
    }
    // While the cart idle comes back the view may wait, but it must end
    // where it was on the cart.
    for _ in 0..150 {
        step(&mut r, &Input::default());
    }
    holds(&r, on_cart);
    let (cart, _, view) = headings(&r);
    let kept = apart(view - cart, saved.2 - saved.0);
    assert!(kept.abs() < 8.0, "the load turned the view {kept}");

    // Into a session that never played the cart idles: the view comes
    // back where it was on the cart, and turns with it.
    let mut fresh = session_in(&r);
    fresh.until("the data", 120, |s, _| s.runtime().is_some());
    fresh.step(&Input::press(KeyCode::F9));
    fresh.until("the save in a fresh session", 120, |s, _| {
        let me = s.runtime().map(|rt| rt.player());
        !s.world_paused() && me.is_some_and(|me| s.ride_pose(me).is_some())
    });
    let before = headings(&fresh);
    // The graphs are new: the riders play their cart idles again, the
    // player's seat at seated height.
    for _ in 0..30 {
        step(&mut fresh, &Input::default());
    }
    let rt = fresh.session.runtime().expect("scripts");
    let riders: Vec<_> = rt.riders().into_iter().map(|(r, _)| r).collect();
    assert_eq!(riders.len(), 10);
    for rider in riders {
        let playing = fresh.session.playing(rider);
        let cart = |c: &String| c.to_ascii_lowercase().contains("cart");
        assert!(playing.iter().any(cart), "{rider:?}: {playing:?}");
    }
    let kept = apart(before.2 - before.0, saved.2 - saved.0);
    assert!(kept.abs() < 8.0, "a fresh load turned the view {kept}");
    for _ in 0..300 {
        step(&mut fresh, &Input::default());
    }
    let after = headings(&fresh);
    let kept = apart(after.2 - after.0, saved.2 - saved.0);
    assert!(kept.abs() < 8.0, "the view left the cart by {kept}");

    // The look is held 150 degrees about the face.
    // To the right, 220 degrees from 55 left: 15 past the limit.
    let rate = r.session.controls().turn(1.0, 1.0).2;
    let drag = Input {
        pointer: vec![Pointer::Motion {
            dx: 220f32.to_radians() / rate,
            dy: 0.0,
        }],
        ..Input::default()
    };
    step(&mut r, &drag);
    let (_, seat, view) = headings(&r);
    let off = apart(view, seat).abs();
    assert!((off - 150.0).abs() < 1.0, "{off}");
}

/// The opening's block, by itself: taken in third person, seen from the first
/// person camera whatever the view key asks, and third person again once up.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_block_is_first_person_and_gives_the_view_back() {
    let spot = glam::Vec3::new(15584.0, -81423.0, 8210.0);
    let Some(mut r) = start(Place::Spot("Tamriel", spot), |_| {}) else {
        return;
    };
    // The frame's camera: how far from the eye, and its roll.
    let seen = |r: &mut Headless| {
        let shown = r
            .session
            .step(0.0, &Default::default(), &mut r.scene, &mut NoRender);
        let eye = r.session.camera().position;
        (shown.camera.position.distance(eye), shown.camera.roll)
    };
    r.tap(KeyCode::KeyF);
    r.wait(2);
    assert!(seen(&mut r).0 > 50.0, "not in third person");
    r.session.sit(GlobalFormId(0x000A_A7CC));
    r.until("the head on the block", 60, |s, _| {
        s.player_on_furniture().is_some() && s.camera().position.z > 0.0
    });
    r.wait(240);
    // Sat down by itself, with no headsman to push it: the first person
    // camera has not moved from the eye.
    let (far, _) = seen(&mut r);
    assert!(far < 40.0, "not from the first person camera: {far}");
    // The view key and the wheel do nothing under it.
    r.tap(KeyCode::KeyF);
    r.step(&Input {
        pointer: vec![Pointer::Wheel { notches: 3.0 }],
        ..Input::default()
    });
    r.wait(2);
    assert!(seen(&mut r).0 < 40.0, "the view key took it");
    r.hold(KeyCode::KeyW, 30);
    r.until("the player up", 60, |s, _| {
        s.player_on_furniture().is_none()
    });
    r.wait(30);
    let (far, roll) = seen(&mut r);
    assert!(far > 50.0 && roll == 0.0, "third person is not back: {far}");
}
