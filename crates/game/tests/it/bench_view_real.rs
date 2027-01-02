//! The view at a crafting bench is the actor's own camera bone (point 21
//! of the playtest, issue #525).
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it bench_view_real:: -- --ignored --nocapture
//! ```

use glam::Vec3;
use sky_game::player_body::PLAYER_KEY;
use sky_game::session::{Input, Pointer};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{Place, start};

/// Alvor's sharpening wheel and forge, in Riverwood.
const WHEEL: GlobalFormId = GlobalFormId(0x0001_C785);
const FORGE: GlobalFormId = GlobalFormId(0x000D_6987);
/// The lever of Riverwood's sawmill.
const SAWMILL: GlobalFormId = GlobalFormId(0x0007_1DFC);
/// The arcane enchanter in Dragonsreach.
const ENCHANTER: GlobalFormId = GlobalFormId(0x000C_6E44);

/// Where each bench has the camera, from the root of the body (+Y ahead,
/// +X right), and how far left and down it looks (degrees): the
/// `Camera3rd [Cam3]` track of the state's clips.
const WHEEL_VIEW: (Vec3, f32, f32) = (Vec3::new(72.0, -9.9, 103.5), 45.7, 10.3);
const FORGE_VIEW: (Vec3, f32, f32) = (Vec3::new(132.4, 172.5, 112.1), 147.6, 13.8);

fn riverwood() -> Option<Headless> {
    start(
        Place::Spot("Tamriel", Vec3::new(20500.0, -45066.0, 60.0)),
        |_| {},
    )
}

/// Takes `furniture` and waits for the enter clip to be over.
fn sit(r: &mut Headless, furniture: GlobalFormId) {
    r.session.sit(furniture);
    r.until("the seat", 120, |s, _| {
        let me = GlobalFormId(0x14);
        s.ai().is_some_and(|a| {
            (0..4).any(|marker| {
                let seat = sky_ai::furniture::Seat { furniture, marker };
                a.driver.ai.furniture.user(seat) == Some(me)
            })
        })
    });
    r.wait(400);
}

/// The frame's view in the space of the body drawn: place, degrees left
/// and degrees down.
fn view(r: &mut Headless) -> (Vec3, f32, f32) {
    let frame = r.step(&Input::default());
    let (body, _) = r.scene.motions.get(PLAYER_KEY).expect("the body");
    let back = body.inverse();
    let ahead = back.transform_vector3(frame.camera.forward()).normalize();
    (
        // The track is in the unscaled skeleton's units.
        back.transform_point3(frame.camera.position),
        (-ahead.x).atan2(ahead.y).to_degrees(),
        (-ahead.z).asin().to_degrees(),
    )
}

fn assert_view(r: &mut Headless, what: &str, (at, left, down): (Vec3, f32, f32)) {
    let (p, l, d) = view(r);
    eprintln!("{what}: {p} left {l:.1} down {d:.1}");
    assert!(p.distance(at) < 1.5, "{what}: {p}, not {at}");
    assert!((l - left).abs() < 1.0, "{what}: left {l}, not {left}");
    assert!((d - down).abs() < 1.0, "{what}: down {d}, not {down}");
}

fn mouse(dx: f32, dy: f32) -> Input {
    Input {
        pointer: vec![Pointer::Motion { dx, dy }],
        ..Input::default()
    }
}

/// Gets up and waits until the player is off the furniture.
fn get_up(r: &mut Headless) {
    r.step(&Input::press(KeyCode::KeyW));
    r.step(&Input::release(KeyCode::KeyW));
    r.wait(400);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_wheel_is_seen_from_the_camera_bone_and_the_mouse_is_still() {
    let Some(mut r) = riverwood() else { return };
    r.wait(120);
    // First person, looking somewhere of its own.
    r.step(&mouse(40.0, 10.0));
    let looked = (r.session.camera().yaw, r.session.camera().pitch);
    sit(&mut r, WHEEL);
    assert_view(&mut r, "wheel", WHEEL_VIEW);
    let before = r.step(&Input::default()).camera;
    let after = r.step(&mouse(300.0, 120.0)).camera;
    assert!(after.position.distance(before.position) < 0.5, "turned");
    // The idle breathes: a hundredth of a degree a frame.
    assert!((after.yaw - before.yaw).abs() < 0.002, "turned");
    assert!((after.pitch - before.pitch).abs() < 0.002, "tilted");
    // Neither the view key nor the wheel changes what comes after.
    r.tap(KeyCode::KeyF);
    r.step(&Input {
        pointer: vec![Pointer::Wheel { notches: -3.0 }],
        ..Input::default()
    });
    // Still up to the end of the exit clip.
    r.step(&Input::press(KeyCode::KeyW));
    r.step(&Input::release(KeyCode::KeyW));
    r.wait(30);
    let (at, left, _) = view(&mut r);
    assert!(at.distance(WHEEL_VIEW.0) < 3.0, "getting up: {at}");
    assert!((left - WHEEL_VIEW.1).abs() < 1.0, "getting up: {left}");
    get_up(&mut r);
    // Up: first person again, the eye's own view, which the mouse turns.
    let now = r.step(&Input::default()).camera;
    assert_eq!((now.yaw, now.pitch), looked);
    assert!(now.position.distance(r.session.camera().position) < 8.0);
    let turned = r.step(&mouse(100.0, 0.0)).camera;
    assert!(turned.yaw != now.yaw, "the mouse is dead");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_forge_is_seen_from_beyond_the_fire() {
    let Some(mut r) = riverwood() else { return };
    r.wait(120);
    sit(&mut r, FORGE);
    assert_view(&mut r, "forge", FORGE_VIEW);
}

/// The mill's clip ends by itself with the player still on the lever: the
/// graph stands then, where the camera bone is behind the head.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_sawmills_view_ends_with_its_clip() {
    let Some(mut r) = start(
        Place::Spot("Tamriel", Vec3::new(19277.0, -44313.0, 101.0)),
        |_| {},
    ) else {
        return;
    };
    r.wait(120);
    sit(&mut r, SAWMILL);
    let before = r.step(&Input::default()).camera.yaw;
    let after = r.step(&mouse(200.0, 0.0)).camera.yaw;
    assert!((after - before).abs() < 0.002, "the bone's view is turned");
    // The clip is 13 seconds long, the seat's wait 400 frames of it.
    r.wait(500);
    let before = r.step(&Input::default()).camera;
    let after = r.step(&mouse(200.0, 0.0)).camera;
    assert!((after.yaw - before.yaw).abs() > 0.01, "the mouse is dead");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_enchanter_is_seen_from_the_camera_bone_and_a_load_gives_the_view_back() {
    let Some(mut r) = start(Place::Cell("WhiterunDragonsreach"), |_| {}) else {
        return;
    };
    r.wait(120);
    // Beside the bench: its cell's furniture is read.
    let rt = r.session.runtime_mut().expect("runtime");
    let at = Vec3::from(rt.placement(ENCHANTER).expect("placed").position);
    let object = |id| ObjRef::new(sky_runtime::form_handle(id), "ObjectReference");
    let mut args = vec![Value::Object(object(ENCHANTER))];
    args.extend([120.0, 0.0, 10.0].map(Value::Float));
    args.push(Value::Bool(false));
    let me = object(rt.player());
    rt.vm_mut().call_method(me, "MoveTo", args);
    r.wait(240);
    assert!(r.feet().distance(at) < 400.0, "at {}", r.feet());
    r.quicksave();
    sit(&mut r, ENCHANTER);
    assert_view(&mut r, "enchanter", WHEEL_VIEW);
    // Loading over the seated player: standing, seen from its eye.
    r.quickload();
    r.wait(30);
    let now = r.step(&Input::default()).camera;
    assert!(
        now.position.distance(r.session.camera().position) < 8.0,
        "{} {}",
        now.position,
        r.session.camera().position
    );
    let turned = r.step(&mouse(100.0, 0.0)).camera;
    assert!(turned.yaw != now.yaw, "the mouse is dead");
}
