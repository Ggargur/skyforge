use crate::common;
use common::*;
use sky_pex::{ArgKind, Error, Instruction, Opcode, Pex, PropertyBody, Value, WriteError};

fn parse_fn(n: u16, instrs: &[u8]) -> Result<Pex, Error> {
    Pex::parse(&object_file(&one_function(&fn_bytes(0, n, instrs)), None))
}

#[test]
fn bad_opcode() {
    let e = parse_fn(1, &[36]).unwrap_err();
    assert!(matches!(e, Error::BadOpcode { opcode: 36, .. }), "{e:?}");
    assert!(e.offset() > 0);
}

#[test]
fn bad_value_type() {
    let e = parse_fn(1, &[26, 9]).unwrap_err(); // Return <tag 9>
    assert!(matches!(e, Error::BadValueType { tag: 9, .. }), "{e:?}");
}

#[test]
fn bad_bool() {
    let e = parse_fn(1, &[26, 5, 2]).unwrap_err();
    assert!(matches!(e, Error::BadBool { value: 2, .. }), "{e:?}");
}

#[test]
fn bad_vararg_count() {
    // CallParent a b then count = Int(-1)
    let mut i = vec![24];
    var_ident(&mut i, 0);
    var_ident(&mut i, 0);
    var_int(&mut i, -1);
    let e = parse_fn(1, &i).unwrap_err();
    assert!(matches!(e, Error::BadVarargCount { .. }), "{e:?}");
    // count of the wrong kind
    let mut i = vec![24];
    var_ident(&mut i, 0);
    var_ident(&mut i, 0);
    var_ident(&mut i, 0);
    let e = parse_fn(1, &i).unwrap_err();
    assert!(matches!(e, Error::BadVarargCount { .. }), "{e:?}");
}

#[test]
fn object_size_mismatch() {
    let f = one_function(&fn_bytes(0, 0, &[]));
    let good = object_file(&f, None);
    assert!(Pex::parse(&good).is_ok());
    let e = Pex::parse(&object_file(&f, Some(7))).unwrap_err();
    assert!(
        matches!(e, Error::ObjectSizeMismatch { declared: 7, .. }),
        "{e:?}"
    );
}

#[test]
fn unsupported_game_and_trailing() {
    let mut b = object_file(&one_function(&fn_bytes(0, 0, &[])), None);
    b[7] = 2; // game id low byte
    assert!(matches!(
        Pex::parse(&b).unwrap_err(),
        Error::UnsupportedVersion { game_id: 2, .. }
    ));
    let mut b = object_file(&one_function(&fn_bytes(0, 0, &[])), None);
    b.push(0);
    let e = Pex::parse(&b).unwrap_err();
    assert!(matches!(e, Error::TrailingData { extra: 1, .. }));
    assert_eq!(e.offset(), b.len() - 1);
    assert!(
        Error::BadMagic {
            offset: 0,
            found: 1
        }
        .to_string()
        .contains("offset 0")
    );
}

#[test]
fn property_flag_shapes_round_trip() {
    let g = fn_bytes(0, 0, &[]);
    for (flags, n) in [(0u8, 0), (1, 1), (2, 1), (3, 2)] {
        let rest: Vec<u8> = g.repeat(n);
        let bytes = object_file(&one_property(flags, &rest), None);
        let pex = Pex::parse(&bytes).expect("parse");
        let p = &pex.objects[0].properties[0];
        assert_eq!(p.getter().is_some(), flags & 1 != 0);
        assert_eq!(p.setter().is_some(), flags & 2 != 0);
        assert_eq!(pex.write().expect("write"), bytes);
    }
}

#[test]
fn inconsistent_property_flags_are_normalised_from_body() {
    let g = fn_bytes(0, 0, &[]);
    let bytes = object_file(&one_property(1, &g), None);
    let mut pex = Pex::parse(&bytes).expect("parse");
    // claim read+write, but only a getter exists: the body wins.
    pex.objects[0].properties[0].flags = 3;
    assert_eq!(pex.write().expect("write"), bytes);
    // claim autovar while the body has functions: still functions.
    pex.objects[0].properties[0].flags = 7;
    assert_eq!(pex.write().expect("write"), bytes);
    // an autovar body always writes the autovar bit
    let bytes = object_file(&one_property(7, &[0, 0]), None);
    let mut pex = Pex::parse(&bytes).expect("parse");
    assert!(matches!(
        pex.objects[0].properties[0].body,
        PropertyBody::AutoVar(0)
    ));
    pex.objects[0].properties[0].flags = 3;
    assert_eq!(pex.write().expect("write"), bytes);
}

#[test]
fn write_rejects_counts_over_u16() {
    let mut pex = Pex::parse(&common::sample()).expect("parse");
    pex.strings = vec![Vec::new(); 70_000];
    assert!(matches!(
        pex.write().unwrap_err(),
        WriteError::TooLarge {
            what: "string table",
            len: 70_000
        }
    ));
    let mut pex = Pex::parse(&common::sample()).expect("parse");
    pex.source = vec![b'a'; 65_536];
    assert!(matches!(
        pex.write().unwrap_err(),
        WriteError::TooLarge { .. }
    ));
}

#[test]
fn lookup_helpers_are_case_insensitive() {
    let pex = Pex::parse(&common::sample()).expect("parse");
    let o = pex.find_object("sAmPlE").expect("object");
    assert!(pex.find_object("nope").is_none());
    let auto = pex.find_state(o, "NONE").expect("state");
    assert!(pex.find_function(auto, "onactivate").is_some());
    assert!(pex.find_function(auto, "missing").is_none());
    assert!(pex.find_property(o, "PROP").is_some());
}

#[test]
fn arg_validation() {
    let ok = Instruction {
        op: Opcode::IAdd,
        args: vec![Value::Identifier(1), Value::Int(2), Value::Identifier(3)],
        varargs: vec![],
    };
    assert_eq!(ok.validate_args(), Ok(()));
    let mut bad = ok.clone();
    bad.args.pop();
    assert!(bad.validate_args().is_err());
    let mut bad = ok.clone();
    bad.args[0] = Value::Int(5); // dest must be an identifier
    let e = bad.validate_args().unwrap_err();
    assert!(e.to_string().contains("argument 0"), "{e}");
    let jmp = Instruction {
        op: Opcode::Jmp,
        args: vec![Value::Identifier(0)],
        varargs: vec![],
    };
    assert!(jmp.validate_args().is_err());
    let extra = Instruction {
        op: Opcode::IAdd,
        args: ok.args.clone(),
        varargs: vec![Value::Null],
    };
    assert!(extra.validate_args().is_err());
    assert_eq!(Opcode::Jmp.arg_kinds(), &[ArgKind::Int]);
}
