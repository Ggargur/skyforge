//! `ImageSpaceModifier`'s natives: what runs, for how long, the cross-fade
//! chain and what a save keeps.
use crate::common;

use common::*;
use sky_esp::testutil::{group, record, sub, tes4};

use sky_papyrus::{ObjRef, Value};
use sky_runtime::{Runtime, form_handle};

/// Stays until removed: half the saturation, a red tint.
const HOLD: u32 = 0x801;
/// Four seconds from a black screen to none.
const FADE_UP: u32 = 0x802;
/// Stays: doubles the brightness.
const BRIGHT: u32 = 0x803;

fn floats(sig: &[u8; 4], f: &[f32]) -> Vec<u8> {
    sub(
        sig,
        &f.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>(),
    )
}

fn imad(id: u32, animatable: bool, curves: &[Vec<u8>]) -> Vec<u8> {
    let mut body = floats(b"DNAM", &[f32::from_bits(u32::from(animatable)), 4.0]);
    body.extend(curves.concat());
    record(b"IMAD", 0, id, &body)
}

fn booted() -> Runtime {
    let mut records = imad(
        HOLD,
        false,
        &[
            floats(&[0x11, b'I', b'A', b'D'], &[0.0, 0.5, 1.0, 1.0]),
            floats(b"TNAM", &[0.0, 1.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0, 0.0]),
        ],
    );
    records.extend(imad(
        FADE_UP,
        true,
        &[floats(
            b"NAM3",
            &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0],
        )],
    ));
    records.extend(imad(
        BRIGHT,
        false,
        &[floats(&[0x12, b'I', b'A', b'D'], &[0.0, 2.0])],
    ));
    let mut plugin = tes4(1, 0, &[], None);
    plugin.extend(group(*b"IMAD", 0, &records));
    let (mut rt, _log) = runtime_over(world_of(vec![("Img.esm", plugin)]));
    rt.start_new_game().expect("startup");
    rt
}

fn imod(id: u32) -> ObjRef {
    ObjRef::new(form_handle(gid(id)), "ImageSpaceModifier")
}

fn run(rt: &mut Runtime, id: u32, name: &str, args: Vec<Value>) {
    call(rt, imod(id), name, args);
}

fn forms(rt: &Runtime) -> Vec<u32> {
    rt.modifiers().iter().map(|m| m.form.local_id()).collect()
}

#[test]
fn several_run_at_once_at_their_strength_and_are_removed() {
    let mut rt = booted();
    assert_eq!(rt.screen_look(), None);
    run(&mut rt, HOLD, "Apply", vec![Value::Float(0.5)]);
    run(&mut rt, BRIGHT, "Apply", vec![Value::Float(1.0)]);
    let look = rt.screen_look().expect("running");
    assert_eq!(look.saturation, [0.75, 0.0]);
    assert_eq!(look.brightness, [2.0, 0.0]);
    assert_eq!(look.tint, [1.0, 0.0, 0.0, 0.25]);
    rt.advance_modifiers(1000.0);
    assert_eq!(forms(&rt), [HOLD, BRIGHT], "not animatable: stays");
    run(&mut rt, HOLD, "Apply", vec![Value::Float(1.0)]);
    assert_eq!(forms(&rt), [BRIGHT, HOLD], "once, however often applied");
    run(&mut rt, HOLD, "Remove", vec![]);
    run(&mut rt, BRIGHT, "Remove", vec![]);
    assert_eq!(rt.screen_look(), None);
}

#[test]
fn an_animatable_one_plays_its_curves_and_ends() {
    let mut rt = booted();
    run(&mut rt, FADE_UP, "Apply", vec![Value::Float(1.0)]);
    assert_eq!(rt.screen_look().expect("runs").fade[3], 1.0);
    rt.advance_modifiers(1.0);
    assert_eq!(rt.screen_look().expect("runs").fade[3], 0.75);
    rt.advance_modifiers(3.0);
    assert!(forms(&rt).is_empty());
}

#[test]
fn a_cross_fade_brings_one_in_as_the_other_leaves() {
    let mut rt = booted();
    run(&mut rt, HOLD, "ApplyCrossFade", vec![Value::Float(2.0)]);
    assert_eq!(rt.screen_look().expect("runs").saturation[0], 1.0);
    rt.advance_modifiers(1.0);
    assert_eq!(rt.screen_look().expect("runs").saturation[0], 0.75);
    rt.advance_modifiers(1.0);
    run(&mut rt, BRIGHT, "ApplyCrossFade", vec![Value::Float(2.0)]);
    rt.advance_modifiers(1.0);
    let look = rt.screen_look().expect("runs");
    assert_eq!((look.saturation[0], look.brightness[0]), (0.75, 1.5));
    rt.advance_modifiers(1.0);
    assert_eq!(forms(&rt), [BRIGHT]);
    // RemoveCrossFade is global: whatever is on the chain.
    call_static(
        &mut rt,
        "ImageSpaceModifier",
        "RemoveCrossFade",
        vec![Value::Float(1.0)],
    );
    rt.advance_modifiers(1.0);
    assert!(forms(&rt).is_empty());
}

#[test]
fn pop_to_swaps_at_once_and_keeps_the_chain_place() {
    let mut rt = booted();
    run(&mut rt, HOLD, "ApplyCrossFade", vec![Value::Float(0.0)]);
    let next = Value::Object(imod(BRIGHT));
    run(&mut rt, HOLD, "PopTo", vec![next, Value::Float(1.0)]);
    assert_eq!(forms(&rt), [BRIGHT]);
    assert!(rt.modifiers()[0].chain);
    // Onto one that runs apart, leaving a cross-fade of others alone.
    run(&mut rt, FADE_UP, "Apply", vec![Value::Float(1.0)]);
    let next = Value::Object(imod(HOLD));
    run(&mut rt, FADE_UP, "PopTo", vec![next, Value::Float(1.0)]);
    assert_eq!(forms(&rt), [BRIGHT, HOLD]);
    assert!(rt.modifiers()[0].chain && !rt.modifiers()[1].chain);
    // Onto the one on the chain: it stays there.
    let next = Value::Object(imod(BRIGHT));
    run(&mut rt, HOLD, "PopTo", vec![next, Value::Float(0.5)]);
    assert!(forms(&rt) == [BRIGHT] && rt.modifiers()[0].chain);
}

#[test]
fn hostile_arguments_leave_nothing_a_save_refuses() {
    let mut rt = booted();
    for bad in [f32::NAN, f32::INFINITY, 1e30, -1e30, 0.0, -1.0, 1e-30] {
        run(&mut rt, HOLD, "Apply", vec![Value::Float(bad)]);
        run(&mut rt, BRIGHT, "ApplyCrossFade", vec![Value::Float(bad)]);
        run(&mut rt, FADE_UP, "Apply", vec![Value::Float(1.0)]);
        rt.advance_modifiers(bad);
        assert!(rt.snapshot().controls.check().is_ok(), "{bad}");
        let look = rt.screen_look();
        assert!(look.is_none_or(|l| l.saturation[0].is_finite()));
    }
    // A form that is no modifier is refused.
    let none = ObjRef::new(form_handle(gid(0x999)), "ImageSpaceModifier");
    let before = rt.modifiers();
    let id = rt.vm_mut().call_method(none, "Apply", vec![]);
    rt.run_ops(1_000_000);
    let _ = rt.vm_mut().take_result(id);
    assert_eq!(rt.modifiers(), before);
}

#[test]
fn a_save_keeps_the_running_ones_and_a_load_clears_the_others() {
    let mut rt = booted();
    run(&mut rt, BRIGHT, "Apply", vec![Value::Float(0.5)]);
    run(&mut rt, HOLD, "ApplyCrossFade", vec![Value::Float(2.0)]);
    run(&mut rt, FADE_UP, "Apply", vec![Value::Float(1.0)]);
    rt.advance_modifiers(1.0);
    let snap = rt.snapshot();
    let mut other = booted();
    run(
        &mut other,
        BRIGHT,
        "ApplyCrossFade",
        vec![Value::Float(9.0)],
    );
    other.restore(&snap);
    assert_eq!(other.modifiers(), rt.modifiers());
    assert_eq!(other.screen_look(), rt.screen_look());
    other.restore(&Default::default());
    assert_eq!(other.screen_look(), None);
}
