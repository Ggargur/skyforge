//! Game state, VMAD attachment, quest startup and the core natives over a
//! synthetic plugin.
use crate::common;

use common::*;
use std::time::Duration;

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{Handle, LogEntry, ObjRef, Severity, Value};
use sky_runtime::quest::QuestDef;
use sky_runtime::scripts::PropValue;
use sky_runtime::{MAX_MESSAGES, MAX_USER_LOGS, Message, Runtime, form_handle, summarize_log};

fn traces(rt: &mut Runtime) -> Vec<String> {
    rt.take_messages()
        .into_iter()
        .filter_map(|m| match m {
            Message::Trace { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

fn obj(local: u32, class: &str) -> ObjRef {
    ObjRef::new(form_handle(gid(local)), class)
}

fn as_obj(v: &Value) -> Option<Handle> {
    match v {
        Value::Object(o) => Some(o.handle),
        _ => None,
    }
}

fn booted() -> (Runtime, sky_papyrus::MemoryLog) {
    let (mut rt, log) = runtime();
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    (rt, log)
}

#[test]
fn startup_starts_game_enabled_quests_fills_aliases_and_runs_scripts() {
    let (mut rt, log) = runtime();
    let report = rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    assert_eq!(report.quests, 3);
    assert_eq!(report.started, 1);
    assert_eq!(report.refs_with_scripts, 1);

    let q = rt.quest(gid(START_QUEST)).expect("quest state");
    assert!(q.running);
    assert_eq!(q.stage, 0);
    assert_eq!(q.stages_done, [0]);
    assert!(q.objectives[&10].displayed);
    assert!(!rt.quest(gid(LATER_QUEST)).expect("state").running);

    assert_eq!(rt.alias_ref(gid(START_QUEST), 0), Some(gid(MARKER)));
    assert_eq!(rt.alias_ref(gid(START_QUEST), 1), Some(gid(BOSS)));
    assert_eq!(rt.alias_ref(gid(START_QUEST), 2), Some(rt.player()));
    // A property typed by a script on a reference attached after the quest
    // still sees it (everything is attached before properties are filled).
    let lever = rt.vm().get_variable(
        form_handle(gid(START_QUEST)),
        "QF_StartQuest",
        "::Lever_var",
    );
    match lever {
        Some(Value::Object(o)) => {
            assert_eq!(o.handle, form_handle(gid(LEVER)));
            assert_eq!(&*o.class, "LeverScript");
        }
        other => panic!("{other:?}"),
    }
    // Fragment_0 disabled the marker through its VMAD property.
    assert!(rt.is_disabled(gid(MARKER)));

    let t = traces(&mut rt);
    for want in [
        "quest init",
        "stage 0",
        "later init",
        "alias init 2561",
        "lever 9",
        "ref extra",
    ] {
        assert!(t.iter().any(|x| x == want), "missing {want:?} in {t:?}");
    }
    let pos = |s: &str| t.iter().position(|x| x == s);
    assert!(pos("quest init") < pos("stage 0"), "{t:?}");
    let summary = summarize_log(&log.entries());
    assert_eq!(summary.errors, 0, "{}", log.text());
    let stats = rt.stats();
    // QF_StartQuest, LaterScript, MarkerAlias, and LeverScript + RefExtra.
    assert_eq!(stats.scripts_attached, 5);
    assert!(stats.missing_scripts.is_empty());
}

#[test]
fn set_stage_runs_fragments_in_order_completes_and_shuts_down() {
    let (mut rt, log) = booted();
    traces(&mut rt);
    let q = gid(START_QUEST);
    assert!(rt.set_stage(q, 10));
    assert!(rt.set_stage(q, 20));
    // Already done (no repeated stages) and unknown stages are refused.
    assert!(!rt.set_stage(q, 10));
    assert!(!rt.set_stage(q, 99));
    rt.run_ops(1_000_000);
    assert_eq!(traces(&mut rt), ["stage 10", "stage 20"]);
    assert_eq!(rt.global(gid(GLOB)), Some(3.0));
    let s = rt.quest(q).expect("state");
    assert!(s.completed);
    assert!(
        !s.running,
        "the shut-down stage stops the quest after its fragment"
    );
    assert_eq!(s.stage, 20);
    assert_eq!(rt.alias_ref(q, 0), None, "stopping clears aliases");
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}

#[test]
fn reference_natives_enable_state_positions_and_forms() {
    let (mut rt, _log) = booted();
    let r = |l| obj(l, "ObjectReference");
    assert!(matches!(
        call(&mut rt, r(LEVER), "IsDisabled", vec![]),
        Value::Bool(true)
    ));
    // Enable children follow the parent (or its opposite).
    assert!(rt.is_disabled(gid(CHILD)));
    assert!(!rt.is_disabled(gid(OPPOSITE_CHILD)));
    call(&mut rt, r(LEVER), "Enable", vec![Value::Bool(false)]);
    assert!(!rt.is_disabled(gid(LEVER)));
    assert!(!rt.is_disabled(gid(CHILD)));
    assert!(rt.is_disabled(gid(OPPOSITE_CHILD)));
    // A child with an enable parent cannot be toggled on its own.
    call(&mut rt, r(CHILD), "Disable", vec![Value::Bool(false)]);
    assert!(!rt.is_disabled(gid(CHILD)));

    assert!(matches!(
        call(&mut rt, r(LEVER), "IsActivationBlocked", vec![]),
        Value::Bool(false)
    ));
    call(
        &mut rt,
        r(LEVER),
        "BlockActivation",
        vec![Value::Bool(true)],
    );
    assert!(matches!(
        call(&mut rt, r(LEVER), "IsActivationBlocked", vec![]),
        Value::Bool(true)
    ));

    let x = call(&mut rt, r(MARKER), "GetPositionX", vec![]);
    assert!(matches!(x, Value::Float(v) if v == 10.0));
    let a = call(&mut rt, r(MARKER), "GetAngleZ", vec![]);
    assert!(
        matches!(a, Value::Float(v) if (v - 90.0).abs() < 1e-3),
        "{a:?}"
    );
    call(
        &mut rt,
        r(MARKER),
        "SetPosition",
        vec![Value::Float(1.0), Value::Float(2.0), Value::Float(3.0)],
    );
    assert_eq!(rt.position(gid(MARKER)), Some([1.0, 2.0, 3.0]));
    call(
        &mut rt,
        r(LEVER),
        "MoveTo",
        vec![
            Value::Object(obj(BOSS, "Actor")),
            Value::Float(0.0),
            Value::Float(0.0),
            Value::Float(5.0),
            Value::Bool(true),
        ],
    );
    assert_eq!(rt.position(gid(LEVER)), Some([100.0, 0.0, 5.0]));

    let id = call(&mut rt, r(MARKER), "GetFormID", vec![]);
    assert!(matches!(id, Value::Int(0xA01)));
    let base = call(&mut rt, r(MARKER), "GetBaseObject", vec![]);
    assert_eq!(as_obj(&base), Some(form_handle(gid(MARKER_BASE))));
    let player = call_static(&mut rt, "Game", "GetPlayer", vec![]);
    match &player {
        Value::Object(o) => {
            assert_eq!(o.handle, form_handle(rt.player()));
            assert_eq!(&*o.class, "Actor");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn quest_natives_start_stop_stages_and_objectives() {
    let (mut rt, log) = booted();
    traces(&mut rt);
    let later = obj(LATER_QUEST, "Quest");
    assert!(matches!(
        call(&mut rt, later.clone(), "IsRunning", vec![]),
        Value::Bool(false)
    ));
    assert!(matches!(
        call(&mut rt, later.clone(), "Start", vec![]),
        Value::Bool(true)
    ));
    assert!(matches!(
        call(&mut rt, later.clone(), "IsRunning", vec![]),
        Value::Bool(true)
    ));
    // Starting a quest resets its scripts: OnInit runs again.
    assert_eq!(traces(&mut rt), ["later init"]);
    assert!(matches!(
        call(&mut rt, later.clone(), "SetStage", vec![Value::Int(5)]),
        Value::Bool(true)
    ));
    assert!(matches!(
        call(&mut rt, later.clone(), "GetCurrentStageID", vec![]),
        Value::Int(5)
    ));
    assert!(matches!(
        call(&mut rt, later.clone(), "IsStageDone", vec![Value::Int(5)]),
        Value::Bool(true)
    ));
    call(&mut rt, later.clone(), "Stop", vec![]);
    assert!(matches!(
        call(&mut rt, later.clone(), "IsRunning", vec![]),
        Value::Bool(false)
    ));

    let start = obj(START_QUEST, "Quest");
    call(
        &mut rt,
        start.clone(),
        "SetObjectiveCompleted",
        vec![Value::Int(10), Value::Bool(true)],
    );
    assert!(matches!(
        call(
            &mut rt,
            start.clone(),
            "IsObjectiveCompleted",
            vec![Value::Int(10)]
        ),
        Value::Bool(true)
    ));
    call(
        &mut rt,
        start.clone(),
        "SetObjectiveFailed",
        vec![Value::Int(10), Value::Bool(true)],
    );
    assert!(rt.quest(gid(START_QUEST)).expect("state").objectives[&10].failed);
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());

    // Setting a stage on a stopped quest starts it.
    let s = rt
        .vm_mut()
        .call_method(later, "SetStage", vec![Value::Int(5)]);
    rt.run_ops(1_000_000);
    rt.vm_mut().take_result(s);
    assert!(rt.quest(gid(LATER_QUEST)).expect("state").running);
}

#[test]
fn alias_natives_fill_clear_and_owner() {
    let (mut rt, _log) = booted();
    let quest = obj(START_QUEST, "Quest");
    let alias = call(&mut rt, quest, "GetAlias", vec![Value::Int(0)]);
    let Value::Object(alias) = alias else {
        panic!("{alias:?}")
    };
    let alias = ObjRef::new(alias.handle, "ReferenceAlias");
    let r = call(&mut rt, alias.clone(), "GetReference", vec![]);
    assert_eq!(as_obj(&r), Some(form_handle(gid(MARKER))));
    let owner = call(&mut rt, alias.clone(), "GetOwningQuest", vec![]);
    assert_eq!(as_obj(&owner), Some(form_handle(gid(START_QUEST))));
    assert!(
        matches!(call(&mut rt, alias.clone(), "GetName", vec![]), Value::String(s) if &*s == "Marker")
    );
    assert!(matches!(
        call(&mut rt, alias.clone(), "GetID", vec![]),
        Value::Int(0)
    ));
    call(
        &mut rt,
        alias.clone(),
        "ForceRefTo",
        vec![Value::Object(obj(BOSS, "Actor"))],
    );
    let r = call(&mut rt, alias.clone(), "GetReference", vec![]);
    match &r {
        Value::Object(o) => {
            assert_eq!(o.handle, form_handle(gid(BOSS)));
            assert_eq!(&*o.class, "Actor");
        }
        other => panic!("{other:?}"),
    }
    call(&mut rt, alias.clone(), "Clear", vec![]);
    assert!(matches!(
        call(&mut rt, alias, "GetReference", vec![]),
        Value::None
    ));
    assert_eq!(rt.alias_ref(gid(START_QUEST), 0), None);
}

#[test]
fn globals_and_debug_messages() {
    let (mut rt, _log) = booted();
    rt.take_messages();
    let g = obj(GLOB, "GlobalVariable");
    assert!(matches!(call(&mut rt, g.clone(), "GetValue", vec![]), Value::Float(v) if v == 1.5));
    call(&mut rt, g, "SetValue", vec![Value::Float(2.0)]);
    assert_eq!(rt.global(gid(GLOB)), Some(2.0));
    call_static(&mut rt, "Debug", "Notification", vec![Value::from("hi")]);
    call_static(&mut rt, "Debug", "MessageBox", vec![Value::from("box")]);
    call_static(
        &mut rt,
        "Debug",
        "Trace",
        vec![Value::from("t"), Value::Int(2)],
    );
    let open = call_static(&mut rt, "Debug", "OpenUserLog", vec![Value::from("mine")]);
    assert!(matches!(open, Value::Bool(true)));
    let again = call_static(&mut rt, "Debug", "OpenUserLog", vec![Value::from("MINE")]);
    assert!(matches!(again, Value::Bool(false)), "already open");
    let args = vec![Value::from("mine"), Value::from("u"), Value::Int(1)];
    let r = call_static(&mut rt, "Debug", "TraceUser", args);
    assert!(matches!(r, Value::Bool(true)));
    let args = vec![Value::from("other"), Value::from("x"), Value::Int(0)];
    let r = call_static(&mut rt, "Debug", "TraceUser", args);
    assert!(matches!(r, Value::Bool(false)), "not open");
    call_static(&mut rt, "Debug", "CloseUserLog", vec![Value::from("mine")]);
    assert_eq!(
        rt.take_messages(),
        [
            Message::Notification("hi".into()),
            Message::MessageBox("box".into()),
            Message::Trace {
                text: "t".into(),
                severity: 2
            },
            Message::UserTrace {
                log: "mine".into(),
                text: "u".into(),
                severity: 1
            },
        ]
    );
}

#[test]
fn unbound_natives_are_counted_by_name() {
    let (mut rt, log) = booted();
    call_static(&mut rt, "Caller", "CallUnbound", vec![]);
    call_static(&mut rt, "Caller", "CallUnbound", vec![]);
    let s = summarize_log(&log.entries());
    assert_eq!(s.errors, 2);
    assert_eq!(s.unbound_natives.get("Utility.Unbound"), Some(&2));

    let synthetic = [LogEntry {
        severity: Severity::Warning,
        message: "w".into(),
        stack: vec![],
    }];
    let s = summarize_log(&synthetic);
    assert_eq!((s.errors, s.warnings), (0, 1));
}

#[test]
fn natives_on_wrong_objects_log_errors_instead_of_panicking() {
    let (mut rt, log) = booted();
    // A quest seen as a reference, and an unknown form.
    call(
        &mut rt,
        obj(START_QUEST, "ObjectReference"),
        "Enable",
        vec![Value::Bool(false)],
    );
    let v = call(&mut rt, obj(0x7777, "GlobalVariable"), "GetValue", vec![]);
    assert!(matches!(v, Value::None));
    assert_eq!(summarize_log(&log.entries()).errors, 2, "{}", log.text());
}

#[test]
fn get_form_and_keywords() {
    let (mut rt, log) = booted();
    let m = call_static(&mut rt, "Game", "GetForm", vec![Value::Int(MARKER as i32)]);
    match &m {
        Value::Object(o) => {
            assert_eq!(o.handle, form_handle(gid(MARKER)));
            assert_eq!(&*o.class, "ObjectReference");
        }
        other => panic!("{other:?}"),
    }
    let none = call_static(&mut rt, "Game", "GetForm", vec![Value::Int(0x7777)]);
    assert!(matches!(none, Value::None));
    let kw = || vec![Value::Object(obj(KEYWORD, "Keyword"))];
    // A reference has its base object's keywords.
    let has = |rt: &mut Runtime, l: u32| call(rt, obj(l, "Form"), "HasKeyword", kw());
    assert!(matches!(has(&mut rt, MARKER), Value::Bool(true)));
    assert!(matches!(has(&mut rt, MARKER_BASE), Value::Bool(true)));
    assert!(matches!(has(&mut rt, LEVER), Value::Bool(false)));
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}

#[test]
fn update_registrations_send_on_update() {
    let (mut rt, log) = booted();
    traces(&mut rt);
    // The registration is the object's: RefExtra on the same reference
    // gets the updates LeverScript asks for (CK wiki "OnUpdate - Form").
    let lever = || obj(LEVER, "LeverScript");
    let step = |rt: &mut Runtime, secs: f64, hours: f64| {
        rt.advance_time(Duration::from_secs_f64(secs), false, hours);
        rt.run_ops(100_000);
    };
    call(
        &mut rt,
        lever(),
        "RegisterForSingleUpdate",
        vec![Value::Float(0.5)],
    );
    step(&mut rt, 0.4, 0.0);
    assert!(traces(&mut rt).is_empty());
    step(&mut rt, 0.2, 0.0);
    assert_eq!(traces(&mut rt), ["lever update", "extra update"]);
    step(&mut rt, 2.0, 0.0);
    assert!(traces(&mut rt).is_empty(), "single updates fire once");

    call(
        &mut rt,
        lever(),
        "RegisterForUpdate",
        vec![Value::Float(1.0)],
    );
    step(&mut rt, 1.0, 0.0);
    step(&mut rt, 1.0, 0.0);
    assert_eq!(
        traces(&mut rt),
        [
            "lever update",
            "extra update",
            "lever update",
            "extra update"
        ]
    );
    // Menu time does not count for real-time updates.
    rt.advance_time(Duration::from_secs(5), true, 0.0);
    rt.run_ops(100_000);
    assert!(traces(&mut rt).is_empty());
    call(&mut rt, lever(), "UnregisterForUpdate", vec![]);
    step(&mut rt, 3.0, 0.0);
    assert!(traces(&mut rt).is_empty());

    call(
        &mut rt,
        lever(),
        "RegisterForSingleUpdateGameTime",
        vec![Value::Float(2.0)],
    );
    step(&mut rt, 10.0, 1.0);
    assert!(traces(&mut rt).is_empty());
    step(&mut rt, 0.0, 1.5);
    assert_eq!(traces(&mut rt), ["lever game time"]);
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}

#[test]
fn a_reference_can_remove_the_script_its_base_carries() {
    let (rt, log) = booted();
    let attached = rt.attached_handles();
    assert!(attached.contains(&form_handle(gid(LEVER))));
    assert!(
        !attached.contains(&form_handle(gid(BARE_LEVER))),
        "removed base script must not attach"
    );
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}

#[test]
fn only_the_log_entries_whose_conditions_pass_give_flags_and_fragments() {
    let (mut rt, log) = booted();
    traces(&mut rt);
    assert!(rt.set_stage(gid(LATER_QUEST), 5));
    rt.run_ops(100_000);
    let t = traces(&mut rt);
    assert!(t.contains(&"later stage 5".to_owned()), "{t:?}");
    let q = rt.quest(gid(LATER_QUEST)).expect("quest");
    // Entry 2 completes; entry 1 (fail) was skipped.
    assert!(q.completed && !q.failed);
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}

#[test]
fn run_once_quests_do_not_restart_and_repeated_stages_can_run_again() {
    let (mut rt, _log) = booted();
    let q = gid(ONCE_QUEST);
    let obj_q = || obj(ONCE_QUEST, "Quest");
    assert!(matches!(
        call(&mut rt, obj_q(), "Start", vec![]),
        Value::Bool(true)
    ));
    // Allow-repeated-stages: stage 10 can be set twice.
    assert!(rt.set_stage(q, 10));
    assert!(rt.set_stage(q, 10));
    call(&mut rt, obj_q(), "Stop", vec![]);
    assert!(!rt.quest(q).expect("state").running);
    assert!(matches!(
        call(&mut rt, obj_q(), "Start", vec![]),
        Value::Bool(false)
    ));
    assert!(!rt.quest(q).expect("state").running);
    // A quest without the flag refuses a stage it already did.
    assert!(rt.set_stage(gid(START_QUEST), 10));
    assert!(!rt.set_stage(gid(START_QUEST), 10));
}

#[test]
fn vmad_forms_resolve_through_masters_and_light_plugins() {
    let world = world_of(vec![("Test.esm", plugin()), ("Light.esp", light_plugin())]);
    let light = GlobalFormId::new(1, 0x800);
    let def = QuestDef::load(&world, light)
        .expect("decodes")
        .expect("is a quest");
    let props = &def.scripts[0].properties;
    assert_eq!(
        props[0],
        ("Marker".to_owned(), PropValue::Form(gid(MARKER)))
    );
    assert_eq!(
        props[1],
        (
            "Own".to_owned(),
            PropValue::Alias {
                quest: light,
                id: 0
            }
        )
    );
    // The vanilla id of a light plugin's form is FE, the light index and
    // the local id.
    let (mut rt, _log) = runtime_over(world);
    let raw = i32::from_le_bytes(0xFE00_0800u32.to_le_bytes());
    let got = call_static(&mut rt, "Game", "GetForm", vec![Value::Int(raw)]);
    assert_eq!(as_obj(&got), Some(form_handle(light)));
}

#[test]
fn register_for_update_with_zero_interval_unregisters() {
    let (mut rt, log) = booted();
    traces(&mut rt);
    let lever = || obj(LEVER, "LeverScript");
    call(
        &mut rt,
        lever(),
        "RegisterForUpdate",
        vec![Value::Float(1.0)],
    );
    call(
        &mut rt,
        lever(),
        "RegisterForUpdate",
        vec![Value::Float(0.0)],
    );
    for _ in 0..3 {
        rt.advance_time(Duration::from_secs(1), false, 0.0);
        rt.run_ops(100_000);
    }
    assert!(traces(&mut rt).is_empty());
    assert_eq!(summarize_log(&log.entries()).errors, 0, "{}", log.text());
}

#[test]
fn messages_are_capped_and_drops_counted() {
    let (mut rt, _log) = booted();
    traces(&mut rt);
    let n = i32::try_from(MAX_MESSAGES + 5).expect("fits");
    call_static(&mut rt, "Spammer", "Spam", vec![Value::Int(n)]);
    let kept = rt.take_messages();
    assert_eq!(kept.len(), MAX_MESSAGES);
    assert_eq!(rt.messages_dropped(), 5);
}

#[test]
fn user_logs_are_capped() {
    let (mut rt, _log) = booted();
    let open = |rt: &mut Runtime, name: String| {
        call_static(rt, "Debug", "OpenUserLog", vec![Value::String(name.into())])
    };
    for i in 0..MAX_USER_LOGS {
        assert!(matches!(
            open(&mut rt, format!("log{i}")),
            Value::Bool(true)
        ));
    }
    assert!(matches!(
        open(&mut rt, "one more".to_owned()),
        Value::Bool(false)
    ));
}

#[test]
fn the_player_is_found_through_skyrim_esm_position() {
    let world = world_of(vec![
        ("First.esm", tes4(1, 0, &[], None)),
        ("Skyrim.esm", plugin()),
    ]);
    let (mut rt, _log) = runtime_over(world);
    let player = GlobalFormId::new(1, 0x14);
    assert_eq!(rt.player(), player);
    let got = call_static(&mut rt, "Game", "GetPlayer", vec![]);
    assert_eq!(as_obj(&got), Some(form_handle(player)));
}

/// An actor held by an essential alias survives `Kill` while the alias
/// holds it, and dies of it once cleared.
#[test]
fn an_essential_alias_keeps_its_actor_alive() {
    let (mut rt, _log) = booted();
    assert_eq!(rt.alias_ref(gid(START_QUEST), 1), Some(gid(BOSS)));
    let boss = obj(BOSS, "Actor");
    call(&mut rt, boss.clone(), "Kill", vec![Value::None]);
    assert!(!rt.is_dead(gid(BOSS)), "essential through the alias");
    let alias = call(
        &mut rt,
        obj(START_QUEST, "Quest"),
        "GetAlias",
        vec![Value::Int(1)],
    );
    let Value::Object(alias) = alias else {
        panic!("{alias:?}")
    };
    call(
        &mut rt,
        ObjRef::new(alias.handle, "ReferenceAlias"),
        "Clear",
        vec![],
    );
    call(&mut rt, boss, "Kill", vec![Value::None]);
    assert!(rt.is_dead(gid(BOSS)));
}

/// The journal's side of a quest: the log entries reached, in the order
/// reached, and whether it is tracked.
#[test]
fn a_quests_log_entries_are_kept_in_order_and_a_quest_is_tracked_by_choice() {
    let (mut rt, _) = runtime();
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    let q = gid(START_QUEST);
    let log = |rt: &Runtime| {
        let quests = rt.journal_quests();
        let (_, status) = quests.iter().find(|(id, _)| *id == q).expect("listed");
        status.log.clone()
    };
    assert_eq!(log(&rt), [(0, 0)]);
    assert!(rt.set_stage(q, 10));
    rt.run_ops(1_000_000);
    assert_eq!(log(&rt), [(0, 0), (10, 0)]);
    assert!(
        rt.journal_quests()
            .iter()
            .all(|(id, _)| *id != gid(LATER_QUEST)),
        "a quest never started is not listed"
    );
    assert!(rt.set_quest_active(q, true));
    assert!(rt.quest(q).expect("state").active);
    assert!(!rt.set_quest_active(q, false));
    assert!(!rt.set_quest_active(gid(LATER_QUEST), true));
}

#[test]
fn tracked_quests_have_the_targets_of_their_open_objectives() {
    let (mut rt, _) = booted();
    let q = gid(START_QUEST);
    let quest = obj(START_QUEST, "Quest");
    let targets = |rt: &mut Runtime| {
        let all = rt.quest_targets();
        all.iter()
            .map(|t| (t.reference, t.ignores_locks))
            .collect::<Vec<_>>()
    };
    let show = |rt: &mut Runtime, name: &str| {
        call(rt, quest.clone(), name, vec![Value::Int(10), true.into()]);
    };
    show(&mut rt, "SetObjectiveDisplayed");
    // Followed since its start-up stage showed the objective.
    assert!(!rt.set_quest_active(q, false));
    assert_eq!(targets(&mut rt), [], "not tracked");
    assert_eq!(rt.objective_targets(q, 10).len(), 1, "tracked or not");
    assert_eq!(rt.objective_targets(q, 11), []);
    assert!(rt.set_quest_active(q, true));
    let (marker, boss) = ((gid(MARKER), false), (gid(BOSS), true));
    assert_eq!(targets(&mut rt), [boss], "the marker starts disabled");
    assert!(rt.set_disabled(gid(MARKER), false));
    assert_eq!(targets(&mut rt), [marker, boss]);
    assert!(rt.set_disabled(gid(BOSS), true));
    assert_eq!(targets(&mut rt), [marker], "disabled");
    assert!(rt.set_disabled(gid(BOSS), false));
    assert!(rt.set_stage(q, 10));
    rt.run_ops(1_000_000);
    assert_eq!(targets(&mut rt), [boss], "a condition fails");
    show(&mut rt, "SetObjectiveCompleted");
    assert_eq!(targets(&mut rt), [], "done");
}

#[test]
fn the_log_takes_the_passing_entry_that_has_a_text() {
    let (mut rt, _) = booted();
    let q = gid(ONCE_QUEST);
    rt.start_quest(q);
    assert!(rt.set_stage(q, 10));
    assert!(rt.set_stage(q, 20));
    rt.run_ops(1_000_000);
    // Stage 10 has no text anywhere: its entry is kept as it was.
    assert_eq!(rt.quest(q).expect("state").log, [(10, 0), (20, 2)]);
}

fn mine(rt: &Runtime) -> Option<i32> {
    rt.vm()
        .get_variable(form_handle(gid(LATER_QUEST)), "LaterScript", "::Mine_var")
        .map(|v| v.to_int())
}

#[test]
fn what_is_written_after_start_stays() {
    for call in ["Go", "Stage"] {
        let (mut rt, _log) = booted();
        let quest = Value::Object(obj(LATER_QUEST, "LaterScript"));
        call_static(&mut rt, "Starter", call, vec![quest]);
        assert_eq!(mine(&rt), Some(5), "{call}");
    }
}

/// A script that starts its own stopped quest goes on in the instance it
/// runs in, reset, as `Survival_NeedBase.StartNeed` does.
#[test]
fn a_quest_script_that_starts_its_own_quest_goes_on_reset() {
    let (mut rt, _log) = booted();
    rt.vm_mut().set_variable(
        form_handle(gid(LATER_QUEST)),
        "LaterScript",
        "::Mine_var",
        Value::Int(100),
    );
    call(
        &mut rt,
        obj(LATER_QUEST, "LaterScript"),
        "StartSelf",
        vec![],
    );
    assert!(rt.quest(gid(LATER_QUEST)).expect("state").running);
    assert_eq!(mine(&rt), Some(5));
}

/// Saved after any number of instructions, the caller still writes after
/// the reset: no save point finds it waiting for the start.
#[test]
fn a_load_between_start_and_the_write_keeps_the_write() {
    for ops in 1..6 {
        let (mut rt, _log) = booted();
        let quest = Value::Object(obj(LATER_QUEST, "LaterScript"));
        rt.vm_mut()
            .call_static("Starter", "Go", vec![quest])
            .expect("starter");
        rt.run_ops(ops);
        let snap = rt.snapshot();
        let (mut loaded, _log) = runtime();
        loaded.restore(&snap);
        loaded.run_ops(1_000_000);
        assert_eq!(mine(&loaded), Some(5), "saved after {ops}");
    }
}

#[test]
fn get_stage_stays_at_the_highest_stage_done() {
    let (mut rt, _log) = booted();
    let q = gid(START_QUEST);
    assert!(rt.set_stage(q, 20));
    // A lower stage runs and is done, and the quest stays where it was.
    assert!(rt.set_stage(q, 10));
    let s = rt.quest(q).expect("state");
    assert_eq!(s.stage, 20);
    assert!(s.stages_done.contains(&10), "{:?}", s.stages_done);
}

/// A job taken again (as `TGRNT` is) starts at its first stages, not at
/// the one the last run ended with; a save keeps where it is.
#[test]
fn a_repeatable_quest_started_again_counts_its_stage_afresh() {
    let q = gid(0xD10);
    let mut body = [
        sub(b"EDID", &zstr("Job")),
        sub(
            b"DNAM",
            &dnam(sky_records::quest::QUEST_ALLOW_REPEATED_STAGES),
        ),
    ]
    .concat();
    for stage in [10, 50, 200] {
        body.extend(sub(b"INDX", &indx(stage, 0)));
    }
    let mut file = tes4(1, 0, &[], None);
    file.extend(group(*b"QUST", 0, &record(b"QUST", 0, 0xD10, &body)));
    let world = world_of(vec![("Test.esm", file)]);
    let new = || {
        Runtime::new(
            world.clone(),
            sky_papyrus::MemorySource::default(),
            sky_papyrus::MemoryLog::default(),
        )
    };
    let stage = |rt: &Runtime| rt.quest(q).expect("state").stage;
    let mut rt = new();
    for run in 0..2 {
        assert!(rt.start_quest(q));
        assert_eq!(stage(&rt), 0, "run {run}");
        assert!(rt.set_stage(q, 50) && rt.set_stage(q, 10));
        assert_eq!(stage(&rt), 50, "run {run}");
        let mut loaded = new();
        loaded.restore(&rt.snapshot());
        assert!(loaded.set_stage(q, 10));
        assert_eq!(stage(&loaded), 50, "run {run}, loaded");
        assert!(rt.set_stage(q, 200));
        rt.stop_quest(q);
        assert_eq!(stage(&rt), 200, "run {run}, stopped");
    }
}
