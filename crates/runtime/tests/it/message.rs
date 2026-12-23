//! `Message.Show`: a box keeps its script waiting for the button chosen.
use std::sync::Arc;

use crate::common::*;
use sky_esp::testutil::{group, record, sub, tes4};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, StackId, StackStatus, Value};
use sky_runtime::{Message, Runtime, form_handle};
use sky_world::World;

const BOX: u32 = 0x800;
const BARE: u32 = 0x801;
const NOTE: u32 = 0x802;

/// A `GetGlobalValue` condition on [`GLOB`]: `>=` or `<` a huge number.
fn button(passes: bool) -> Vec<u8> {
    let mut d = vec![if passes { 0x80 } else { 0x60 }, 0, 0, 0];
    d.extend(1.0e9f32.to_le_bytes());
    d.extend(74u32.to_le_bytes());
    d.extend(GLOB.to_le_bytes());
    d.extend([0; 12]);
    d.extend((-1i32).to_le_bytes());
    [sub(b"ITXT", b"b\0"), sub(b"CTDA", &d)].concat()
}

fn message(local: u32, flags: u32, buttons: &[Vec<u8>]) -> Vec<u8> {
    let mut d = sub(b"DNAM", &flags.to_le_bytes());
    d.extend(buttons.concat());
    record(b"MESG", 0, 0x0100_0000 | local, &d)
}

fn world() -> Arc<World<'static>> {
    let mut f = tes4(0, 0, &["Test.esm"], None);
    let records = [
        message(BOX, 1, &[button(true), button(false), button(true)]),
        message(BARE, 1, &[]),
        message(NOTE, 0, &[]),
    ];
    f.extend(group(*b"MESG", 0, &records.concat()));
    world_of(vec![("Test.esm", plugin()), ("Msg.esp", f)])
}

fn booted(world: Arc<World<'static>>) -> Runtime {
    let (mut rt, _) = runtime_over(world);
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt
}

fn show(rt: &mut Runtime, local: u32) -> StackId {
    let id = GlobalFormId::new(1, local);
    let message = ObjRef::new(form_handle(id), "Message");
    let stack = rt
        .vm_mut()
        .call_method(message, "Show", vec![Value::Float(2.0)]);
    rt.run_ops(1000);
    stack
}

fn result(rt: &mut Runtime, stack: StackId) -> Option<i32> {
    rt.run_ops(1000);
    match rt.vm_mut().take_result(stack) {
        Some(Value::Int(v)) => Some(v),
        _ => None,
    }
}

#[test]
fn a_box_waits_and_returns_the_button_among_all_of_them() {
    let mut rt = booted(world());
    // The second button of those shown is the record's third.
    for (answer, want) in [(Some(0), 0), (Some(1), 2), (None, 2), (Some(99), 2)] {
        let stack = show(&mut rt, BOX);
        assert_eq!(rt.vm().stack_status(stack), Some(StackStatus::Suspended));
        let asked = rt.take_questions();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].buttons, [0, 2]);
        assert_eq!(asked[0].args[0], 2.0);
        assert!(rt.take_questions().is_empty(), "shown once");
        assert!(rt.answer_message(asked[0].ticket, answer));
        assert!(!rt.answer_message(asked[0].ticket, answer));
        assert_eq!(result(&mut rt, stack), Some(want));
    }
}

#[test]
fn each_of_several_boxes_takes_its_own_answer() {
    let mut rt = booted(world());
    let (first, second) = (show(&mut rt, BOX), show(&mut rt, BARE));
    let asked = rt.take_questions();
    assert_eq!(asked.len(), 2);
    // Out of order; a box without buttons has the `Ok`.
    assert!(rt.answer_message(asked[1].ticket, Some(0)));
    assert_eq!(result(&mut rt, second), Some(0));
    assert_eq!(rt.vm().stack_status(first), Some(StackStatus::Suspended));
    assert!(rt.answer_message(asked[0].ticket, Some(1)));
    assert_eq!(result(&mut rt, first), Some(2));
}

#[test]
fn a_notification_does_not_wait() {
    let mut rt = booted(world());
    rt.take_messages();
    let stack = show(&mut rt, NOTE);
    assert_eq!(result(&mut rt, stack), Some(-1));
    assert!(rt.take_questions().is_empty());
    assert!(matches!(
        rt.take_messages().as_slice(),
        [Message::Shown { args, .. }] if args[0] == 2.0
    ));
}

#[test]
fn a_load_asks_again_and_the_old_answer_reaches_nobody() {
    let world = world();
    let mut rt = booted(world.clone());
    let stack = show(&mut rt, BOX);
    let old = rt.take_questions()[0].ticket;
    let snap = rt.snapshot();
    assert_eq!(snap.questions.len(), 1);

    let mut copy = booted(world);
    // Over a running game with a box of its own.
    show(&mut copy, BARE);
    copy.restore(&snap);
    assert!(!copy.answer_message(old, Some(0)));
    let asked = copy.take_questions();
    assert_eq!(asked.len(), 1);
    assert_ne!(asked[0].ticket, old);
    assert!(copy.answer_message(asked[0].ticket, Some(0)));
    assert_eq!(result(&mut copy, stack), Some(0));
    assert!(copy.snapshot().questions.is_empty());
}

#[test]
fn a_saved_box_whose_message_is_gone_lets_its_script_go_on() {
    let world = world();
    let mut rt = booted(world.clone());
    let stack = show(&mut rt, BOX);
    let mut snap = rt.snapshot();
    snap.questions[0].message = None;
    let mut copy = booted(world);
    copy.restore(&snap);
    assert!(copy.take_questions().is_empty());
    assert_eq!(result(&mut copy, stack), Some(-1));
}
