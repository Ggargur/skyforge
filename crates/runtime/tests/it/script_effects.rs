//! `EffectShader` and `VisualEffect`'s `Play` and `Stop`.

use crate::common::*;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::script_effects::{MAX_SCRIPT_EFFECTS, ScriptEffect};
use sky_runtime::{Runtime, form_handle, summarize_log};

fn object(id: u32, class: &str) -> ObjRef {
    ObjRef::new(form_handle(gid(id)), class)
}

fn play(rt: &mut Runtime, form: u32, class: &str, target: u32, seconds: f32) {
    let mut args = vec![
        Value::Object(object(target, "ObjectReference")),
        Value::Float(seconds),
    ];
    if class == "VisualEffect" {
        args.push(Value::None);
    }
    call(rt, object(form, class), "Play", args);
}

fn playing(rt: &Runtime) -> Vec<(u32, Option<f32>)> {
    rt.script_effects()
        .iter()
        .map(|e| (e.form.0 as u32, e.duration))
        .collect()
}

#[test]
fn an_effect_plays_for_its_time_or_until_stopped() {
    let (mut rt, log) = runtime();
    play(&mut rt, 0x100, "EffectShader", BOSS, 2.0);
    play(&mut rt, 0x101, "VisualEffect", BOSS, -1.0);
    assert_eq!(playing(&rt), [(0x100, Some(2.0)), (0x101, None)]);
    rt.advance_script_effects(1.5);
    rt.advance_script_effects(f32::NAN);
    assert_eq!(rt.script_effects()[0].elapsed, 1.5);
    rt.advance_script_effects(1.0);
    assert_eq!(playing(&rt), [(0x101, None)]);
    let stop = vec![Value::Object(object(BOSS, "ObjectReference"))];
    call(&mut rt, object(0x101, "VisualEffect"), "Stop", stop);
    assert!(playing(&rt).is_empty());
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}

#[test]
fn playing_again_starts_over_and_the_list_does_not_grow_without_end() {
    let (mut rt, _) = runtime();
    play(&mut rt, 0x100, "EffectShader", BOSS, -1.0);
    rt.advance_script_effects(3.0);
    play(&mut rt, 0x100, "EffectShader", BOSS, f32::INFINITY);
    assert_eq!(rt.script_effects().len(), 1);
    assert_eq!(rt.script_effects()[0].elapsed, 0.0);
    // No reference, or no number: nothing plays.
    play(&mut rt, 0x102, "EffectShader", 0x00DE_AD00, 1.0);
    play(&mut rt, 0x103, "EffectShader", BOSS, f32::NAN);
    assert_eq!(rt.script_effects().len(), 1);
    for i in 0..MAX_SCRIPT_EFFECTS as u32 + 3 {
        play(&mut rt, 0x200 + i, "EffectShader", BOSS, -1.0);
    }
    assert_eq!(rt.script_effects().len(), MAX_SCRIPT_EFFECTS);
    assert_eq!(rt.script_effects()[0].form, gid(0x203));
}

#[test]
fn a_save_keeps_what_plays() {
    let (mut rt, _) = runtime();
    play(&mut rt, 0x100, "EffectShader", BOSS, 8.0);
    rt.advance_script_effects(1.0);
    let (mut copy, _) = runtime();
    play(&mut copy, 0x101, "EffectShader", BOSS, -1.0);
    copy.restore(&rt.snapshot());
    assert_eq!(copy.script_effects(), rt.script_effects());
}

#[test]
fn what_plays_on_a_reference_that_goes_goes_with_it() {
    let (mut rt, _) = runtime();
    let summon = rt
        .place_temporary(gid(BOSS_NPC), gid(MARKER))
        .expect("temporary");
    let placed = rt.place_at(gid(BOSS_NPC), gid(MARKER), 1).expect("placed");
    let on = |target, facing| ScriptEffect {
        target,
        form: gid(0x100),
        facing,
        elapsed: 0.0,
        duration: None,
    };
    let all = [
        on(summon, None),
        on(placed, None),
        on(gid(BOSS), Some(summon)),
    ];
    let object = |id| Value::Object(ObjRef::new(form_handle(id), "ObjectReference"));
    for e in &all {
        let facing = e.facing.map_or(Value::None, object);
        let args = vec![object(e.target), Value::Float(-1.0), facing];
        let effect = ObjRef::new(form_handle(e.form), "VisualEffect");
        call(&mut rt, effect, "Play", args);
    }
    assert_eq!(rt.script_effects(), all);
    // A save leaves the temporary one out.
    let left = [on(placed, None), on(gid(BOSS), None)];
    assert_eq!(rt.snapshot().script_effects, left);
    assert!(rt.delete_reference(summon));
    assert_eq!(rt.script_effects(), left);
    assert!(rt.delete_reference(placed));
    assert_eq!(rt.script_effects(), left[1..]);
}
