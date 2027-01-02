//! Inheritance, states, events, latent natives, scheduling and limits.

use sky_papyrus::testutil::*;
use sky_papyrus::{ArrayRef, Handle, LinkError, NativeResult, ObjRef, StackStatus, Value, Vm};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// `Rec.Note(String)`: a global native appending to a shared list.
fn recorder() -> Script {
    Script::new("Rec").func(
        "",
        "Note",
        Func::new("None")
            .params(&[("s", "String")])
            .native()
            .global(),
    )
}

fn install_recorder(vm: &mut Vm) -> Arc<Mutex<Vec<String>>> {
    let notes = Arc::new(Mutex::new(Vec::new()));
    let n = notes.clone();
    vm.register_native("Rec", "Note", move |c| {
        n.lock().unwrap().push(c.args[0].to_pstring());
        NativeResult::Return(Value::None)
    });
    notes
}

fn note(s: &str) -> String {
    format!("CallStatic Rec Note ::NoneVar \"{s}\"")
}

fn nl() -> [(&'static str, &'static str); 1] {
    [("::NoneVar", "None")]
}

fn method(code: &str) -> Func {
    Func::new("None").locals(&nl()).code(code)
}

#[test]
fn inheritance_virtual_dispatch_parent_calls_and_private_variables() {
    let parent = Script::new("Parent")
        .var("x", "Int", "1")
        .func("", "Who", method(&note("parent")))
        .func(
            "",
            "Run",
            Func::new("Int")
                .locals(&[("::NoneVar", "None")])
                .code("CallMethod Who self ::NoneVar\nReturn x"),
        );
    let child = Script::new("Child")
        .extends("parent")
        .var("x", "Int", "2")
        .func(
            "",
            "Who",
            method(&format!("{}\nCallParent Who ::NoneVar", note("child"))),
        )
        .func("", "ChildX", Func::new("Int").code("Return x"));
    let (mut vm, log) = vm_with(&[parent, child, recorder()]);
    let notes = install_recorder(&mut vm);
    let me = vm.attach(Handle(1), "Child").expect("attach");
    let a = vm.call_method(me.clone(), "Run", vec![]);
    let b = vm.call_method(me, "ChildX", vec![]);
    vm.run_ops(10_000);
    assert!(
        matches!(vm.take_result(a), Some(Value::Int(1))),
        "{}",
        log.text()
    );
    assert!(matches!(vm.take_result(b), Some(Value::Int(2))));
    assert_eq!(*notes.lock().unwrap(), ["child", "parent"]);
    assert_eq!(vm.parent_of("CHILD").as_deref(), Some("Parent"));
}

fn stateful() -> Script {
    Script::new("S")
        .auto_state("Idle")
        .with_state_functions()
        .func("", "onBeginState", method(""))
        .func("", "onEndState", method(""))
        .func("", "Hello", method(&note("empty hello")))
        .func("", "Only", method(&note("only empty")))
        .func("Idle", "Hello", method(&note("idle hello")))
        .func("Idle", "onEndState", method(&note("end idle")))
        .func("Busy", "onBeginState", method(&note("begin busy")))
        .func("Busy", "Hello", method(&note("busy hello")))
        .func(
            "",
            "Switch",
            method(&format!(
                "{}\nCallMethod GotoState self ::NoneVar \"Busy\"\n{}",
                note("before"),
                note("after")
            )),
        )
}

#[test]
fn states_auto_state_goto_ordering_and_fallback() {
    let (mut vm, log) = vm_with(&[stateful(), recorder()]);
    let notes = install_recorder(&mut vm);
    let me = vm.attach(Handle(1), "S").expect("attach");
    assert_eq!(vm.state_of(Handle(1), "S").as_deref(), Some("Idle"));
    for f in ["Hello", "Only", "Switch", "Hello"] {
        vm.call_method(me.clone(), f, vec![]);
        vm.run_ops(10_000);
    }
    assert_eq!(
        *notes.lock().unwrap(),
        [
            "idle hello",
            "only empty",
            "before",
            "end idle",
            "begin busy",
            "after",
            "busy hello"
        ],
        "{}",
        log.text()
    );
    assert_eq!(vm.state_of(Handle(1), "s").as_deref(), Some("Busy"));
}

#[test]
fn parent_state_functions_apply_to_children() {
    let parent = stateful();
    let child = Script::new("Kid")
        .extends("S")
        .func("", "Only", method(&note("kid only")));
    let (mut vm, _log) = vm_with(&[parent, child, recorder()]);
    let notes = install_recorder(&mut vm);
    let me = vm.attach(Handle(1), "Kid").expect("attach");
    vm.call_method(me.clone(), "Hello", vec![]);
    vm.call_method(me, "Only", vec![]);
    vm.run_ops(10_000);
    assert_eq!(*notes.lock().unwrap(), ["idle hello", "kid only"]);
}

#[test]
fn events_go_to_every_attached_script_in_state_aware_dispatch() {
    let a = Script::new("A").with_state_functions().func(
        "",
        "OnPing",
        Func::new("None")
            .params(&[("n", "Int")])
            .locals(&nl())
            .code("CallStatic Rec Note ::NoneVar n"),
    );
    let b = Script::new("B")
        .auto_state("Waiting")
        .with_state_functions()
        .func("Ready", "OnPing", method(&note("b ready")));
    let (mut vm, _log) = vm_with(&[a, b, recorder()]);
    let notes = install_recorder(&mut vm);
    vm.attach(Handle(9), "A").expect("attach");
    let bref = vm.attach(Handle(9), "B").expect("attach");
    assert_eq!(vm.send_event(Handle(9), "onping", vec![Value::Int(1)]), 2);
    vm.run_ops(10_000);
    vm.call_method(bref, "GotoState", vec![Value::from("Ready")]);
    vm.run_ops(10_000);
    assert_eq!(vm.send_event(Handle(9), "OnPing", vec![Value::Int(2)]), 2);
    assert_eq!(vm.send_event(Handle(77), "OnPing", vec![]), 0);
    vm.run_ops(10_000);
    assert_eq!(*notes.lock().unwrap(), ["1", "2", "b ready"]);
}

#[test]
fn latent_native_suspends_until_resumed() {
    let s = Script::new("L")
        .func("", "Ask", Func::new("Int").native().global())
        .func(
            "",
            "Run",
            Func::new("Int")
                .locals(&[("r", "Int")])
                .code("CallStatic L Ask r\nIAdd r r 1\nReturn r")
                .global(),
        );
    let (mut vm, _log) = vm_with(&[s]);
    vm.register_native("L", "Ask", |_| NativeResult::Suspend);
    let id = vm.call_static("L", "Run", vec![]).expect("call");
    vm.run_ops(1000);
    assert_eq!(vm.stack_status(id), Some(StackStatus::Suspended));
    assert!(vm.take_result(id).is_none());
    assert!(vm.resume(id, Value::Int(41)));
    assert!(!vm.resume(id, Value::Int(0)), "not suspended any more");
    vm.run_ops(1000);
    assert!(matches!(vm.take_result(id), Some(Value::Int(42))));
}

#[test]
fn utility_waits_use_the_documented_clocks() {
    let utility = Script::new("Utility")
        .func(
            "",
            "Wait",
            Func::new("None")
                .params(&[("s", "Float")])
                .native()
                .global(),
        )
        .func(
            "",
            "WaitMenuMode",
            Func::new("None")
                .params(&[("s", "Float")])
                .native()
                .global(),
        )
        .func(
            "",
            "WaitGameTime",
            Func::new("None")
                .params(&[("h", "Float")])
                .native()
                .global(),
        );
    let w = |name: &str, arg: &str| {
        Func::new("Int")
            .locals(&nl())
            .code(&format!(
                "CallStatic Utility {name} ::NoneVar {arg}\nReturn 1"
            ))
            .global()
    };
    let s = Script::new("W")
        .func("", "A", w("Wait", "2.0"))
        .func("", "B", w("WaitMenuMode", "2.0"))
        .func("", "C", w("WaitGameTime", "1.0"));
    let (mut vm, _log) = vm_with(&[utility, s]);
    let a = vm.call_static("W", "A", vec![]).expect("a");
    let b = vm.call_static("W", "B", vec![]).expect("b");
    let c = vm.call_static("W", "C", vec![]).expect("c");
    vm.run_ops(1000);
    for id in [a, b, c] {
        assert_eq!(vm.stack_status(id), Some(StackStatus::Waiting));
    }
    // 3 real seconds in menu mode: only WaitMenuMode counts them.
    vm.advance_time(Duration::from_secs(3), true, 0.0);
    vm.run_ops(1000);
    assert_eq!(vm.stack_status(a), Some(StackStatus::Waiting));
    assert!(vm.take_result(b).is_some());
    // 2 seconds out of menus: Wait finishes; game time has not moved.
    vm.advance_time(Duration::from_secs(2), false, 0.5);
    vm.run_ops(1000);
    assert!(vm.take_result(a).is_some());
    assert_eq!(vm.stack_status(c), Some(StackStatus::Waiting));
    vm.advance_time(Duration::ZERO, false, 0.5);
    vm.run_ops(1000);
    assert!(vm.take_result(c).is_some());
}

#[test]
fn is_in_menu_mode_follows_the_last_advance() {
    let utility =
        Script::new("Utility").func("", "IsInMenuMode", Func::new("Bool").native().global());
    let s = Script::new("M").func(
        "",
        "F",
        Func::new("Bool")
            .locals(&[("b", "Bool")])
            .code("CallStatic Utility IsInMenuMode b\nReturn b")
            .global(),
    );
    let (mut vm, _log) = vm_with(&[utility, s]);
    let ask = |vm: &mut Vm| {
        let id = vm.call_static("M", "F", vec![]).expect("call");
        vm.run_ops(1000);
        vm.take_result(id)
    };
    assert!(matches!(ask(&mut vm), Some(Value::Bool(false))));
    vm.advance_time(Duration::ZERO, true, 0.0);
    assert!(matches!(ask(&mut vm), Some(Value::Bool(true))));
    vm.advance_time(Duration::ZERO, false, 0.0);
    assert!(matches!(ask(&mut vm), Some(Value::Bool(false))));
}

fn counter_loop(var: &str) -> Func {
    Func::new("None").code(&format!("IAdd {var} {var} 1\nJmp -1"))
}

#[test]
fn scheduler_is_fair_across_stacks_and_respects_budgets() {
    let s = Script::new("F")
        .var("a", "Int", "0")
        .var("b", "Int", "0")
        .func("", "LoopA", counter_loop("a"))
        .func("", "LoopB", counter_loop("b"));
    let (mut vm, _log) = vm_with(&[s]);
    let x = vm.attach(Handle(1), "F").expect("attach");
    let y = vm.attach(Handle(2), "F").expect("attach");
    vm.call_method(x, "LoopA", vec![]);
    vm.call_method(y, "LoopB", vec![]);
    let stats = vm.run_ops(100_000);
    assert_eq!(stats.ops, 100_000);
    let a = vm
        .get_variable(Handle(1), "F", "a")
        .map(|v| v.to_int())
        .unwrap_or(0);
    let b = vm
        .get_variable(Handle(2), "F", "b")
        .map(|v| v.to_int())
        .unwrap_or(0);
    assert!(a > 20_000 && b > 20_000, "unfair: {a} vs {b}");
    assert!((a - b).abs() <= 1_000, "unfair: {a} vs {b}");
    // A frame's update stops at its deadline: with none left, nothing runs.
    assert_eq!(vm.update(Duration::ZERO).ops, 0);
    let stats = vm.update(Duration::from_millis(20));
    assert!(stats.ops > 0);
}

#[test]
fn runaway_loops_are_aborted_with_a_log() {
    let s = Script::new("R")
        .var("a", "Int", "0")
        .func("", "Spin", counter_loop("a"));
    let (mut vm, log) = vm_with(&[s]);
    vm.config_mut().runaway_ops = 5_000;
    let r = vm.attach(Handle(1), "R").expect("attach");
    let id = vm.call_method(r, "Spin", vec![]);
    vm.run_ops(100_000);
    assert_eq!(vm.stack_status(id), Some(StackStatus::Aborted));
    assert!(
        log.text().contains("error: Runaway script"),
        "{}",
        log.text()
    );
}

#[test]
fn stack_depth_limit_aborts_infinite_recursion() {
    let s = Script::new("D").func(
        "",
        "Down",
        Func::new("None")
            .locals(&nl())
            .code("CallMethod Down self ::NoneVar"),
    );
    let (mut vm, log) = vm_with(&[s]);
    vm.config_mut().max_stack_depth = 50;
    let d = vm.attach(Handle(1), "D").expect("attach");
    let id = vm.call_method(d, "Down", vec![]);
    vm.run_ops(100_000);
    assert_eq!(vm.stack_status(id), Some(StackStatus::Aborted));
    let text = log.text();
    assert!(text.contains("error: Stack overflow"), "{text}");
    assert!(
        text.contains("\t[D < (00000001)>].D.Down() - \"D.psc\" Line 1"),
        "{text}"
    );
}

#[test]
fn one_stack_at_a_time_inside_a_script_instance() {
    // OnA holds the instance for a long loop; OnB must not run in between.
    let s = Script::new("K")
        .var("busy", "Int", "0")
        .var("seen", "Int", "-1")
        .var("i", "Int", "0")
        .func(
            "",
            "OnA",
            Func::new("None").locals(&[("c", "Bool")]).code(
                "Assign busy 1\n\
                 IAdd i i 1\n\
                 CmpLt c i 2000\n\
                 JmpT c -2\n\
                 Assign busy 0",
            ),
        )
        .func("", "OnB", Func::new("None").code("Assign seen busy"));
    let (mut vm, _log) = vm_with(&[s]);
    vm.attach(Handle(1), "K").expect("attach");
    vm.send_event(Handle(1), "OnA", vec![]);
    vm.send_event(Handle(1), "OnB", vec![]);
    vm.run_ops(1_000_000);
    assert_eq!(
        vm.get_variable(Handle(1), "K", "seen").map(|v| v.to_int()),
        Some(0)
    );
}

#[test]
fn linking_errors_and_case_insensitive_names() {
    let orphan = Script::new("Orphan").extends("Nowhere");
    let a = Script::new("CycA").extends("CycB");
    let b = Script::new("CycB").extends("CycA");
    let ok = Script::new("Fine");
    let (mut vm, _log) = vm_with(&[orphan, a, b, ok]);
    assert!(matches!(
        vm.link("orphan"),
        Err(LinkError::MissingParent { .. })
    ));
    assert!(matches!(vm.link("CYCA"), Err(LinkError::Cycle { .. })));
    assert!(matches!(vm.link("nope"), Err(LinkError::NotFound(_))));
    vm.link("FINE").expect("link");
    assert!(vm.is_a("fine", "Fine"));
}

#[test]
fn same_inputs_same_outputs() {
    let run = || {
        let (mut vm, log) = vm_with(&[stateful(), recorder()]);
        let notes = install_recorder(&mut vm);
        let me = vm.attach(Handle(1), "S").expect("attach");
        for f in ["Hello", "Switch", "Hello", "Missing"] {
            vm.call_method(me.clone(), f, vec![]);
        }
        vm.run_ops(100_000);
        let n = notes.lock().unwrap().clone();
        (n, log.text())
    };
    assert_eq!(run(), run());
}

#[test]
fn default_budget_matches_the_original_ini_default() {
    // Papyrus INI: fUpdateBudgetMS defaults to 1.2 ms.
    assert_eq!(
        sky_papyrus::DEFAULT_UPDATE_BUDGET,
        Duration::from_micros(1200)
    );
}

#[test]
fn native_errors_are_logged_and_return_none() {
    let s = Script::new("E")
        .func("", "Boom", Func::new("Int").native().global())
        .func(
            "",
            "Run",
            Func::new("Int")
                .locals(&[("r", "Int")])
                .code("Assign r 3\nCallStatic E Boom r\nReturn r")
                .global(),
        );
    let (mut vm, log) = vm_with(&[s]);
    vm.register_native("E", "Boom", |_| NativeResult::Error("kaboom".into()));
    assert!(vm.is_native_bound("e", "BOOM"));
    let id = vm.call_static("E", "Run", vec![]).expect("call");
    vm.run_ops(1000);
    assert!(matches!(vm.take_result(id), Some(Value::None)));
    assert!(log.text().starts_with(
        "error: kaboom\nstack:\n\t<unknown self>.E.Boom() - \"<native>\" Line ?\n\t<unknown self>.E.Run() - \"E.psc\" Line 2"
    ), "{}", log.text());
}

#[test]
fn auto_state_on_begin_state_is_queued_on_attach() {
    let s = Script::new("A").auto_state("Start").func(
        "Start",
        "OnBeginState",
        method(&note("begin start")),
    );
    let (mut vm, _log) = vm_with(&[s, recorder()]);
    let notes = install_recorder(&mut vm);
    vm.attach(Handle(3), "A").expect("attach");
    vm.attach(Handle(3), "a")
        .expect("attaching twice is a no-op");
    vm.run_ops(1000);
    assert_eq!(*notes.lock().unwrap(), ["begin start"]);
}

#[test]
fn child_empty_state_beats_parent_state_function() {
    // UNVERIFIED rule pinned here: per class (child first), current state
    // then empty state, then the parent.
    let parent = Script::new("P")
        .auto_state("X")
        .func("X", "Who", method(&note("parent X")))
        .func("", "Who", method(&note("parent empty")));
    let child = Script::new("C2")
        .extends("P")
        .func("", "Who", method(&note("child empty")));
    let (mut vm, _log) = vm_with(&[parent, child, recorder()]);
    let notes = install_recorder(&mut vm);
    let me = vm.attach(Handle(1), "C2").expect("attach");
    vm.call_method(me, "Who", vec![]);
    vm.run_ops(1000);
    assert_eq!(*notes.lock().unwrap(), ["child empty"]);
}

#[test]
fn events_resolve_the_handler_when_the_stack_starts() {
    let s = Script::new("Q")
        .with_state_functions()
        .func(
            "",
            "OnSwitch",
            method("CallMethod GotoState self ::NoneVar \"On\""),
        )
        .func("", "OnPing", method(&note("empty ping")))
        .func("On", "OnPing", method(&note("on ping")));
    let (mut vm, _log) = vm_with(&[s, recorder()]);
    let notes = install_recorder(&mut vm);
    vm.attach(Handle(1), "Q").expect("attach");
    vm.send_event(Handle(1), "OnSwitch", vec![]);
    vm.send_event(Handle(1), "OnPing", vec![]);
    vm.run_ops(10_000);
    assert_eq!(*notes.lock().unwrap(), ["on ping"]);
}

#[test]
fn lock_blocked_stack_runs_when_the_holder_waits() {
    let utility = Script::new("Utility").func(
        "",
        "Wait",
        Func::new("None")
            .params(&[("s", "Float")])
            .native()
            .global(),
    );
    let s = Script::new("K")
        .var("busy", "Int", "0")
        .var("seen", "Int", "-1")
        .var("i", "Int", "0")
        .func(
            "",
            "OnA",
            Func::new("None")
                .locals(&[("c", "Bool"), ("::NoneVar", "None")])
                .code(
                    "Assign busy 1\n\
                 IAdd i i 1\n\
                 CmpLt c i 500\n\
                 JmpT c -2\n\
                 CallStatic Utility Wait ::NoneVar 5.0\n\
                 Assign busy 0",
                ),
        )
        .func("", "OnB", Func::new("None").code("Assign seen busy"));
    let (mut vm, _log) = vm_with(&[utility, s]);
    vm.attach(Handle(1), "K").expect("attach");
    vm.send_event(Handle(1), "OnA", vec![]);
    vm.send_event(Handle(1), "OnB", vec![]);
    vm.run_ops(100_000);
    assert_eq!(
        vm.get_variable(Handle(1), "K", "seen").map(|v| v.to_int()),
        Some(1)
    );
}

#[test]
fn wait_with_nan_or_negative_time_does_not_hang() {
    let utility = Script::new("Utility").func(
        "",
        "Wait",
        Func::new("None")
            .params(&[("s", "Float")])
            .native()
            .global(),
    );
    let s = Script::new("W").func(
        "",
        "F",
        Func::new("Int")
            .params(&[("t", "Float")])
            .locals(&nl())
            .code("CallStatic Utility Wait ::NoneVar t\nReturn 1")
            .global(),
    );
    let (mut vm, _log) = vm_with(&[utility, s]);
    for t in [f32::NAN, -3.0] {
        let id = vm
            .call_static("W", "F", vec![Value::Float(t)])
            .expect("call");
        vm.run_ops(100);
        vm.advance_time(Duration::ZERO, false, 0.0);
        vm.run_ops(100);
        assert!(vm.take_result(id).is_some(), "wait {t} hung");
    }
}

#[test]
fn run_ops_does_not_stop_early_while_stacks_are_runnable() {
    let utility = Script::new("Utility").func(
        "",
        "Wait",
        Func::new("None")
            .params(&[("s", "Float")])
            .native()
            .global(),
    );
    let (mut vm, _log) = vm_with(&[utility]);
    let ids: Vec<_> = (0..6)
        .map(|_| {
            vm.call_static("Utility", "Wait", vec![Value::Float(1.0)])
                .expect("call")
        })
        .collect();
    vm.run_ops(1000);
    for id in ids {
        assert_eq!(vm.stack_status(id), Some(StackStatus::Waiting));
    }
}

#[test]
fn inherited_variables_properties_and_detach() {
    let parent = Script::new("Pa")
        .var("::pv_var", "Int", "7")
        .auto_prop("PV", "Int", "::pv_var");
    let child = Script::new("Ch").extends("Pa").var("own", "Int", "1");
    let (mut vm, _log) = vm_with(&[parent, child]);
    vm.attach(Handle(4), "Ch").expect("attach");
    assert_eq!(
        vm.get_variable(Handle(4), "Ch", "::pv_var")
            .map(|v| v.to_int()),
        Some(7)
    );
    assert!(vm.set_variable(Handle(4), "Ch", "::PV_VAR", Value::Int(8)));
    assert!(vm.set_property(Handle(4), "Ch", "pv", Value::Int(9)));
    assert!(!vm.set_property(Handle(4), "Ch", "nope", Value::Int(9)));
    assert_eq!(
        vm.get_variable(Handle(4), "Ch", "::pv_var")
            .map(|v| v.to_int()),
        Some(9)
    );
    assert!(vm.detach(Handle(4), "ch"));
    assert!(!vm.detach(Handle(4), "ch"));
    assert!(vm.get_variable(Handle(4), "Ch", "own").is_none());
    vm.attach(Handle(5), "Ch").expect("attach");
    vm.attach(Handle(5), "Pa").expect("attach");
    assert_eq!(vm.remove_object(Handle(5)), 2);
    assert_eq!(vm.send_event(Handle(5), "OnInit", vec![]), 0);
}

#[test]
fn filled_properties_take_their_declared_type() {
    // A quest form with two scripts; a property typed as the second one
    // must reach it, not whichever script the engine's type finds first.
    let base = Script::new("Quest");
    let a = Script::new("QA").extends("Quest").var("x", "Int", "1");
    let b = Script::new("QB")
        .extends("Quest")
        .var("::y_var", "Int", "5")
        .auto_prop("Y", "Int", "::y_var");
    let user = Script::new("User")
        .var("::q_var", "QB", "none")
        .auto_prop("Q", "QB", "::q_var")
        .var("::qs_var", "QB[]", "none")
        .auto_prop("QS", "QB[]", "::qs_var")
        .var("::f_var", "Float", "0.0")
        .auto_prop("F", "Float", "::f_var")
        .func(
            "",
            "Read",
            Func::new("Int")
                .locals(&[("r", "Int")])
                .code("PropGet Y ::q_var r\nReturn r"),
        );
    let (mut vm, log) = vm_with(&[base, a, b, user]);
    vm.attach(Handle(1), "QA").expect("attach");
    vm.attach(Handle(1), "QB").expect("attach");
    let u = vm.attach(Handle(2), "User").expect("attach");
    let quest = Value::Object(ObjRef::new(Handle(1), "Quest"));
    assert!(vm.set_property(Handle(2), "User", "Q", quest.clone()));
    assert!(vm.set_property(
        Handle(2),
        "User",
        "QS",
        Value::Array(ArrayRef::new(vec![quest, Value::Int(3)]))
    ));
    assert!(vm.set_property(Handle(2), "User", "F", Value::Int(2)));
    let id = vm.call_method(u, "Read", vec![]);
    vm.run_ops(1000);
    assert!(
        matches!(vm.take_result(id), Some(Value::Int(5))),
        "{}",
        log.text()
    );
    match vm.get_variable(Handle(2), "User", "::q_var") {
        Some(Value::Object(o)) => assert_eq!(&*o.class, "QB"),
        other => panic!("{other:?}"),
    }
    match vm.get_variable(Handle(2), "User", "::qs_var") {
        Some(Value::Array(a)) => {
            let e = a.elements();
            assert!(matches!(&e[0], Value::Object(o) if &*o.class == "QB"));
            assert!(matches!(e[1], Value::None), "not a QB: None");
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        vm.get_variable(Handle(2), "User", "::f_var"),
        Some(Value::Float(f)) if f == 2.0
    ));
}

#[test]
fn filling_a_property_whose_type_cannot_load_fails_with_a_warning() {
    let user = Script::new("User2")
        .var("::m_var", "MissingType", "none")
        .auto_prop("M", "MissingType", "::m_var");
    let (mut vm, log) = vm_with(&[user]);
    vm.attach(Handle(3), "User2").expect("attach");
    let v = Value::Object(ObjRef::new(Handle(1), "Form"));
    assert!(!vm.set_property(Handle(3), "User2", "M", v));
    let e = log.entries();
    assert_eq!(e.len(), 1, "{}", log.text());
    assert_eq!(e[0].severity, sky_papyrus::Severity::Warning);
    assert!(e[0].message.contains("MissingType"), "{}", e[0].message);
}

#[test]
fn property_setter_is_queued_with_the_value_cast_to_its_parameter() {
    let s = Script::new("Setter")
        .var("backing", "Int", "0")
        .auto_prop("Plain", "Int", "backing")
        .prop(
            "Trigger",
            "Int",
            None,
            Some(
                Func::new("None")
                    .params(&[("v", "Int")])
                    .code("IAdd backing v 100"),
            ),
        )
        .prop(
            "ReadOnly",
            "Int",
            Some(Func::new("Int").code("Return 1")),
            None,
        );
    let child = Script::new("SetterChild").extends("Setter");
    let (mut vm, log) = vm_with(&[s, child]);
    vm.attach(Handle(6), "SetterChild").expect("attach");
    // Float 2.9 is cast to the setter's Int parameter (truncated).
    let id = vm.set_property_via_setter(Handle(6), "SetterChild", "trigger", Value::Float(2.9));
    assert!(id.is_some());
    // Nothing runs until the VM does.
    assert_eq!(
        vm.get_variable(Handle(6), "SetterChild", "backing")
            .map(|v| v.to_int()),
        Some(0)
    );
    vm.run_ops(1000);
    assert_eq!(
        vm.get_variable(Handle(6), "SetterChild", "backing")
            .map(|v| v.to_int()),
        Some(102)
    );
    // Auto properties, read-only properties, unknown properties and
    // unattached scripts have no setter to run.
    assert!(
        vm.set_property_via_setter(Handle(6), "Setter", "Plain", Value::Int(1))
            .is_none()
    );
    assert!(
        vm.set_property_via_setter(Handle(6), "Setter", "ReadOnly", Value::Int(1))
            .is_none()
    );
    assert!(
        vm.set_property_via_setter(Handle(6), "Setter", "Nope", Value::Int(1))
            .is_none()
    );
    assert!(
        vm.set_property_via_setter(Handle(7), "Setter", "Trigger", Value::Int(1))
            .is_none()
    );
    assert_eq!(log.entries().len(), 0, "{}", log.text());
}

#[test]
fn targeted_events_reach_one_script_and_its_children() {
    let a = Script::new("EA").func(
        "",
        "OnPing",
        Func::new("None").locals(&nl()).code(&note("a")),
    );
    let b = Script::new("EB").func(
        "",
        "OnPing",
        Func::new("None").locals(&nl()).code(&note("b")),
    );
    let c = Script::new("EC").extends("EB");
    let (mut vm, _log) = vm_with(&[a, b, c, recorder()]);
    let notes = install_recorder(&mut vm);
    vm.attach(Handle(9), "EA").expect("attach");
    vm.attach(Handle(9), "EC").expect("attach");
    assert_eq!(vm.send_event_to(Handle(9), "EB", "OnPing", vec![]), 1);
    assert_eq!(vm.send_event_to(Handle(9), "Nope", "OnPing", vec![]), 0);
    vm.run_ops(10_000);
    assert_eq!(*notes.lock().unwrap(), ["b"]);
}

#[test]
fn oversized_functions_fail_to_link() {
    let params: Vec<(&str, &str)> = vec![("p", "Int"); 40_000];
    let locals: Vec<(&str, &str)> = vec![("l", "Int"); 30_000];
    let s = Script::new("Big").func("", "F", Func::new("None").params(&params).locals(&locals));
    let (mut vm, _log) = vm_with(&[s]);
    assert!(matches!(vm.link("Big"), Err(LinkError::TooLarge { .. })));
}

#[test]
fn missing_parent_keeps_the_underlying_error() {
    let orphan = Script::new("Orphan2").extends("Gone");
    let (mut vm, _log) = vm_with(&[orphan]);
    let err = vm.link("Orphan2").expect_err("missing parent");
    let source = std::error::Error::source(&err).map(|e| e.to_string());
    assert_eq!(source.as_deref(), Some("script Gone not found"));
}

#[test]
fn property_access_after_detach_does_not_panic() {
    let utility = Script::new("Utility").func(
        "",
        "Wait",
        Func::new("None")
            .params(&[("s", "Float")])
            .native()
            .global(),
    );
    let s = Script::new("D")
        .var("::pv_var", "Int", "3")
        .auto_prop("PV", "Int", "::pv_var")
        .func(
            "",
            "OnA",
            Func::new("None")
                .locals(&[("x", "Int"), ("::NoneVar", "None")])
                .code(
                    "CallStatic Utility Wait ::NoneVar 1.0\n\
                     PropGet PV self x\n\
                     PropSet PV self 5",
                ),
        );
    let (mut vm, _log) = vm_with(&[utility, s]);
    vm.attach(Handle(6), "D").expect("attach");
    vm.send_event(Handle(6), "OnA", vec![]);
    vm.run_ops(1000);
    assert!(vm.detach(Handle(6), "D"));
    vm.advance_time(Duration::from_secs(2), false, 0.0);
    vm.run_ops(1000);
}

/// `get_variable_on` finds a variable on whichever script of the handle
/// has it, and nothing on a handle without it.
#[test]
fn get_variable_on_searches_the_scripts_of_a_handle() {
    let a = Script::new("A").var("x", "Int", "1");
    let b = Script::new("B").var("y", "Int", "2");
    let (mut vm, _log) = vm_with(&[a, b]);
    vm.attach(Handle(1), "A").expect("attach");
    vm.attach(Handle(1), "B").expect("attach");
    vm.attach(Handle(2), "A").expect("attach");
    let int = |h: u64, v: &str| vm.get_variable_on(Handle(h), v).map(|v| v.to_int());
    assert_eq!(int(1, "x"), Some(1));
    assert_eq!(int(1, "Y"), Some(2));
    assert_eq!(int(2, "x"), Some(1));
    assert_eq!(int(2, "y"), None);
    assert_eq!(int(3, "x"), None);
}

/// Two events on `X` that both call a long function on `Y`.
fn calling_out() -> (Vm, Handle) {
    let y = Script::new("Y").var("i", "Int", "0").func(
        "",
        "Work",
        Func::new("None")
            .locals(&[("c", "Bool")])
            .code("Assign i 0\nIAdd i i 1\nCmpLt c i 300\nJmpT c -2"),
    );
    let x = Script::new("X")
        .var("y", "Y", "none")
        .var("done", "Int", "0")
        .func(
            "",
            "OnPing",
            Func::new("None")
                .locals(&[("::NoneVar", "None")])
                .code("CallMethod Work y ::NoneVar\nIAdd done done 1"),
        );
    let (mut vm, _log) = vm_with(&[x, y]);
    vm.attach(Handle(1), "X").expect("attach");
    let yo = vm.attach(Handle(2), "Y").expect("attach");
    vm.set_variable(Handle(1), "X", "y", Value::Object(yo));
    vm.send_event(Handle(1), "OnPing", vec![]);
    vm.send_event(Handle(1), "OnPing", vec![]);
    (vm, Handle(1))
}

fn both_finish(vm: &mut Vm, x: Handle) {
    for _ in 0..50 {
        vm.run_ops(100_000);
    }
    let done = vm.get_variable(x, "X", "done").map(|v| v.to_int());
    assert_eq!(done, Some(2));
}

#[test]
fn two_stacks_calling_out_do_not_deadlock() {
    let (mut vm, x) = calling_out();
    both_finish(&mut vm, x);
}

#[test]
fn a_saved_deadlock_goes_on_after_a_load() {
    let (mut vm, x) = calling_out();
    // Until the first is in `Y` and the second waits for it.
    vm.run_ops(400);
    let mut snap = vm.snapshot();
    // As a build before the fix left them: the waiting stack still holds
    // `X`, so the one in `Y` cannot come back.
    let waiting = snap.stacks.iter().position(|s| s.held.is_none());
    let waiting = waiting.expect("a waiting stack");
    let id = snap.stacks[waiting].id;
    snap.stacks[waiting].held = Some(0);
    snap.instances[0].lock = Some(id);
    let (mut loaded, _) = calling_out();
    let report = loaded.restore(&snap);
    assert_eq!(report.stacks_dropped, 0);
    both_finish(&mut loaded, x);
}

/// A child's code names the variable behind a parent's auto property
/// directly (`::Name_var`), as Survival Mode's needs do with
/// `Survival_NeedBase`'s: it is the parent's, not an unknown name. A
/// parent's other variables stay its own.
#[test]
fn a_child_reads_and_writes_the_variable_behind_a_parents_auto_property() {
    let parent = Script::new("Base")
        .var("::Count_var", "Int", "3")
        .auto_prop("Count", "Int", "::Count_var")
        .var("hidden", "Int", "7")
        .func("", "Seen", Func::new("Int").code("Return ::Count_var"));
    let middle = Script::new("Middle").extends("Base").var("own", "Int", "1");
    let child = Script::new("Leaf")
        .extends("Middle")
        .var("first", "Int", "11")
        .func(
            "",
            "Bump",
            Func::new("Int").code("IAdd ::Count_var ::Count_var 2\nReturn ::Count_var"),
        )
        .func("", "Peek", Func::new("Int").code("Return hidden"));
    let (mut vm, log) = vm_with(&[parent, middle, child]);
    let me = vm.attach(Handle(1), "Leaf").expect("attach");
    let bumped = vm.call_method(me.clone(), "Bump", vec![]);
    let seen = vm.call_method(me.clone(), "Seen", vec![]);
    let peek = vm.call_method(me, "Peek", vec![]);
    vm.run_ops(10_000);
    assert!(
        matches!(vm.take_result(bumped), Some(Value::Int(5))),
        "{}",
        log.text()
    );
    assert!(matches!(vm.take_result(seen), Some(Value::Int(5))));
    assert!(matches!(vm.take_result(peek), Some(Value::None)));
}

/// `GlobalVariable.Value`, which every word wall reads: a property of an
/// engine type, on an object no script is attached to.
#[test]
fn a_property_of_an_engine_type_needs_no_attached_script() {
    let global = Script::new("Global")
        .var("held", "Int", "3")
        .func("", "GetIt", Func::new("Int").code("Return 41"))
        .prop(
            "Value",
            "Int",
            Some(
                Func::new("Int")
                    .locals(&[("r", "Int")])
                    .code("CallMethod GetIt self r\nReturn r"),
            ),
            Some(
                Func::new("None")
                    .params(&[("v", "Int")])
                    .code("Return none"),
            ),
        )
        .auto_prop("Held", "Int", "held");
    let child = Script::new("User").func(
        "",
        "Run",
        Func::new("Int")
            .params(&[("g", "Global")])
            .locals(&[("a", "Int")])
            .code("PropGet Value g a\nIAdd a a 1\nPropSet Value g a\nReturn a")
            .global(),
    );
    let stored = Script::new("Stored").func(
        "",
        "Run",
        Func::new("Int")
            .params(&[("g", "Global")])
            .locals(&[("a", "Int")])
            .code("PropGet Held g a\nReturn a")
            .global(),
    );
    let (mut vm, log) = vm_with(&[global, child, stored]);
    vm.set_native_type(Handle(9), "Global").expect("type");
    let g = Value::Object(ObjRef::new(Handle(9), "Global"));
    let id = vm
        .call_static("User", "Run", vec![g.clone()])
        .expect("call");
    vm.run_ops(10_000);
    assert_eq!(
        vm.take_result(id).map(|v| v.to_int()),
        Some(42),
        "{}",
        log.text()
    );
    assert_eq!(log.entries().len(), 0, "{}", log.text());
    // An auto property has its value in a script's own variables: with
    // none attached there is nothing to read.
    let id = vm.call_static("Stored", "Run", vec![g]).expect("call");
    vm.run_ops(10_000);
    let _ = vm.take_result(id);
    assert!(log.text().contains("Held"), "{}", log.text());
}

#[test]
fn ending_an_objects_old_run_ends_its_waits_and_events_and_returns_its_callers_none() {
    let utility = Script::new("Utility").func(
        "",
        "Wait",
        Func::new("None")
            .params(&[("s", "Float")])
            .native()
            .global(),
    );
    let wait = "CallStatic Utility Wait ::NoneVar 5.0";
    let slow = Script::new("Slow")
        .var("done", "Bool", "false")
        .func(
            "",
            "OnGo",
            Func::new("None")
                .locals(&[("::NoneVar", "None")])
                .code(&format!("{wait}\nAssign done true")),
        )
        .func(
            "",
            "Ask",
            Func::new("Int")
                .locals(&[("::NoneVar", "None")])
                .code(&format!("{wait}\nAssign done true\nReturn 7")),
        );
    let caller = Script::new("Caller")
        .var("got", "Int", "-1")
        .var("after", "Bool", "false")
        .func(
            "",
            "OnAsk",
            Func::new("None")
                .params(&[("other", "Slow")])
                .locals(&[("r", "Int")])
                .code("CallMethod Ask other r\nAssign got r\nAssign after true"),
        );
    let (mut vm, _log) = vm_with(&[utility, slow, caller]);
    let (a, b) = (Handle(1), Handle(2));
    let slow_ref = vm.attach(a, "Slow").expect("slow");
    vm.attach(b, "Caller").expect("caller");
    vm.send_event(b, "OnAsk", vec![Value::Object(slow_ref)]);
    vm.run_ops(1000);
    // One waiting in the object's own event, one queued and not started.
    vm.send_event(a, "OnGo", vec![]);
    assert_eq!(vm.end_runs(&[a].into_iter().collect()), 2);
    assert!(vm.reset(a, "Slow"));
    vm.advance_time(Duration::from_secs(60), false, 0.0);
    vm.run_ops(1000);
    // Nothing of the old run of `a` ran on; the caller went on with none.
    assert!(matches!(
        vm.get_variable(a, "Slow", "done"),
        Some(Value::Bool(false))
    ));
    assert!(matches!(
        vm.get_variable(b, "Caller", "after"),
        Some(Value::Bool(true))
    ));
    assert!(!matches!(
        vm.get_variable(b, "Caller", "got"),
        Some(Value::Int(7))
    ));
    // The object takes new events.
    vm.send_event(a, "OnGo", vec![]);
    vm.run_ops(1000);
    vm.advance_time(Duration::from_secs(6), false, 0.0);
    vm.run_ops(1000);
    assert!(matches!(
        vm.get_variable(a, "Slow", "done"),
        Some(Value::Bool(true))
    ));
}

#[test]
fn a_caller_that_goes_on_is_not_woken_by_its_old_latent_call_and_a_result_stays() {
    // `Hold` waits until the host resumes it.
    let slow = Script::new("Slow")
        .func("", "Hold", Func::new("None").native().global())
        .func(
            "",
            "Ask",
            Func::new("None")
                .locals(&[("::NoneVar", "None")])
                .code("CallStatic Slow Hold ::NoneVar"),
        );
    let caller = Script::new("Caller").var("after", "Bool", "false").func(
        "",
        "OnAsk",
        Func::new("None")
            .params(&[("other", "Slow")])
            .locals(&[("::NoneVar", "None")])
            .code(
                "CallMethod Ask other ::NoneVar\n\
                 CallStatic Slow Hold ::NoneVar\n\
                 Assign after true",
            ),
    );
    let (mut vm, _log) = vm_with(&[slow, caller]);
    let held = Arc::new(Mutex::new(Vec::new()));
    let ids = held.clone();
    vm.register_native("Slow", "Hold", move |c| {
        ids.lock().expect("lock").push(c.stack);
        NativeResult::Suspend
    });
    let (a, b) = (Handle(1), Handle(2));
    let slow_ref = vm.attach(a, "Slow").expect("slow");
    vm.attach(b, "Caller").expect("caller");
    vm.send_event(b, "OnAsk", vec![Value::Object(slow_ref.clone())]);
    vm.run_ops(1000);
    let old = held.lock().expect("lock")[0];
    assert_eq!(vm.end_runs(&[a].into_iter().collect()), 1);
    vm.run_ops(1000);
    // It waits anew; the old wait's end does not cut that short.
    assert!(!vm.resume(old, Value::None));
    vm.run_ops(1000);
    assert!(matches!(
        vm.get_variable(b, "Caller", "after"),
        Some(Value::Bool(false))
    ));
    let new = *held.lock().expect("lock").last().expect("second wait");
    assert!(vm.resume(new, Value::None));
    vm.run_ops(1000);
    assert!(matches!(
        vm.get_variable(b, "Caller", "after"),
        Some(Value::Bool(true))
    ));
    // A run that is over is left for whoever takes its result.
    let done = vm.call_method(slow_ref, "Ask", vec![]);
    vm.run_ops(1000);
    let id = *held.lock().expect("lock").last().expect("third wait");
    assert!(vm.resume(id, Value::None));
    vm.run_ops(1000);
    assert_eq!(vm.stack_status(done), Some(StackStatus::Finished));
    assert_eq!(vm.end_runs(&[a].into_iter().collect()), 0);
    assert!(vm.take_result(done).is_some());
}

#[test]
fn slow_natives_are_kept_only_while_asked_for_and_few() {
    let s = Script::new("Caller").func(
        "",
        "Run",
        method(&[note("a"), note("b")].join("\n")).global(),
    );
    let (mut vm, _log) = vm_with(&[recorder(), s]);
    install_recorder(&mut vm);
    let run = |vm: &mut Vm| {
        vm.call_static("Caller", "Run", vec![]).expect("call");
        vm.run_ops(1000);
    };
    run(&mut vm);
    assert!(vm.take_slow_natives().is_empty(), "off at the start");
    // Every call is that slow.
    vm.time_natives(Some(Duration::ZERO));
    run(&mut vm);
    let kept = vm.take_slow_natives();
    let names: Vec<&str> = kept.iter().map(|c| c.0.as_str()).collect();
    assert_eq!(names, ["Rec.Note", "Rec.Note"]);
    assert!(vm.take_slow_natives().is_empty(), "taken once");
    for _ in 0..40 {
        run(&mut vm);
    }
    assert_eq!(vm.take_slow_natives().len(), sky_papyrus::SLOW_NATIVES_KEPT);
    vm.time_natives(Some(Duration::from_secs(60)));
    run(&mut vm);
    assert!(vm.take_slow_natives().is_empty(), "none that slow");
}
