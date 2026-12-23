//! `Actor.SetAlpha`, `AttachAshPile` and `SetCriticalStage`.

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
    other.restore(&snap);
    assert_eq!(other.bodies(), rt.bodies());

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
