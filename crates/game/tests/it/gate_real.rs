//! The guard at Whiterun's gate (issue #514), a temporary actor who
//! persists with Whiterun: he stands at the gate for a player who never
//! saw the city, and his lines open it.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it gate_real:: -- --ignored --nocapture --test-threads 1
//! ```

use glam::Vec3;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::form_handle;
use sky_game::adapt::EYE_HEIGHT;
use sky_game::travel::SpaceKey;
use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{Place, start};

const GUARD: GlobalFormId = GlobalFormId(0x000D_C9E4);
const PERSUADE: GlobalFormId = GlobalFormId(0x000D_1978);
const GATE: GlobalFormId = GlobalFormId(0x0001_B1F1);
/// The player's feet at the start: on the road, west of the gate.
const ROAD: Vec3 = Vec3::new(17500.0, -7000.0, -3500.0 - EYE_HEIGHT);
/// Where the guard meets those who come (`WhiterunGateGuard`).
const POST: Vec3 = Vec3::new(19138.0, -7147.0, -3584.0);

/// The guard stands at his post, alive and drawn, and the gate is locked
/// or not as `locked` says.
fn at_the_gate(r: &mut Headless, locked: bool) {
    r.until("the guard", 120, |s, _| {
        s.ai()
            .is_some_and(|ai| ai.pending() == 0 && ai.driver.ai.actor(GUARD).is_some())
    });
    let rt = r.session.runtime_mut().expect("runtime");
    let at = Vec3::from(rt.position(GUARD).expect("placed"));
    assert!(at.distance(POST) < 128.0, "{at}");
    assert!(!rt.is_dead(GUARD) && !rt.is_disabled(GUARD));
    assert_eq!(rt.lock_level_of(GATE).is_some(), locked);
    let ai = r.session.ai().expect("ai");
    let guards = (ai.driver.ai.actors().iter()).filter(|a| a.reference == GUARD);
    assert_eq!(guards.count(), 1);
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn the_guard_stands_at_the_gate_and_his_lines_open_it() {
    // A new game, the player on the road before the gate, the city never
    // loaded, with the game's menus.
    let road = Place::Spot("Tamriel", ROAD);
    let Some(mut r) = start(road, |c| c.ui.on = true) else {
        return;
    };
    let city = r
        .session
        .world()
        .worldspace_id("WhiterunWorld")
        .expect("city");
    // His package has him come up to whoever is on the road and talk
    // (`WhiterunGateGuardForcegreet`); the player leaves the talk, and he
    // goes back to his post.
    r.until_talked_to(GUARD);
    // His line is skipped, the talk left, and the goodbye skipped.
    r.wait(30);
    r.tap(KeyCode::Enter);
    r.wait(59);
    r.tap(KeyCode::Tab);
    r.wait(30);
    r.tap(KeyCode::Enter);
    r.wait(59);
    assert!(!r.session.menu_open(), "still talking");
    r.until("him back at his post", 90, |s, _| {
        s.runtime()
            .and_then(|rt| rt.position(GUARD))
            .is_some_and(|at| Vec3::from(at).distance(POST) < 128.0)
    });
    at_the_gate(&mut r, true);
    // Out of doors and free to fight, Survival Mode is offered a few
    // seconds in, and once taken it tells of hunger some time later.
    // Answered now: else a box comes up where a load starts its quest's
    // timer over, and takes the keys. The offer may have come while he
    // walked up, and been answered there.
    let mut told = false;
    for _ in 0..7200 {
        r.wait(1);
        if r.session.menu_open() {
            let mode = r.session.runtime().and_then(|rt| rt.survival_mode());
            told = mode.is_some_and(|m| m.hunger > 0.0);
            // A box that has only just come up has no buttons to press.
            r.wait(30);
            r.tap(KeyCode::Enter);
            r.wait(30);
            assert!(!r.session.menu_open(), "answered");
            if told {
                break;
            }
        }
    }
    assert!(told, "nothing told of hunger");
    // Saved and loaded at the gate: he is there again.
    r.quicksave();
    r.wait(30);
    r.quickload();
    at_the_gate(&mut r, true);

    assert!(r.session.talk_to(GUARD));
    // The greeting is skipped, and his first topic (Persuade) chosen.
    r.wait(30);
    r.tap(KeyCode::Enter);
    r.wait(119);
    let rt = r.session.runtime_mut().expect("runtime");
    let topics = rt.dialogue_topics(GUARD);
    assert_eq!(topics[0].topic, PERSUADE, "{topics:?}");
    assert!(r.session.menu_open(), "talking");
    r.tap(KeyCode::Enter);
    r.wait(29);
    // His answer, skipped too: the gate opens at its end.
    r.tap(KeyCode::Enter);
    r.wait(29);
    r.until("the gate unlocked", 60, |s, _| {
        s.runtime_mut()
            .expect("runtime")
            .lock_level_of(GATE)
            .is_none()
    });
    for _ in 0..20 {
        if !r.session.menu_open() {
            break;
        }
        r.tap(KeyCode::Tab);
        r.wait(59);
    }
    assert!(!r.session.menu_open(), "still talking");

    // Saved and loaded with it open: it stays so, and leads in.
    r.quicksave();
    r.wait(60);
    r.quickload();
    at_the_gate(&mut r, false);
    let door = Vec3::new(19312.0, -7424.0, -3470.0);
    // The quickload leaves the player beside the guard's post, where some
    // runs have him wedged and no key moves him: this walk starts a few
    // steps along the way.
    let rt = r.session.runtime_mut().expect("runtime");
    let gate = Vec3::from(rt.position(GATE).expect("the gate"));
    let by = Vec3::new(19245.0, -7267.0, POST.z) - gate;
    let object = |id| ObjRef::new(form_handle(id), "ObjectReference");
    let mut to = vec![Value::Object(object(GATE))];
    to.extend([by.x, by.y, by.z].map(Value::Float));
    to.push(Value::Bool(false));
    let player = object(rt.player());
    rt.vm_mut().call_method(player, "MoveTo", to);
    r.wait(60);
    r.walk_to(door, 150.0);
    r.face(door);
    for _ in 0..20 {
        r.tap(KeyCode::KeyE);
        r.wait(29);
        if r.session.space() == SpaceKey::Exterior(city) {
            break;
        }
    }
    r.until("inside", 180, |s, _| {
        s.space() == SpaceKey::Exterior(city) && s.stands()
    });
    r.until("the city's people", 120, |s, _| {
        s.ai().is_some_and(|ai| ai.pending() == 0)
    });
    // Gone out of the city's cells to his post: once, not also there.
    let ai = r.session.ai().expect("ai");
    assert!(ai.driver.ai.actor(GUARD).is_none(), "inside too");
}
