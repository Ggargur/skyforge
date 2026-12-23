//! The natives the census put first (`natives_census`).

use crate::common::fills;
use crate::common::*;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::{Runtime, form_handle, summarize_log};

fn object(id: u32, class: &str) -> ObjRef {
    ObjRef::new(form_handle(gid(id)), class)
}

fn math(rt: &mut Runtime, name: &str, args: &[f32]) -> f32 {
    let args = args.iter().map(|&a| Value::Float(a)).collect();
    call_static(rt, "Math", name, args).to_float()
}

fn yes(rt: &mut Runtime, id: u32, class: &str, name: &str) -> bool {
    call(rt, object(id, class), name, vec![]).truthy()
}

#[test]
fn math_is_in_degrees_and_stays_finite() {
    let (mut rt, log) = runtime();
    let rt = &mut rt;
    assert_eq!(math(rt, "abs", &[-2.5]), 2.5);
    assert_eq!(math(rt, "Floor", &[-2.5]), -3.0);
    assert_eq!(math(rt, "sqrt", &[9.0]), 3.0);
    assert!(math(rt, "cos", &[90.0]).abs() < 1e-6);
    assert!((math(rt, "sin", &[90.0]) - 1.0).abs() < 1e-6);
    assert_eq!(math(rt, "pow", &[2.0, 10.0]), 1024.0);
    for (name, args) in [
        ("sqrt", vec![-1.0]),
        ("pow", vec![1e30, 1e30]),
        ("abs", vec![f32::NAN]),
        ("sin", vec![f32::INFINITY]),
        ("Floor", vec![f32::NAN]),
    ] {
        assert_eq!(math(rt, name, &args), 0.0, "{name}");
    }
    assert_eq!(math(rt, "Floor", &[1e30]), i32::MAX as f32);
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}

#[test]
fn the_two_clocks_are_read() {
    let (mut rt, _) = runtime();
    let now = |rt: &mut Runtime, name| call_static(rt, "Utility", name, vec![]).to_float();
    // No `GameDaysPassed` in this world: the clock's hours, in days.
    rt.advance_time(std::time::Duration::ZERO, false, 48.0);
    assert_eq!(now(&mut rt, "GetCurrentGameTime"), 2.0);
    let first = now(&mut rt, "GetCurrentRealTime");
    std::thread::sleep(std::time::Duration::from_millis(20));
    let later = now(&mut rt, "GetCurrentRealTime");
    assert!(first >= 0.0 && later - first >= 0.015, "{first} {later}");
}

#[test]
fn an_actor_is_placed_and_kept() {
    let (mut rt, log) = runtime();
    let place = |rt: &mut Runtime, base| {
        let args = vec![
            Value::Object(object(base, "ActorBase")),
            Value::Int(4),
            Value::None,
        ];
        let at = object(BOSS, "ObjectReference");
        match call(rt, at, "PlaceActorAtMe", args) {
            Value::Object(o) => Some(o),
            _ => None,
        }
    };
    assert!(place(&mut rt, MARKER_BASE).is_none(), "not an actor's base");
    let placed = place(&mut rt, BOSS_NPC).expect("an actor");
    let sky_runtime::Target::Form(id) = sky_runtime::handle_target(placed.handle) else {
        panic!("{placed:?}");
    };
    assert_eq!(rt.base_of(id), Some(gid(BOSS_NPC)));
    assert_eq!(rt.position(id), rt.position(gid(BOSS)));
    let (mut copy, _) = runtime();
    copy.restore(&rt.snapshot());
    assert_eq!(copy.base_of(id), Some(gid(BOSS_NPC)));
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}

#[test]
fn a_cell_is_attached_while_it_is_shown() {
    let (mut rt, _) = runtime();
    assert!(!yes(&mut rt, TEST_CELL, "Cell", "IsAttached"));
    rt.cell_shown(gid(TEST_CELL));
    assert!(yes(&mut rt, TEST_CELL, "Cell", "IsAttached"));
    rt.cell_hidden(gid(TEST_CELL), &[]);
    assert!(!yes(&mut rt, TEST_CELL, "Cell", "IsAttached"));
}

#[test]
fn the_nth_linked_reference_is_walked_to() {
    let (mut rt, _) = fills::runtime();
    rt.start_new_game().expect("startup");
    let mut nth = |n| {
        let at = object(fills::LINKER, "ObjectReference");
        match call(&mut rt, at, "GetNthLinkedRef", vec![Value::Int(n)]) {
            Value::Object(o) => Some(o.handle),
            _ => None,
        }
    };
    assert_eq!(nth(0), Some(form_handle(gid(fills::LINKER))));
    assert_eq!(nth(1), Some(form_handle(gid(fills::BOSS_MARKER))));
    for n in [2, -1, i32::MAX] {
        assert_eq!(nth(n), None, "{n}");
    }
}

#[test]
fn a_member_s_rank_is_moved() {
    let (mut rt, _) = fills::runtime();
    rt.start_new_game().expect("startup");
    let guard = || object(fills::GUARD_A, "Actor");
    let faction = || Value::Object(object(fills::FACT, "Faction"));
    let modify = |rt: &mut Runtime, by| {
        call(
            rt,
            guard(),
            "ModFactionRank",
            vec![faction(), Value::Int(by)],
        );
        call(rt, guard(), "GetFactionRank", vec![faction()]).to_int()
    };
    call(
        &mut rt,
        guard(),
        "SetFactionRank",
        vec![faction(), Value::Int(1)],
    );
    assert_eq!(modify(&mut rt, 2), 3);
    assert_eq!(modify(&mut rt, i32::MAX), 127);
    assert_eq!(modify(&mut rt, -125), 2);
    let (mut copy, _) = fills::runtime();
    copy.restore(&rt.snapshot());
    let rank = call(&mut copy, guard(), "GetFactionRank", vec![faction()]);
    assert_eq!(rank.to_int(), 2);
    // One who is not in the faction stays out.
    call(&mut rt, guard(), "RemoveFromFaction", vec![faction()]);
    assert_eq!(modify(&mut rt, 1), -1);
}
