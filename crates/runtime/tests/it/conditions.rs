//! Conditions in the runtime: stage log entries, alias fill types, quests
//! refused for an unfilled alias, and the location natives.

use crate::common;

use common::fills::*;
use common::{call, gid};
use sky_papyrus::{ObjRef, Value};
use sky_runtime::{Message, Runtime, form_handle, summarize_log};

fn booted() -> (Runtime, sky_papyrus::MemoryLog, sky_runtime::StartupReport) {
    let (mut rt, log) = runtime();
    let report = rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    (rt, log, report)
}

fn traces(rt: &mut Runtime) -> Vec<String> {
    rt.take_messages()
        .into_iter()
        .filter_map(|m| match m {
            Message::Trace { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

fn obj(id: u32, class: &str) -> ObjRef {
    ObjRef::new(form_handle(gid(id)), class)
}

#[test]
fn every_fill_type_fills_in_alias_order() {
    let (mut rt, log, report) = booted();
    let q = gid(FILL_QUEST);
    let alias = |i| rt.alias_ref(q, i);
    assert_eq!(alias(0), Some(gid(GUARD_A)), "find matching");
    assert_eq!(alias(1), None, "dead and taken guards are skipped");
    assert_eq!(alias(2), Some(gid(GUARD_B)), "allow dead");
    assert_eq!(alias(3), Some(gid(CITY)), "find matching location");
    assert_eq!(alias(4), Some(gid(BOSS_MARKER)), "location alias reference");
    assert_eq!(alias(5), Some(gid(HOLD)), "reference alias location");
    let made = alias(6).expect("created reference");
    assert_eq!(rt.position(made), Some([100.0, 0.0, 0.0]), "at the guard");
    assert!(rt.reference_info(made).is_some());
    assert_eq!(alias(7), Some(gid(BOSS_MARKER)), "external alias");
    assert_eq!(alias(8), Some(gid(LINKER)), "linked-ref child");
    assert_eq!(alias(9), Some(gid(GUARD_A)), "forced by alias 0");
    assert_eq!(alias(10), None, "no conditions: left for scripts");
    assert_eq!(alias(11), Some(gid(GUARD_A)), "GetIsAliasRef");
    assert_eq!(alias(12), Some(gid(CAMP)), "ref type from the ref's XLRT");
    assert!(rt.quest(q).expect("quest").running);
    assert_eq!(report.started, 2);
    assert_eq!(report.refused, 1);
    assert_eq!(report.not_started, 1);
    assert_eq!(report.unfilled_aliases, 1);
    assert_eq!(rt.refused_quests(), vec![gid(REFUSED_QUEST)]);
    assert_eq!(rt.unfilled_aliases_by_fill().get("find matching"), Some(&1));
    // Scripts can use the created reference like any other.
    let x = call(
        &mut rt,
        ObjRef::new(form_handle(made), "ObjectReference"),
        "GetPositionX",
        vec![],
    );
    assert!(matches!(x, Value::Float(f) if f == 100.0), "{x:?}");
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}

#[test]
fn location_lists_merge_every_version_of_the_record() {
    let (mut rt, log) = runtime_with_update();
    let report = rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    assert_eq!(report.refused, 1, "only RefusedQuest");
    let update = sky_loadorder::GlobalFormId::new(1, 0xD10);
    // The override's ACSR is added to the master's LCSR list...
    assert_eq!(rt.alias_ref(update, 1), Some(gid(LINKER)));
    // ...which is still there, and PNAM comes from the master.
    let q = gid(FILL_QUEST);
    assert_eq!(rt.alias_ref(q, 4), Some(gid(BOSS_MARKER)));
    assert_eq!(rt.alias_ref(q, 5), Some(gid(HOLD)));
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}

#[test]
fn a_refused_quest_stays_stopped_with_empty_aliases() {
    let (mut rt, _log, _) = booted();
    let q = gid(REFUSED_QUEST);
    assert!(!rt.quest(q).expect("quest").running);
    assert_eq!(rt.alias_ref(q, 0), None);
    assert!(!rt.start_quest(q));
    assert_eq!(rt.refused_quests().len(), 2);
}

#[test]
fn the_start_up_stage_runs_every_passing_log_entry() {
    let (mut rt, _log, _) = booted();
    let t = traces(&mut rt);
    assert!(t.contains(&"fills entry 0".to_owned()), "{t:?}");
    assert!(t.contains(&"fills entry 1".to_owned()), "{t:?}");
    // Entry 0 completes the quest, entry 1 fails it.
    let s = rt.quest(gid(FILL_QUEST)).expect("quest");
    assert!(s.completed && s.failed);
    // GetIsGhost is not evaluated: it passed and was counted.
    assert_eq!(rt.unknown_condition_functions().get("GetIsGhost"), Some(&1));
}

#[test]
fn location_natives_and_linked_refs() {
    let (mut rt, log, _) = booted();
    let loc = |v: Value| match v {
        Value::Object(o) => Some(o.handle),
        _ => None,
    };
    let linker = obj(LINKER, "ObjectReference");
    let r = call(&mut rt, linker.clone(), "GetLinkedRef", vec![Value::None]);
    assert_eq!(loc(r), Some(form_handle(gid(BOSS_MARKER))));
    let kw = Value::Object(obj(KW_CITY, "Keyword"));
    let r = call(&mut rt, linker, "GetLinkedRef", vec![kw]);
    assert_eq!(loc(r), Some(form_handle(gid(GUARD_A))));
    let r = call(&mut rt, obj(GUARD_A, "Actor"), "GetCurrentLocation", vec![]);
    assert_eq!(loc(r), Some(form_handle(gid(CITY))));
    let hold = Value::Object(obj(HOLD, "Location"));
    let city = Value::Object(obj(CITY, "Location"));
    let is_child =
        |rt: &mut Runtime, a: u32, b: Value| call(rt, obj(a, "Location"), "IsChild", vec![b]);
    assert!(matches!(
        is_child(&mut rt, CITY, hold.clone()),
        Value::Bool(true)
    ));
    assert!(matches!(is_child(&mut rt, HOLD, city), Value::Bool(false)));
    assert!(matches!(is_child(&mut rt, HOLD, hold), Value::Bool(false)));
    // An XLCN that names a ref type is skipped for the XLRL location.
    assert_eq!(
        rt.reference_info(gid(BAD_LOC))
            .expect("ref")
            .editor_location,
        Some(gid(CITY))
    );
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}
