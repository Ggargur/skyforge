//! The save and help message requests, a reference's way home and the
//! small queries the opening's scripts make.

use crate::common::*;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::{Message, Runtime, SaveRequest, form_handle};

fn object(id: u32, class: &str) -> ObjRef {
    ObjRef::new(form_handle(gid(id)), class)
}

fn reference(id: u32) -> Value {
    Value::Object(object(id, "ObjectReference"))
}

fn ask(rt: &mut Runtime, id: u32, class: &str, name: &str, args: Vec<Value>) -> Value {
    call(rt, object(id, class), name, args)
}

#[test]
fn a_reference_goes_back_where_its_record_has_it() {
    let (mut rt, _) = runtime();
    let home = rt.position(gid(BOSS)).expect("placed");
    let to = vec![
        reference(MARKER),
        Value::Float(0.0),
        Value::Float(0.0),
        Value::Float(0.0),
        Value::Bool(true),
    ];
    ask(&mut rt, BOSS, "ObjectReference", "MoveTo", to);
    assert_ne!(rt.position(gid(BOSS)), Some(home));
    ask(
        &mut rt,
        BOSS,
        "ObjectReference",
        "MoveToMyEditorLocation",
        vec![],
    );
    assert_eq!(rt.position(gid(BOSS)), Some(home));

    let snapshot = rt.snapshot();
    let (mut loaded, _) = runtime();
    loaded.restore(&snapshot);
    assert_eq!(loaded.position(gid(BOSS)), Some(home));
}

#[test]
fn distance_space_and_list_place_are_answered() {
    let (mut rt, _) = runtime();
    let d = ask(
        &mut rt,
        MARKER,
        "ObjectReference",
        "GetDistance",
        vec![reference(BOSS)],
    );
    let Value::Float(d) = d else { panic!("{d:?}") };
    assert!((d - (90.0f32 * 90.0 + 20.0 * 20.0 + 30.0 * 30.0).sqrt()).abs() < 0.01);
    let space = ask(&mut rt, MARKER, "ObjectReference", "GetWorldSpace", vec![]);
    assert!(matches!(space, Value::None), "{space:?}");
    let inside = ask(&mut rt, TEST_CELL, "Cell", "IsInterior", vec![]);
    assert!(matches!(inside, Value::Bool(true)), "{inside:?}");
    for (form, place) in [(KEYWORD, 1), (GLOB, -1)] {
        let form = Value::Object(object(form, "Form"));
        let found = ask(&mut rt, LIST, "FormList", "Find", vec![form]);
        assert!(matches!(found, Value::Int(at) if at == place), "{found:?}");
    }
    let pad = call_static(&mut rt, "Game", "UsingGamepad", vec![]);
    assert!(matches!(pad, Value::Bool(false)), "{pad:?}");
}

#[test]
fn a_save_is_asked_for_once_and_not_kept_by_a_save() {
    let (mut rt, _) = runtime();
    assert_eq!(rt.save_request(), None);
    for name in ["RequestAutoSave", "RequestSave", "RequestSave"] {
        call_static(&mut rt, "Game", name, vec![]);
    }
    let snapshot = rt.snapshot();
    assert_eq!(rt.save_request(), Some(SaveRequest::Save));
    rt.save_made(SaveRequest::Save);
    assert_eq!(rt.save_request(), Some(SaveRequest::Auto));
    // A load forgets what the game left behind asked for.
    rt.restore(&snapshot);
    assert_eq!(rt.save_request(), None);
}

#[test]
fn help_messages_are_handed_to_the_host() {
    let (mut rt, _) = runtime();
    let args = vec![
        Value::String("Jump".into()),
        Value::Float(5.0),
        Value::Float(30.0),
        Value::Int(3),
    ];
    ask(&mut rt, LIST, "Message", "ShowAsHelpMessage", args);
    call_static(
        &mut rt,
        "Message",
        "ResetHelpMessage",
        vec![Value::String("Jump".into())],
    );
    let asked = rt.take_messages();
    assert!(asked.contains(&Message::Help {
        message: gid(LIST),
        event: "Jump".into(),
        duration: 5.0,
        interval: 30.0,
        times: 3,
    }));
    assert!(asked.contains(&Message::ResetHelp("Jump".into())));
}
