//! VMAD (script attachment) tests with synthetic bytes.

use super::vmad::*;
use crate::field::FormRef;

fn w(s: &str) -> Vec<u8> {
    let mut v = (s.len() as u16).to_le_bytes().to_vec();
    v.extend(s.as_bytes());
    v
}

fn header(version: i16, format: i16, scripts: u16) -> Vec<u8> {
    let mut v = version.to_le_bytes().to_vec();
    v.extend(format.to_le_bytes());
    v.extend(scripts.to_le_bytes());
    v
}

/// Object value in format 2: unused u16, alias i16, FormID.
fn obj2(form: u32, alias: i16) -> Vec<u8> {
    let mut v = 0u16.to_le_bytes().to_vec();
    v.extend(alias.to_le_bytes());
    v.extend(form.to_le_bytes());
    v
}

/// A version-5 script with every property type.
fn rich_script() -> Vec<u8> {
    let mut s = w("MyScript");
    s.push(0); // status: local
    s.extend(10u16.to_le_bytes());
    let mut prop = |name: &str, ty: u8, value: Vec<u8>| {
        s.extend(w(name));
        s.push(ty);
        s.push(1); // edited
        s.extend(value);
    };
    prop("Obj", 1, obj2(0x0100_0ABC, -1));
    prop("Str", 2, w("hello"));
    prop("Int", 3, (-7i32).to_le_bytes().to_vec());
    prop("Flt", 4, 2.5f32.to_le_bytes().to_vec());
    prop("Bool", 5, vec![1]);
    let mut objs = 2u32.to_le_bytes().to_vec();
    objs.extend(obj2(0x14, -1));
    objs.extend(obj2(0x0100_0D00, 3));
    prop("Objs", 11, objs);
    let mut strs = 1u32.to_le_bytes().to_vec();
    strs.extend(w("x"));
    prop("Strs", 12, strs);
    let mut ints = 2u32.to_le_bytes().to_vec();
    ints.extend(1i32.to_le_bytes());
    ints.extend(2i32.to_le_bytes());
    prop("Ints", 13, ints);
    let mut flts = 1u32.to_le_bytes().to_vec();
    flts.extend(0.5f32.to_le_bytes());
    prop("Flts", 14, flts);
    let mut bools = 2u32.to_le_bytes().to_vec();
    bools.extend([0, 1]);
    prop("Bools", 15, bools);
    s
}

#[test]
fn decodes_scripts_and_every_property_type() {
    let mut d = header(5, 2, 1);
    d.extend(rich_script());
    let v = Vmad::decode(&d, FragmentKind::None).unwrap();
    assert_eq!((v.version, v.object_format), (5, 2));
    assert_eq!(v.scripts.len(), 1);
    let s = &v.scripts[0];
    assert_eq!(s.name.as_str(), "MyScript");
    assert_eq!(s.status, Some(0));
    let p = |n: &str| {
        &s.properties
            .iter()
            .find(|p| p.name.as_str() == n)
            .unwrap()
            .value
    };
    assert_eq!(
        p("Obj"),
        &PropertyValue::Object(ObjectValue {
            form: FormRef(0x0100_0ABC),
            alias: -1,
            unused: 0
        })
    );
    assert_eq!(p("Str"), &PropertyValue::String(WStr(b"hello")));
    assert_eq!(p("Int"), &PropertyValue::Int(-7));
    assert_eq!(p("Flt"), &PropertyValue::Float(2.5));
    assert_eq!(p("Bool"), &PropertyValue::Bool(1));
    match p("Objs") {
        PropertyValue::ObjectArray(a) => {
            assert_eq!(a.len(), 2);
            assert_eq!(a[1].alias, 3);
            assert_eq!(a[1].form, FormRef(0x0100_0D00));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(p("Ints"), &PropertyValue::IntArray(vec![1, 2]));
    assert_eq!(p("Bools"), &PropertyValue::BoolArray(vec![0, 1]));
    assert_eq!(s.properties[0].status, Some(1));
    assert!(v.fragments.is_none());
    assert_eq!(v.encode().unwrap(), d);
}

#[test]
fn object_format_1_puts_the_form_first() {
    let mut d = header(5, 1, 1);
    d.extend(w("S"));
    d.push(0);
    d.extend(1u16.to_le_bytes());
    d.extend(w("P"));
    d.extend([1, 1]);
    d.extend(0x1234u32.to_le_bytes());
    d.extend((-1i16).to_le_bytes());
    d.extend(0u16.to_le_bytes());
    let v = Vmad::decode(&d, FragmentKind::None).unwrap();
    match &v.scripts[0].properties[0].value {
        PropertyValue::Object(o) => assert_eq!((o.form, o.alias), (FormRef(0x1234), -1)),
        other => panic!("{other:?}"),
    }
    assert_eq!(v.encode().unwrap(), d);
}

#[test]
fn version_3_has_no_status_bytes() {
    let mut d = header(3, 2, 1);
    d.extend(w("Old"));
    d.extend(1u16.to_le_bytes());
    d.extend(w("I"));
    d.push(3);
    d.extend(9i32.to_le_bytes());
    let v = Vmad::decode(&d, FragmentKind::None).unwrap();
    assert_eq!(v.scripts[0].status, None);
    assert_eq!(v.scripts[0].properties[0].status, None);
    assert_eq!(v.scripts[0].properties[0].value, PropertyValue::Int(9));
    assert_eq!(v.encode().unwrap(), d);
}

fn quest_vmad() -> Vec<u8> {
    let mut d = header(5, 2, 1);
    d.extend(w("QF_Test_01000D62"));
    d.push(0);
    d.extend(0u16.to_le_bytes());
    // Fragment section.
    d.push(2); // version
    d.extend(2u16.to_le_bytes());
    d.extend(w("QF_Test_01000D62"));
    for (stage, entry, frag) in [(10u16, 0i32, "Fragment_0"), (20, 1, "Fragment_2")] {
        d.extend(stage.to_le_bytes());
        d.extend(0i16.to_le_bytes());
        d.extend(entry.to_le_bytes());
        d.push(1);
        d.extend(w("QF_Test_01000D62"));
        d.extend(w(frag));
    }
    // One alias with one script and an alias-typed property.
    d.extend(1u16.to_le_bytes());
    d.extend(obj2(0x0100_0D62, 4));
    d.extend(5i16.to_le_bytes());
    d.extend(2i16.to_le_bytes());
    d.extend(1u16.to_le_bytes());
    d.extend(w("AliasScript"));
    d.push(0);
    d.extend(1u16.to_le_bytes());
    d.extend(w("Other"));
    d.extend([1, 1]);
    d.extend(obj2(0x0100_0D62, 7));
    d
}

#[test]
fn quest_fragments_and_alias_scripts() {
    let d = quest_vmad();
    let v = Vmad::decode(&d, FragmentKind::Quest).unwrap();
    let Some(Fragments::Quest(q)) = &v.fragments else {
        panic!("{:?}", v.fragments)
    };
    assert_eq!(q.file_name.as_str(), "QF_Test_01000D62");
    assert_eq!(q.stages.len(), 2);
    assert_eq!(q.stages[1].stage, 20);
    assert_eq!(q.stages[1].log_entry, 1);
    assert_eq!(q.stages[1].fragment.as_str(), "Fragment_2");
    assert_eq!(q.aliases.len(), 1);
    assert_eq!(q.aliases[0].object.alias, 4);
    assert_eq!(q.aliases[0].scripts[0].name.as_str(), "AliasScript");
    assert_eq!(v.encode().unwrap(), d);
}

#[test]
fn info_package_and_scene_fragments() {
    let frag = |d: &mut Vec<u8>, s: &str, f: &str| {
        d.push(1);
        d.extend(w(s));
        d.extend(w(f));
    };
    // INFO: begin + end.
    let mut d = header(5, 2, 0);
    d.push(2);
    d.push(0b11);
    d.extend(w("TIF_X"));
    frag(&mut d, "TIF_X", "Fragment_1");
    frag(&mut d, "TIF_X", "Fragment_2");
    let v = Vmad::decode(&d, FragmentKind::Info).unwrap();
    match &v.fragments {
        Some(Fragments::Info(f)) => {
            assert_eq!(f.flags, 3);
            assert_eq!(f.fragments[1].fragment.as_str(), "Fragment_2");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(v.encode().unwrap(), d);

    // PACK: change only.
    let mut d = header(5, 2, 0);
    d.push(2);
    d.push(0b100);
    d.extend(w("PF_X"));
    frag(&mut d, "PF_X", "Fragment_0");
    let v = Vmad::decode(&d, FragmentKind::Package).unwrap();
    assert!(matches!(&v.fragments, Some(Fragments::Package(f)) if f.fragments.len() == 1));
    assert_eq!(v.encode().unwrap(), d);

    // SCEN: begin, plus one phase fragment.
    let mut d = header(5, 2, 0);
    d.push(2);
    d.push(0b01);
    d.extend(w("SF_X"));
    frag(&mut d, "SF_X", "Fragment_0");
    d.extend(1u16.to_le_bytes());
    d.push(1); // phase flags
    d.push(3); // phase index
    d.extend([0, 0, 0]);
    frag(&mut d, "SF_X", "Fragment_5");
    let v = Vmad::decode(&d, FragmentKind::Scene).unwrap();
    match &v.fragments {
        Some(Fragments::Scene(s)) => {
            assert_eq!(s.fragments.len(), 1);
            assert_eq!(s.phases[0].index, 3);
            assert_eq!(s.phases[0].fragment.fragment.as_str(), "Fragment_5");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(v.encode().unwrap(), d);
}

#[test]
fn unknown_fragment_kinds_are_kept_raw_and_bad_input_errors() {
    let mut d = header(5, 2, 0);
    d.extend([9, 8, 7]);
    let v = Vmad::decode(&d, FragmentKind::Other).unwrap();
    assert_eq!(v.fragments, Some(Fragments::Raw(&[9, 8, 7][..])));
    assert_eq!(v.encode().unwrap(), d);
    // Trailing bytes on a record without fragments are an error.
    assert!(Vmad::decode(&d, FragmentKind::None).is_err());
    // Truncated and unknown property types are errors, never panics.
    assert!(Vmad::decode(&d[..3], FragmentKind::None).is_err());
    let mut bad = header(5, 2, 1);
    bad.extend(w("S"));
    bad.push(0);
    bad.extend(1u16.to_le_bytes());
    bad.extend(w("P"));
    bad.extend([42, 1]);
    assert!(Vmad::decode(&bad, FragmentKind::None).is_err());
}

#[test]
fn fragment_kind_follows_the_record_signature() {
    assert_eq!(FragmentKind::for_record(b"QUST"), FragmentKind::Quest);
    assert_eq!(FragmentKind::for_record(b"INFO"), FragmentKind::Info);
    assert_eq!(FragmentKind::for_record(b"PACK"), FragmentKind::Package);
    assert_eq!(FragmentKind::for_record(b"SCEN"), FragmentKind::Scene);
    assert_eq!(FragmentKind::for_record(b"PERK"), FragmentKind::Other);
    assert_eq!(FragmentKind::for_record(b"REFR"), FragmentKind::None);
}

#[test]
fn encoding_rejects_counts_that_do_not_fit() {
    let script = VmadScript {
        name: WStr(b"S"),
        status: Some(0),
        properties: vec![],
    };
    let too_many = Vmad {
        version: 5,
        object_format: 2,
        scripts: vec![script.clone(); 65_536],
        fragments: None,
    };
    assert!(too_many.encode().is_err());
    let long = vec![b'a'; 65_536];
    let long_name = Vmad {
        version: 5,
        object_format: 2,
        scripts: vec![VmadScript {
            name: WStr(&long),
            ..script
        }],
        fragments: None,
    };
    assert!(long_name.encode().is_err());
}
