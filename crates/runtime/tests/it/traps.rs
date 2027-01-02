//! `ProcessTrapHit`, `CalculateEncounterLevel` and `Weapon.Fire`.

use crate::common::*;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::{Runtime, form_handle};

fn hit(rt: &mut Runtime, numbers: [f32; 3]) {
    let [damage, push, stagger] = numbers;
    let actor = ObjRef::new(form_handle(gid(BOSS)), "ObjectReference");
    let trap = Value::Object(ObjRef::new(form_handle(gid(LEVER_BASE)), "ObjectReference"));
    let zero = Value::Float(0.0);
    let mut args = vec![trap, Value::Float(damage), Value::Float(push)];
    args.extend([1.0, f32::NAN, 0.0].map(Value::Float));
    args.extend([zero.clone(), zero.clone(), zero, Value::Int(0)]);
    args.push(Value::Float(stagger));
    call(rt, actor, "ProcessTrapHit", args);
}

#[test]
fn a_trap_hit_is_queued_once_with_what_is_sane_of_it() {
    let (mut rt, log) = runtime();
    hit(&mut rt, [25.0, 500.0, 7.0]);
    println!("{}", log.text());
    hit(&mut rt, [f32::NAN, -1.0, f32::INFINITY]);
    let hits = rt.take_trap_hits();
    assert_eq!(hits.len(), 2);
    assert_eq!((hits[0].target, hits[0].trap), (gid(BOSS), gid(LEVER_BASE)));
    assert_eq!(
        (hits[0].damage, hits[0].pushback, hits[0].stagger),
        (25.0, 500.0, 1.0)
    );
    assert_eq!(hits[0].velocity, [1.0, 0.0, 0.0]);
    assert_eq!(
        (hits[1].damage, hits[1].pushback, hits[1].stagger),
        (0.0, 0.0, 0.0)
    );
    assert!(rt.take_trap_hits().is_empty());

    // Nothing grows without end, and a loaded save has none waiting.
    for _ in 0..200 {
        hit(&mut rt, [1.0, 0.0, 0.0]);
    }
    let snap = rt.snapshot();
    rt.restore(&snap);
    assert!(rt.take_trap_hits().is_empty());
}

fn fire(rt: &mut Runtime, [weapon, source, ammo]: [u32; 3]) {
    let object = |id, class| ObjRef::new(form_handle(gid(id)), class);
    let args = vec![
        Value::Object(object(source, "ObjectReference")),
        Value::Object(object(ammo, "Ammo")),
    ];
    call(rt, object(weapon, "Weapon"), "Fire", args);
}

#[test]
fn a_weapon_fired_by_an_object_leaves_along_it_with_both_damages() {
    let (mut rt, log) = runtime();
    // Not loaded: it has nowhere to fire from.
    fire(&mut rt, [DART_GUN, BARE_LEVER, DART]);
    assert!(rt.take_shots().is_empty());
    rt.reference_loaded(gid(BARE_LEVER));
    fire(&mut rt, [DART_GUN, BARE_LEVER, DART]);
    let shots = rt.take_shots();
    assert_eq!(shots.len(), 1, "{}", log.text());
    let s = &shots[0];
    assert_eq!(
        (s.source, s.weapon, s.ammo.form),
        (gid(BARE_LEVER), gid(DART_GUN), gid(DART))
    );
    assert_eq!(s.damage, 5.0);
    // Placed a quarter turn about Z: its +Y looks along +X.
    assert!(
        s.direction[0] > 0.999 && s.direction[1].abs() < 1e-3,
        "{s:?}"
    );

    // What does nothing is not fired, nor what an actor fires (not done),
    // nor what is not a weapon or ammo.
    for shot in [
        [DUST_GUN, BARE_LEVER, DUST],
        [DART_GUN, BOSS, DART],
        // Disabled.
        [DART_GUN, LEVER, DART],
        [DART, BARE_LEVER, DART],
        [DART_GUN, BARE_LEVER, DART_GUN],
    ] {
        fire(&mut rt, shot);
        assert!(rt.take_shots().is_empty(), "{shot:?}");
    }

    // One that bursts where it lands does its harm by that.
    fire(&mut rt, [DART_GUN, BARE_LEVER, FIREBALL]);
    assert_eq!(rt.take_shots().len(), 1);

    // Nothing grows without end, and a loaded save has none waiting.
    for _ in 0..200 {
        fire(&mut rt, [DART_GUN, BARE_LEVER, DART]);
    }
    assert_eq!(rt.take_shots().len(), 64);
    fire(&mut rt, [DART_GUN, BARE_LEVER, DART]);
    let snap = rt.snapshot();
    rt.restore(&snap);
    assert!(rt.take_shots().is_empty());
}

#[test]
fn an_encounter_level_takes_the_difficulty_asked_for() {
    let (mut rt, _) = runtime();
    rt.set_player_level(30);
    let at = gid(BOSS);
    assert_eq!(rt.encounter_level(at, 4), 30);
    assert_eq!(rt.encounter_level(at, -1), 30);
    assert_eq!(rt.encounter_level(at, 0), 9);
    assert_eq!(rt.encounter_level(at, 1), 20);
    assert_eq!(rt.encounter_level(at, 3), 37);
}
