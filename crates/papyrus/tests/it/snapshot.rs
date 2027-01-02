//! VM snapshots: a restored VM resumes exactly where the original was.

use sky_papyrus::testutil::*;
use sky_papyrus::{
    Handle, NativeResult, SnapDest, SnapValue, StackId, StackStatus, Value, Vm, VmSnapshot,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn utility() -> Script {
    let native = || {
        Func::new("None")
            .params(&[("s", "Float")])
            .native()
            .global()
    };
    Script::new("Utility")
        .func("", "Wait", native())
        .func("", "WaitGameTime", native())
}

fn recorder() -> Script {
    Script::new("Rec")
        .func(
            "",
            "Note",
            Func::new("None")
                .params(&[("s", "String")])
                .native()
                .global(),
        )
        .func("", "Ask", Func::new("Int").native().global())
}

/// `OnInit` loops six times: bumps `count`, writes it through a local
/// alias of the shared array, notes what the variable's array holds, and
/// waits a second. `Run` asks a latent native, then adds one.
fn ticker(extra_var: bool, longer: bool, step: i32) -> Script {
    let mut s = Script::new("Ticker").auto_state("Busy");
    if extra_var {
        s = s.var("newcomer", "Float", "2.5");
    }
    let tail = if longer { "\nAssign count count" } else { "" };
    s.var("count", "Int", "0")
        .var("shared", "Int[]", "none")
        .var("label", "String", "\"t\"")
        .func(
            "",
            "OnInit",
            Func::new("None")
                .locals(&[
                    ("i", "Int"),
                    ("c", "Bool"),
                    ("arr", "Int[]"),
                    ("x", "Int"),
                    ("::NoneVar", "None"),
                ])
                .code(&format!(
                    "ArrayCreate shared 4
                     Assign arr shared
                     Assign i 0
                     CmpLt c i 6
                     JmpF c 9
                     IAdd count count {step}
                     ArraySetElement arr 0 count
                     ArrayGetElement x shared 0
                     CallStatic Rec Note ::NoneVar x
                     CallStatic Utility Wait ::NoneVar 1.0
                     IAdd i i 1
                     Jmp -8
                     Assign ::NoneVar none
                     Return none{tail}"
                )),
        )
        .func(
            "",
            "Run",
            Func::new("Int")
                .locals(&[("r", "Int")])
                .code("CallStatic Rec Ask r\nIAdd r r 1\nReturn r")
                .global(),
        )
}

fn scripts(changed: bool) -> Vec<Script> {
    vec![utility(), recorder(), ticker(changed, changed, 1)]
}

fn bind(vm: &mut Vm) -> Arc<Mutex<Vec<String>>> {
    let notes = Arc::new(Mutex::new(Vec::new()));
    let n = notes.clone();
    vm.register_native("Rec", "Note", move |c| {
        n.lock().unwrap().push(c.args[0].to_pstring());
        NativeResult::Return(Value::None)
    });
    vm.register_native("Rec", "Ask", |_| NativeResult::Suspend);
    notes
}

fn tick(vm: &mut Vm) {
    vm.advance_time(Duration::from_secs(1), false, 0.05);
    vm.run_ops(10_000);
}

/// A VM mid-way: the ticker has noted 1 and 2 and waits, `Run` waits on
/// its latent native.
fn started() -> (Vm, Arc<Mutex<Vec<String>>>, StackId) {
    let (mut vm, _) = vm_with(&scripts(false));
    let notes = bind(&mut vm);
    vm.attach(Handle(5), "Ticker").expect("attach");
    vm.send_event(Handle(5), "OnInit", vec![]);
    let run = vm.call_static("Ticker", "Run", vec![]).expect("run");
    vm.run_ops(10_000);
    tick(&mut vm);
    assert_eq!(*notes.lock().unwrap(), ["1", "2"]);
    assert_eq!(vm.stack_status(run), Some(StackStatus::Suspended));
    (vm, notes, run)
}

fn fresh(changed: bool) -> (Vm, Arc<Mutex<Vec<String>>>) {
    let (mut vm, _) = vm_with(&scripts(changed));
    let notes = bind(&mut vm);
    (vm, notes)
}

#[test]
fn restored_vm_continues_exactly_like_the_original() {
    let (mut a, notes_a, run) = started();
    let snap = a.snapshot();
    assert!(snap.stacks.iter().any(|s| !s.frames.is_empty()));
    assert_eq!(snap.instances.len(), 1);
    assert_eq!(&*snap.instances[0].state, "Busy");

    let (mut b, notes_b) = fresh(false);
    let report = b.restore(&snap);
    assert_eq!(report.stacks_dropped, 0, "{report:?}");
    assert_eq!(report.instances_dropped, 0);
    assert_eq!(b.snapshot(), snap, "snapshot of a restore is the snapshot");
    assert_eq!(b.state_of(Handle(5), "Ticker").as_deref(), Some("Busy"));
    assert_eq!(b.stack_status(run), Some(StackStatus::Suspended));

    notes_a.lock().unwrap().clear();
    for vm in [&mut a, &mut b] {
        assert!(vm.resume(run, Value::Int(41)));
        for _ in 0..6 {
            tick(vm);
        }
        assert!(matches!(vm.take_result(run), Some(Value::Int(42))));
    }
    assert_eq!(*notes_a.lock().unwrap(), ["3", "4", "5", "6"]);
    assert_eq!(*notes_a.lock().unwrap(), *notes_b.lock().unwrap());
    let count = |vm: &Vm| {
        vm.get_variable(Handle(5), "Ticker", "count")
            .map(|v| v.to_int())
    };
    assert_eq!(count(&a), Some(6));
    assert_eq!(count(&b), Some(6));
    assert_eq!(a.snapshot(), b.snapshot());
}

/// A damaged save's stack counter stops at its end.
#[test]
fn a_stack_counter_at_its_highest_does_not_overflow() {
    let (a, _, _) = started();
    let mut snap = a.snapshot();
    snap.next_stack = u64::MAX;
    let (mut b, _) = fresh(false);
    b.restore(&snap);
    b.call_static("Ticker", "Run", vec![]).expect("run");
}

#[test]
fn shared_arrays_stay_shared() {
    let (a, _, _) = started();
    let snap = a.snapshot();
    // The array is the instance variable's and the frame's local.
    assert_eq!(snap.arrays.len(), 1);
    let (mut b, _) = fresh(false);
    b.restore(&snap);
    let shared = b.get_variable(Handle(5), "Ticker", "shared");
    let Some(Value::Array(arr)) = shared else {
        panic!("array expected, got {shared:?}");
    };
    arr.elements()[1] = Value::Int(77);
    let again = b.snapshot();
    assert_eq!(again.arrays.len(), 1, "one array, seen twice");
    assert_eq!(again.arrays[0][1], SnapValue::Int(77));
}

#[test]
fn changed_script_drops_its_stacks_but_keeps_variables_by_name() {
    let (a, _, _) = started();
    let snap = a.snapshot();
    let (mut b, _) = fresh(true);
    let report = b.restore(&snap);
    // OnInit changed (longer); Run did not.
    assert_eq!(report.stacks_dropped, 1, "{report:?}");
    assert!(report.notes.iter().any(|n| n.contains("OnInit changed")));
    let get = |v: &str| b.get_variable(Handle(5), "Ticker", v);
    assert!(matches!(get("count"), Some(Value::Int(2))));
    assert!(matches!(get("newcomer"), Some(Value::Float(f)) if f == 2.5));
    let label = |vm: &Vm| {
        vm.get_variable(Handle(5), "Ticker", "label")
            .map(|v| v.to_pstring())
    };
    assert_eq!(label(&b), label(&a));
}

#[test]
fn an_edit_that_keeps_the_length_still_drops_the_stack() {
    let (a, _, _) = started();
    let snap = a.snapshot();
    // Same instructions, count and locals; one operand differs.
    let (mut b, _) = vm_with(&[utility(), recorder(), ticker(false, false, 2)]);
    bind(&mut b);
    let report = b.restore(&snap);
    assert_eq!(report.stacks_dropped, 1, "{report:?}");
    assert!(report.notes.iter().any(|n| n.contains("OnInit changed")));
}

#[test]
fn missing_script_drops_instances_and_their_stacks() {
    let (a, _, _) = started();
    let snap = a.snapshot();
    let (mut b, _) = vm_with(&[utility(), recorder()]);
    bind(&mut b);
    let report = b.restore(&snap);
    assert_eq!(report.instances_dropped, 1);
    assert_eq!(report.stacks_dropped, 2);
    b.run_ops(1000);
}

/// xorshift64*.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn small(&mut self) -> u32 {
        match self.next() % 4 {
            0 => 0,
            1 => 1,
            2 => (self.next() % 16) as u32,
            _ => self.next() as u32,
        }
    }
}

fn mutate(s: &mut VmSnapshot, r: &mut Rng) {
    let pick = r.next() % 12;
    let n = r.small();
    match pick {
        0 => {
            if let Some(i) = s.instances.first_mut() {
                i.lock = Some(u64::from(n));
            }
        }
        1 => {
            for o in &mut s.objects {
                o.instances.push(n);
            }
        }
        2 => {
            for st in &mut s.stacks {
                for f in &mut st.frames {
                    f.ip = n;
                }
            }
        }
        3 => {
            for st in &mut s.stacks {
                for f in &mut st.frames {
                    f.inst = Some(n);
                    f.block = r.small();
                }
            }
        }
        4 => {
            for st in &mut s.stacks {
                for f in &mut st.frames {
                    f.slots.push(SnapValue::Array(n));
                    let last = f.slots.len() - 1;
                    f.slots.swap(0, last);
                }
            }
        }
        5 => {
            for a in &mut s.arrays {
                a.push(SnapValue::Array(n));
            }
            for i in &mut s.instances {
                for b in &mut i.blocks {
                    for v in &mut b.vars {
                        v.1 = SnapValue::Array(r.small());
                    }
                }
            }
        }
        6 => {
            for st in &mut s.stacks {
                st.held = Some(n);
                st.id = u64::from(r.small());
            }
        }
        7 => {
            s.queue.push(u64::from(n));
            s.next_stack = u64::from(r.small());
        }
        8 => {
            for st in &mut s.stacks {
                st.status = match r.next() % 5 {
                    0 => sky_papyrus::SnapStatus::Running,
                    1 => sky_papyrus::SnapStatus::Waiting,
                    2 => sky_papyrus::SnapStatus::Suspended,
                    3 => sky_papyrus::SnapStatus::Finished,
                    _ => sky_papyrus::SnapStatus::Aborted,
                };
                st.wake = None;
            }
        }
        9 => {
            for st in &mut s.stacks {
                for f in &mut st.frames {
                    f.dest = SnapDest::Var(n as u16);
                    f.func.index = r.small();
                }
            }
        }
        10 => {
            s.clock = [f64::NAN, f64::INFINITY, -1.0];
            for st in &mut s.stacks {
                if let Some(w) = &mut st.wake {
                    w.1 = f64::NAN;
                }
            }
        }
        _ => {
            for i in &mut s.instances {
                i.blocks.reverse();
                i.freed = r.next().is_multiple_of(2);
                i.handle = Handle(u64::from(n));
            }
        }
    }
}

#[test]
fn hostile_snapshots_never_panic() {
    let (a, _, run) = started();
    let base = a.snapshot();
    let mut r = Rng(0x1234_5678_9abc_def1);
    for _ in 0..400 {
        let mut s = base.clone();
        for _ in 0..(1 + r.next() % 4) {
            mutate(&mut s, &mut r);
        }
        let (mut b, _) = fresh(false);
        b.restore(&s);
        b.resume(run, Value::Int(1));
        for _ in 0..3 {
            tick(&mut b);
        }
        b.send_event(Handle(5), "OnInit", vec![]);
        b.run_ops(10_000);
        let _ = b.snapshot();
    }
}

/// A call waiting with its result bound for a parent's variable keeps that
/// destination over a snapshot.
#[test]
fn a_waiting_call_into_a_parents_variable_survives_a_snapshot() {
    let ask = Script::new("Rec").func("", "Ask", Func::new("Int").native().global());
    let parent = Script::new("Base")
        .var("::Choice_var", "Int", "0")
        .auto_prop("Choice", "Int", "::Choice_var")
        .func("", "Seen", Func::new("Int").code("Return ::Choice_var"));
    let child = Script::new("Leaf").extends("Base").func(
        "",
        "Ask",
        Func::new("None").code("CallStatic Rec Ask ::Choice_var"),
    );
    let scripts = [ask, parent, child];
    let (mut a, _) = vm_with(&scripts);
    a.register_native("Rec", "Ask", |_| NativeResult::Suspend);
    let me = a.attach(Handle(1), "Leaf").expect("attach");
    let asking = a.call_method(me.clone(), "Ask", vec![]);
    a.run_ops(1_000);
    let snap = a.snapshot();
    let (mut b, _) = vm_with(&scripts);
    b.restore(&snap);
    assert!(b.resume(asking, Value::Int(4)));
    let seen = b.call_method(me, "Seen", vec![]);
    b.run_ops(1_000);
    assert!(matches!(b.take_result(seen), Some(Value::Int(4))));
}
