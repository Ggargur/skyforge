//! Inheritance, states, events, latent natives, scheduling and limits.
mod common;

use common::*;
use sky_papyrus::{Handle, LinkError, NativeResult, StackStatus, Value, Vm};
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
    assert_eq!(vm.send_event(Handle(9), "onping", vec![Value::Int(1)]), 1);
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
    let t = std::time::Instant::now();
    let stats = vm.update(Duration::from_millis(20));
    assert!(stats.ops > 0);
    assert!(t.elapsed() < Duration::from_millis(500));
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
