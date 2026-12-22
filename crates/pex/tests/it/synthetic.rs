use crate::common;

use sky_pex::{Opcode, Pex, Value};

#[test]
fn parses_sample() {
    let bytes = common::sample();
    let pex = Pex::parse(&bytes).expect("parse");
    assert_eq!((pex.major, pex.minor, pex.game_id), (3, 2, 1));
    assert_eq!(pex.compile_time, 1_600_000_000);
    assert_eq!(pex.source_name(), "Sample.psc");
    assert_eq!(pex.strings.len(), 14);
    assert_eq!(pex.string(0).as_deref(), Some("Sample"));
    assert_eq!(pex.string(999), None);
    let dbg = pex.debug.as_ref().expect("debug");
    assert_eq!(dbg.functions.len(), 1);
    assert_eq!(dbg.functions[0].lines, vec![10, 11, 11, 12]);
    assert_eq!(pex.user_flags.len(), 1);
    let obj = &pex.objects[0];
    assert_eq!(pex.string(obj.name).as_deref(), Some("Sample"));
    assert_eq!(pex.string(obj.parent).as_deref(), Some("ObjectReference"));
    assert_eq!(obj.variables[0].value, Value::Int(42));
    assert_eq!(obj.properties.len(), 2);
    assert_eq!(obj.states.len(), 2);
    let f = &obj.properties[1].getter().expect("getter");
    assert_eq!(f.instructions.len(), 4);
    assert_eq!(f.instructions[1].op, Opcode::CallStatic);
    assert_eq!(f.instructions[1].args.len(), 3);
    assert_eq!(f.instructions[1].varargs, vec![Value::String(12)]);
    let native = &obj.states[1].functions[0].function;
    assert!(native.is_native());
    assert!(native.instructions.is_empty());
}

#[test]
fn round_trips_exactly() {
    let bytes = common::sample();
    let pex = Pex::parse(&bytes).expect("parse");
    assert_eq!(pex.write().expect("write"), bytes);
}

#[test]
fn rejects_bad_magic_with_offset() {
    let mut bytes = common::sample();
    bytes[0] = 0;
    let err = Pex::parse(&bytes).unwrap_err();
    assert_eq!(err.offset(), 0);
}

#[test]
fn truncation_reports_offset() {
    let bytes = common::sample();
    let err = Pex::parse(&bytes[..bytes.len() - 3]).unwrap_err();
    assert!(err.offset() <= bytes.len());
}

#[test]
fn disassembles_sample() {
    let pex = Pex::parse(&common::sample()).expect("parse");
    let text = sky_pex::disassemble(&pex);
    for needle in [
        ".source \"Sample.psc\"",
        ".object Sample ObjectReference",
        ".autoState",
        ".variable ::x_var Int",
        ".initialValue Int 42",
        ".property Prop Int",
        ".autoVar ::x_var",
        ".function OnActivate",
        "IAdd ::temp x 7",
        "CallStatic Debug Notification ::temp \"hello\"",
        "CallMethod GetState x ::temp",
        "Return 5",
        ".function GetState native",
        ".endObject",
    ] {
        assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
    }
}
