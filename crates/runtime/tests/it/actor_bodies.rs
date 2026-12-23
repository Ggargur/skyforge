//! `Actor.SetAlpha`, `AttachAshPile`, `SetCriticalStage` and
//! `Game.ShakeCamera`.

use crate::common::*;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::actor_bodies::{Body, MAX_BODIES, check};
use sky_runtime::{Runtime, form_handle, summarize_log};

fn boss(rt: &mut Runtime, name: &str, args: Vec<Value>) {
    let actor = ObjRef::new(form_handle(gid(BOSS)), "Actor");
    call(rt, actor, name, args);
}

fn alpha(rt: &mut Runtime, to: f32, fade: bool) {
    boss(rt, "SetAlpha", vec![Value::Float(to), Value::Bool(fade)]);
}

fn lever() -> Value {
    Value::Object(ObjRef::new(form_handle(gid(LEVER_BASE)), "Form"))
}

fn body(rt: &Runtime) -> Body {
    rt.bodies()[0]
}

#[test]
fn alpha_is_clamped_eased_when_asked_and_forgotten_when_whole() {
    let (mut rt, log) = runtime();
    alpha(&mut rt, -3.0, false);
    assert_eq!((body(&rt).alpha, body(&rt).target), (0.0, 0.0));
    alpha(&mut rt, f32::NAN, false);
    assert_eq!(body(&rt).alpha, 0.0);
    alpha(&mut rt, 0.5, true);
    assert_eq!((body(&rt).alpha, body(&rt).target), (0.0, 0.5));
    rt.advance_script_effects(0.25);
    assert_eq!(body(&rt).alpha, 0.25);
    rt.advance_script_effects(10.0);
    assert_eq!(body(&rt).alpha, 0.5);
    alpha(&mut rt, f32::INFINITY, false);
    assert!(rt.bodies().is_empty());
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}

#[test]
fn an_ash_pile_stands_for_the_body_until_it_comes_back() {
    let (mut rt, log) = runtime();
    let me = gid(BOSS);
    boss(&mut rt, "SetCriticalStage", vec![Value::Int(3)]);
    assert!(rt.is_shown(me));
    boss(&mut rt, "AttachAshPile", vec![lever()]);
    let pile = body(&rt).pile.expect("a pile");
    assert_eq!(rt.position(pile), rt.position(me));
    assert_eq!(rt.behind_pile(pile), me);
    assert_eq!(rt.behind_pile(me), me);
    boss(&mut rt, "AttachAshPile", vec![lever()]);
    assert_eq!(body(&rt).pile, Some(pile));
    boss(&mut rt, "SetCriticalStage", vec![Value::Int(4)]);
    boss(&mut rt, "SetCriticalStage", vec![Value::Int(9)]);
    assert!(!rt.is_shown(me) && !rt.is_disabled(me));

    // A save keeps all of it, over a running game too.
    let snap = rt.snapshot();
    let (mut other, _) = runtime();
    let args = vec![Value::None, Value::Float(1.0), Value::Float(9.0)];
    call_static(&mut other, "Game", "ShakeCamera", args);
    assert!(other.camera_shake().is_some());
    other.restore(&snap);
    assert_eq!(other.bodies(), rt.bodies());
    assert!(other.camera_shake().is_none());

    boss(&mut rt, "Delete", vec![]);
    assert!(rt.bodies().is_empty() && rt.is_disabled(pile));
    assert_eq!(rt.behind_pile(pile), pile);
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}

#[test]
fn coming_back_to_life_takes_the_pile_and_the_player_stays() {
    let (mut rt, _) = runtime();
    let me = gid(BOSS);
    boss(&mut rt, "Kill", vec![Value::None]);
    alpha(&mut rt, 0.0, false);
    boss(&mut rt, "AttachAshPile", vec![lever()]);
    let pile = body(&rt).pile.expect("a pile");
    boss(&mut rt, "Resurrect", vec![]);
    assert!(rt.bodies().is_empty() && rt.is_disabled(pile) && rt.is_shown(me));
    let player = rt.player();
    let p = ObjRef::new(form_handle(player), "Actor");
    call(&mut rt, p, "SetCriticalStage", vec![Value::Int(4)]);
    assert!(rt.is_shown(player));
}

#[test]
fn a_save_refuses_what_the_game_cannot_hold() {
    let body = |actor: u32, alpha: f32, stage: u8| Body {
        actor: gid(actor),
        alpha,
        target: 1.0,
        stage,
        pile: None,
    };
    assert!(check(&[body(1, 0.0, 4)]).is_ok());
    for bad in [f32::NAN, f32::INFINITY, -0.1, 1.5] {
        assert!(check(&[body(1, bad, 0)]).is_err(), "{bad}");
    }
    assert!(check(&[body(1, 0.5, 5)]).is_err());
    assert!(check(&[body(1, 0.5, 0), body(1, 0.5, 0)]).is_err());
    let many: Vec<Body> = (0..=MAX_BODIES as u32).map(|i| body(i, 0.5, 0)).collect();
    assert!(check(&many).is_err());
}

#[test]
fn a_shake_takes_the_settings_time_and_falls_with_the_distance() {
    let (mut rt, log) = runtime();
    let shake = |rt: &mut Runtime, source: Value, strength: f32, seconds: f32| {
        let args = vec![source, Value::Float(strength), Value::Float(seconds)];
        call_static(rt, "Game", "ShakeCamera", args);
        rt.camera_shake().map(|s| (s.strength, s.left))
    };
    assert_eq!(shake(&mut rt, Value::None, f32::NAN, 0.0), None);
    assert_eq!(shake(&mut rt, Value::None, 0.0, 0.0), None);
    assert_eq!(shake(&mut rt, Value::None, 7.0, 0.0), Some((1.0, 1.25)));
    let marker = ObjRef::new(form_handle(gid(MARKER)), "ObjectReference");
    let me = rt.player();
    let at = rt.position(gid(MARKER)).expect("placed");
    let angle = [0.0; 3];
    rt.set_player_cell(Some(gid(TEST_CELL)));
    for (away, want) in [(100.0, 1.0), (3250.0, 0.5)] {
        rt.set_reference_placement(me, [at[0] + away, at[1], at[2]], angle);
        let got = shake(&mut rt, Value::Object(marker.clone()), 1.0, 2.0);
        let (strength, seconds) = got.expect("a shake");
        assert!((strength - want).abs() < 0.01, "{away}: {strength}");
        assert_eq!(seconds, 2.0);
    }
    // A new one takes the place of the old, the motion going on; nothing
    // lasts for ever.
    rt.advance_script_effects(0.5);
    assert_eq!(shake(&mut rt, Value::None, 0.2, 1e30), Some((0.2, 60.0)));
    assert_eq!(rt.camera_shake().map(|s| s.elapsed), Some(0.5));
    rt.advance_script_effects(60.0);
    assert!(rt.camera_shake().is_none());
    assert_eq!(shake(&mut rt, Value::None, 1.0, f32::INFINITY), None);
    assert_eq!(shake(&mut rt, Value::None, 1.0, -3.0), Some((1.0, 1.25)));
    rt.end_camera_shake();
    assert!(rt.camera_shake().is_none());
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}
