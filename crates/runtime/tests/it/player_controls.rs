//! The player's controls taken and given back, restraint, character
//! generation's locks, the cart HUD and the screen fade.
use crate::common;

use common::*;

use sky_papyrus::{ObjRef, Value};
use sky_runtime::player_controls::{CART_MODE, MOVEMENT_DISABLED_MODE, PlayerControls};
use sky_runtime::{Runtime, form_handle};

fn booted() -> Runtime {
    let (mut rt, _log) = common::social::runtime();
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt
}

fn game(rt: &mut Runtime, name: &str, args: Vec<Value>) -> Value {
    call_static(rt, "Game", name, args)
}

/// The eight flags and the POV type of a controls call.
fn flags(set: [bool; 8], pov: i32) -> Vec<Value> {
    let mut v: Vec<Value> = set.iter().map(|&b| Value::Bool(b)).collect();
    v.push(Value::Int(pov));
    v
}

fn only(i: usize) -> [bool; 8] {
    std::array::from_fn(|n| n == i)
}

/// The controls in the order of the parameters.
fn allowed(c: PlayerControls) -> [bool; 8] {
    [
        c.movement,
        c.fighting,
        c.cam_switch,
        c.looking,
        c.sneaking,
        c.menu,
        c.activate,
        c.journal_tabs,
    ]
}

#[test]
fn each_flag_takes_its_control_and_gives_it_back() {
    let mut rt = booted();
    assert_eq!(allowed(rt.player_controls()), [true; 8]);
    for i in 0..8 {
        game(&mut rt, "DisablePlayerControls", flags(only(i), 0));
        let mut want: [bool; 8] = std::array::from_fn(|n| n != i);
        if i == 0 {
            // Taking movement takes sneaking and activating with it.
            want[4] = false;
            want[6] = false;
        }
        assert_eq!(allowed(rt.player_controls()), want, "flag {i}");
        game(&mut rt, "EnablePlayerControls", flags(only(i), 0));
        assert_eq!(allowed(rt.player_controls()), [true; 8], "flag {i}");
    }
}

#[test]
fn the_defaults_are_the_wikis_and_false_leaves_a_control_as_it_is() {
    let mut rt = booted();
    game(&mut rt, "DisablePlayerControls", vec![]);
    let c = rt.player_controls();
    assert_eq!(
        allowed(c),
        [false, false, true, true, false, false, false, true]
    );
    assert!(matches!(
        game(&mut rt, "IsFightingControlsEnabled", vec![]),
        Value::Bool(false)
    ));
    assert!(matches!(
        game(&mut rt, "IsLookingControlsEnabled", vec![]),
        Value::Bool(true)
    ));
    // As the opening does: movement back, the rest stays.
    game(&mut rt, "EnablePlayerControls", flags(only(0), 0));
    let c = rt.player_controls();
    assert!(c.movement && c.sneaking && !c.fighting && !c.menu && !c.activate);
}

#[test]
fn the_point_of_view_is_held_by_each_system_apart() {
    let mut rt = booted();
    game(&mut rt, "DisablePlayerControls", flags(only(2), 0));
    game(&mut rt, "DisablePlayerControls", flags(only(2), 1));
    game(&mut rt, "EnablePlayerControls", flags(only(2), 1));
    assert!(
        !rt.player_controls().cam_switch,
        "the script still holds it"
    );
    game(&mut rt, "EnablePlayerControls", flags(only(2), 0));
    assert!(rt.player_controls().cam_switch);
}

#[test]
fn restraint_stops_the_players_legs_and_eyes_and_ends() {
    let mut rt = booted();
    let player = ObjRef::new(form_handle(rt.player()), "Actor");
    call(&mut rt, player.clone(), "SetRestrained", vec![]);
    let c = rt.player_controls();
    assert!(!c.movement && !c.cam_switch && !c.looking);
    assert!(c.menu && c.hud_mode.is_none(), "the HUD stays whole");
    call(&mut rt, player, "SetRestrained", vec![Value::Bool(false)]);
    assert_eq!(rt.player_controls(), PlayerControls::default());
}

#[test]
fn chargen_locks_and_the_first_person_arms() {
    let mut rt = booted();
    let yes = || Value::Bool(true);
    game(&mut rt, "SetInChargen", vec![yes(), yes(), yes()]);
    let c = rt.player_controls();
    assert!(!c.saving && !c.waiting && c.say_disabled);
    let no = Value::Bool(false);
    game(&mut rt, "SetInChargen", vec![no.clone(), yes(), no.clone()]);
    let c = rt.player_controls();
    assert!(c.saving && !c.waiting && !c.say_disabled);
    game(&mut rt, "ShowFirstPersonGeometry", vec![no]);
    assert!(!rt.player_controls().arms);
    game(&mut rt, "ShowFirstPersonGeometry", vec![]);
    assert!(rt.player_controls().arms);
}

#[test]
fn cart_mode_is_lost_when_movement_is_taken_under_it() {
    let mut rt = booted();
    game(&mut rt, "DisablePlayerControls", flags(only(0), 0));
    assert_eq!(rt.player_controls().hud_mode, Some(MOVEMENT_DISABLED_MODE));
    game(&mut rt, "SetHudCartMode", vec![]);
    assert_eq!(rt.player_controls().hud_mode, Some(CART_MODE));
    game(&mut rt, "DisablePlayerControls", flags(only(0), 0));
    assert_eq!(rt.player_controls().hud_mode, Some(MOVEMENT_DISABLED_MODE));
    game(&mut rt, "EnablePlayerControls", flags(only(0), 0));
    assert_eq!(rt.player_controls().hud_mode, Some(CART_MODE));
    game(&mut rt, "SetHudCartMode", vec![Value::Bool(false)]);
    assert_eq!(rt.player_controls().hud_mode, None);
}

#[test]
fn a_fade_waits_then_runs_and_a_fade_back_ends() {
    let mut rt = booted();
    let args = |out: bool| {
        vec![
            Value::Bool(out),
            Value::Bool(true),
            Value::Float(2.0),
            Value::Float(4.0),
        ]
    };
    game(&mut rt, "FadeOutGame", args(false));
    assert_eq!(rt.fade_level(), 1.0);
    rt.advance_fade(2.0);
    assert_eq!(rt.fade_level(), 1.0);
    rt.advance_fade(1.0);
    assert_eq!(rt.fade_level(), 0.75);
    rt.advance_fade(10.0);
    assert_eq!(rt.fade_level(), 0.0);
    game(&mut rt, "FadeOutGame", args(true));
    rt.advance_fade(100.0);
    assert_eq!(rt.fade_level(), 1.0, "faded out stays");
}

#[test]
fn a_save_keeps_it_all() {
    let mut rt = booted();
    game(&mut rt, "DisablePlayerControls", vec![]);
    game(&mut rt, "SetHudCartMode", vec![]);
    let player = ObjRef::new(form_handle(rt.player()), "Actor");
    call(&mut rt, player, "SetRestrained", vec![]);
    rt.hold_black();
    rt.set_seat_heading(Some(1.5));
    let snap = rt.snapshot();
    assert!(snap.controls.check().is_ok());
    let (mut other, _log) = common::social::runtime();
    other.restore(&snap);
    assert_eq!(other.player_controls(), rt.player_controls());
    assert_eq!(other.fade_level(), 1.0);
    assert_eq!(other.seat_heading(), Some(1.5));
    // A save without the section gives everything.
    other.restore(&Default::default());
    assert_eq!(other.player_controls(), PlayerControls::default());
    assert_eq!(other.fade_level(), 0.0);
}

#[test]
fn the_ai_drives_the_player_until_told_otherwise() {
    let mut rt = booted();
    assert!(!rt.player_controls().ai_driven);
    // `abAIDriven` is true by default; no control is taken by it.
    game(&mut rt, "SetPlayerAIDriven", vec![]);
    assert!(rt.player_controls().ai_driven);
    assert_eq!(allowed(rt.player_controls()), [true; 8]);
    game(&mut rt, "SetPlayerAIDriven", vec![Value::Bool(false)]);
    assert!(!rt.player_controls().ai_driven);
}

#[test]
fn scripts_ask_for_a_view_once_and_a_load_drops_what_was_not_taken() {
    let mut rt = booted();
    game(&mut rt, "ForceThirdPerson", vec![]);
    assert_eq!(rt.take_forced_view(), Some(true));
    assert_eq!(rt.take_forced_view(), None);
    let saved = rt.snapshot();
    game(&mut rt, "ForceThirdPerson", vec![]);
    game(&mut rt, "ForceFirstPerson", vec![]);
    rt.restore(&saved);
    assert_eq!(rt.take_forced_view(), None, "not the old session's");
    game(&mut rt, "ForceFirstPerson", vec![]);
    assert_eq!(rt.take_forced_view(), Some(false));
}
