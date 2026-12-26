//! Scenes and the states of their actors (issue #514), on the real data.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it scene_actors_real:: -- --ignored --nocapture
//! ```

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::{Runtime, form_handle};
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{Place, start};

const MQ102: GlobalFormId = GlobalFormId(0x0004_E50D);
const MQ103: GlobalFormId = GlobalFormId(0x000D_0800);
/// Balgruuf sends the player to Farengar; both pause for a talk.
const BRIEFING: GlobalFormId = GlobalFormId(0x000D_50F6);
/// Irileth and Proventus have "No Player Activation" in it.
const DRAGONSREACH_2: GlobalFormId = GlobalFormId(0x000D_50F3);
const FARENGAR: GlobalFormId = GlobalFormId(0x0001_A67E);
const IRILETH: GlobalFormId = GlobalFormId(0x0001_A67F);

fn rt(r: &mut Headless) -> &mut Runtime {
    r.session.runtime_mut().expect("scripts")
}

fn dragonsreach() -> Option<Headless> {
    start(Place::Cell("WhiterunDragonsreach"), |c| c.ui.on = true)
}

/// The briefing waits while the player talks with Farengar, though it is
/// Balgruuf who would go on, and goes on after.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_briefing_waits_while_the_player_talks_with_farengar() {
    let Some(mut r) = dragonsreach() else {
        return;
    };
    assert!(rt(&mut r).start_quest(MQ103));
    assert!(rt(&mut r).start_scene(BRIEFING, true));
    r.until("phase 1", 90, |s, _| {
        s.runtime().and_then(|rt| rt.scene_phase(BRIEFING)) == Some(1)
    });
    // It waits there for the player to be where it can see him (stage 15).
    r.wait(30);
    assert_eq!(rt(&mut r).scene_phase(BRIEFING), Some(1));
    assert!(r.session.talk_to(FARENGAR));
    r.wait(5);
    assert_eq!(rt(&mut r).dialogue_with(), Some(FARENGAR));
    assert!(rt(&mut r).set_stage(MQ103, 15));
    r.wait(120);
    assert_eq!(rt(&mut r).scene_phase(BRIEFING), Some(1));
    for _ in 0..40 {
        if rt(&mut r).dialogue_with().is_none() {
            break;
        }
        r.tap(KeyCode::Tab);
        r.wait(30);
    }
    r.wait(30);
    assert!(rt(&mut r).scene_phase(BRIEFING) > Some(1));
}

/// Irileth cannot be activated while the scene that says so plays: E on her
/// opens no talk.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn irileth_is_busy_while_the_jarl_s_scene_plays() {
    let Some(mut r) = dragonsreach() else {
        return;
    };
    assert!(rt(&mut r).start_quest(MQ102));
    assert!(!rt(&mut r).scene_bars_activation(IRILETH));
    assert!(rt(&mut r).start_scene(DRAGONSREACH_2, true));
    r.wait(10);
    assert!(rt(&mut r).scene_bars_activation(IRILETH));
    // In front of her, looking at her chest.
    let yaw = rt(&mut r).placement(IRILETH).expect("placed").angle[2];
    let at = Vec3::new(yaw.sin(), yaw.cos(), 0.0) * 80.0;
    let player = ObjRef::new(form_handle(rt(&mut r).player()), "Actor");
    let to = Value::Object(ObjRef::new(form_handle(IRILETH), "ObjectReference"));
    let args = vec![
        to,
        Value::Float(at.x),
        Value::Float(at.y),
        Value::Float(0.0),
    ];
    rt(&mut r).vm_mut().call_method(player, "MoveTo", args);
    rt(&mut r).run_ops(100_000);
    r.wait(120);
    let chest = rt(&mut r).position(IRILETH).expect("placed");
    r.face(Vec3::from(chest) + Vec3::Z * 90.0);
    r.tap(KeyCode::KeyE);
    r.wait(10);
    assert_eq!(rt(&mut r).dialogue_with(), None);
    assert!(!r.session.menu_open());
    // With the scene over, the same press talks to her.
    assert!(rt(&mut r).stop_scene(DRAGONSREACH_2));
    let chest = rt(&mut r).position(IRILETH).expect("placed");
    r.face(Vec3::from(chest) + Vec3::Z * 90.0);
    r.tap(KeyCode::KeyE);
    r.wait(10);
    assert_eq!(rt(&mut r).dialogue_with(), Some(IRILETH));
}
