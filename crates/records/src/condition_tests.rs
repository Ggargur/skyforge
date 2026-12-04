//! Synthetic `CTDA` conditions: fields, flags and byte-exact round trip.

use crate::condition::*;
use crate::field::FormRef;

fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend((data.len() as u16).to_le_bytes());
    v.extend(data);
    v
}

#[allow(clippy::too_many_arguments)]
fn ctda(
    kind: u8,
    value: u32,
    function: u16,
    p1: u32,
    p2: u32,
    run_on: u32,
    reference: u32,
    p3: i32,
) -> Vec<u8> {
    let mut d = vec![kind, 0xAA, 0xBB, 0xCC];
    d.extend(value.to_le_bytes());
    d.extend(function.to_le_bytes());
    d.extend([0x11, 0x22]);
    d.extend(p1.to_le_bytes());
    d.extend(p2.to_le_bytes());
    d.extend(run_on.to_le_bytes());
    d.extend(reference.to_le_bytes());
    d.extend(p3.to_le_bytes());
    d
}

#[test]
fn decodes_operator_flags_value_function_and_params() {
    // GetStageDone(quest 0x1234, 10) >= 1.0, OR, swap subject and target.
    let d = ctda(
        0x60 | FLAG_OR | FLAG_SWAP_SUBJECT_TARGET,
        1.0f32.to_bits(),
        59,
        0x1234,
        10,
        2,
        0x14,
        -1,
    );
    let c = Condition::decode(&d).unwrap();
    assert_eq!(c.operator(), Some(Operator::GreaterOrEqual));
    assert!(c.is_or());
    assert!(c.swaps_subject_target());
    assert!(!c.uses_global());
    assert!(!c.uses_aliases());
    assert!(!c.uses_packdata());
    assert_eq!(c.comparison(), Comparison::Float(1.0));
    assert_eq!(c.function, 59);
    assert_eq!(c.function_name(), Some("GetStageDone"));
    assert_eq!((c.param1, c.param2), (0x1234, 10));
    assert_eq!(c.run_on(), RunOn::Reference);
    assert_eq!(c.reference, FormRef(0x14));
    assert_eq!(c.param3, -1);
    assert_eq!(c.to_bytes().as_slice(), d.as_slice());
}

#[test]
fn every_operator_and_the_global_comparison() {
    for (bits, op) in [
        (0x00, Operator::Equal),
        (0x20, Operator::NotEqual),
        (0x40, Operator::Greater),
        (0x60, Operator::GreaterOrEqual),
        (0x80, Operator::Less),
        (0xA0, Operator::LessOrEqual),
    ] {
        let c = Condition::decode(&ctda(bits, 0, 0, 0, 0, 0, 0, -1)).unwrap();
        assert_eq!(c.operator(), Some(op));
    }
    assert_eq!(
        Condition::decode(&ctda(0xC0, 0, 0, 0, 0, 0, 0, -1))
            .unwrap()
            .operator(),
        None
    );
    let c = Condition::decode(&ctda(
        FLAG_USE_GLOBAL | FLAG_USE_ALIASES | FLAG_USE_PACKDATA,
        0x800,
        74,
        0,
        0,
        0,
        0,
        -1,
    ))
    .unwrap();
    assert!(c.uses_global() && c.uses_aliases() && c.uses_packdata());
    assert_eq!(c.comparison(), Comparison::Global(FormRef(0x800)));
}

#[test]
fn run_on_types_and_alias_target() {
    for (v, r) in [
        (0, RunOn::Subject),
        (1, RunOn::Target),
        (2, RunOn::Reference),
        (3, RunOn::CombatTarget),
        (4, RunOn::LinkedReference),
        (5, RunOn::QuestAlias),
        (6, RunOn::PackageData),
        (7, RunOn::EventData),
        (9, RunOn::Unknown(9)),
    ] {
        let c = Condition::decode(&ctda(0, 0, 0, 0, 0, v, 0, 3)).unwrap();
        assert_eq!(c.run_on(), r);
    }
}

#[test]
fn odd_sizes_keep_their_bytes() {
    // Short: the fields read are zero-padded; long: the extra bytes are
    // kept. Either way the payload is written back as stored.
    let mut short = ctda(0, 0, 72, 0x14, 0, 0, 0, -1);
    short.truncate(28);
    let c = Condition::decode(&short).unwrap();
    assert_eq!(c.function, 72);
    assert_eq!(c.param1, 0x14);
    assert_eq!(c.param3, 0);
    assert_eq!(c.raw.as_deref(), Some(&short[..]));
    assert_eq!(c.emit(), sub(b"CTDA", &short));
    let mut long = ctda(0, 0, 72, 0x14, 0, 0, 0, -1);
    long.push(9);
    let c = Condition::decode(&long).unwrap().into_owned();
    assert_eq!(c.param3, -1);
    assert_eq!(c.emit(), sub(b"CTDA", &long));
    // A standard one has no raw copy.
    let c = Condition::decode(&ctda(0, 0, 72, 0x14, 0, 0, 0, -1)).unwrap();
    assert!(c.raw.is_none());
}

#[test]
fn list_attaches_cis_strings_and_round_trips() {
    let a = ctda(0, 0, 629, 0x900, 0, 0, 0, -1);
    let b = ctda(0, 0, 72, 0x14, 0, 0, 0, -1);
    let bytes = [
        sub(b"CTDA", &a),
        sub(b"CIS2", b"::Done_var\0"),
        sub(b"CTDA", &b),
        sub(b"CIS1", b"one\0"),
        sub(b"CIS2", b"two\0"),
    ]
    .concat();
    let mut list = Vec::new();
    for s in sky_esp::Subrecords::new(&bytes) {
        let s = s.unwrap();
        assert!(condition_field(&mut list, &s.signature.0, s.data).unwrap());
    }
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].cis1_str(), None);
    assert_eq!(list[0].cis2_str().as_deref(), Some("::Done_var"));
    assert_eq!(list[1].cis1_str().as_deref(), Some("one"));
    assert_eq!(list[1].cis2_str().as_deref(), Some("two"));
    let emitted: Vec<u8> = list.iter().flat_map(|c| c.emit()).collect();
    assert_eq!(emitted, bytes);
    // Other subrecords are not conditions.
    assert!(!condition_field(&mut list, b"CNAM", b"x\0").unwrap());
    // A CIS without a CTDA before it is an error.
    assert!(condition_field(&mut Vec::new(), b"CIS1", b"x\0").is_err());
    // Owned copies keep everything.
    let owned: Vec<Condition<'static>> = list.iter().map(|c| c.clone().into_owned()).collect();
    assert_eq!(owned, list);
}

#[test]
fn function_table_names_and_param_types() {
    assert_eq!(function_name(58), Some("GetStage"));
    assert_eq!(function_name(560), Some("HasKeyword"));
    assert_eq!(function_name(2), None);
    let f = function_info(629).unwrap();
    assert_eq!(f.name, "GetVMQuestVariable");
    assert_eq!(f.params, [ParamType::Form, ParamType::String]);
    assert_eq!(
        function_info(71).unwrap().params,
        [ParamType::Form, ParamType::None]
    );
    assert_eq!(function_info(566).unwrap().params[0], ParamType::Alias);
    assert_eq!(function_info(1).unwrap().params[0], ParamType::Reference);
}
