//! Synthetic `PACK` records: an instance and a template, laid out like the
//! vanilla `WhiterunInnkeeperPackage` and `Sandbox`.

use sky_esp::Record;

use super::*;
use crate::package::*;

fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend((data.len() as u16).to_le_bytes());
    v.extend(data);
    v
}

fn rec(form_id: u32, subs: &[Vec<u8>]) -> Vec<u8> {
    let body = subs.concat();
    let mut v = b"PACK".to_vec();
    v.extend((body.len() as u32).to_le_bytes());
    v.extend(0u32.to_le_bytes());
    v.extend(form_id.to_le_bytes());
    v.extend([0u8; 8]);
    v.extend(body);
    v
}

fn body(bytes: &[u8]) -> &'static RecordBody<'static> {
    let bytes: &'static [u8] = Vec::leak(bytes.to_vec());
    let rec = Record::parse(bytes).expect("record");
    Box::leak(Box::new(RecordBody::new(&rec).expect("body")))
}

fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn ctda(function: u16) -> Vec<u8> {
    let mut d = vec![0u8; 32];
    d[4..8].copy_from_slice(&1f32.to_le_bytes());
    d[8..10].copy_from_slice(&function.to_le_bytes());
    d
}

fn events() -> Vec<Vec<u8>> {
    let mut v = Vec::new();
    for sig in [b"POBA", b"POEA", b"POCA"] {
        v.push(sub(sig, &[]));
        v.push(sub(b"INAM", &u32s(&[0])));
        v.push(sub(b"PDTO", &u32s(&[0, 0])));
    }
    v
}

#[test]
fn package_instance_decodes_schedule_values_and_round_trips() {
    let mut subs = vec![
        sub(b"EDID", b"WhiterunInnkeeperPackage\0"),
        sub(b"PKDT", &[0, 0x20, 0, 0, 18, 0, 2, 0xff, 0xef, 0, 0, 0]),
        // 22:00 for 8 hours on weekdays; stray bytes in the unused field.
        sub(
            b"PSDT",
            &[0xff, 7, 0, 22, 0xff, b'a', b'b', b'c', 0xe0, 1, 0, 0],
        ),
        sub(b"CTDA", &ctda(72)),
        sub(b"CNAM", &u32s(&[0x55])),
        sub(b"PKCU", &u32s(&[3, 0x1C254, 10])),
        sub(b"ANAM", b"Location\0"),
        sub(b"PLDT", &u32s(&[0, 0x2BE15, 100])),
        sub(b"ANAM", b"Bool\0"),
        sub(b"CNAM", &[1]),
        sub(b"ANAM", b"Float\0"),
        sub(b"CNAM", &50f32.to_le_bytes()),
        sub(b"ANAM", b"SingleRef\0"),
        sub(b"PTDA", &u32s(&[0, 0x14, 0])),
        sub(b"UNAM", &[0]),
        sub(b"UNAM", &[1]),
        sub(b"UNAM", &[2]),
        sub(b"UNAM", &[3]),
        sub(b"XNAM", &[0x20]),
    ];
    subs.extend(events());
    // The owner quest comes after the events.
    subs.push(sub(b"QNAM", &u32s(&[0x7A])));
    let bytes = rec(0x18959, &subs);
    let b = body(&bytes);
    let v = Pack::decode(b, false).expect("decode");
    assert_eq!(v.edid, "WhiterunInnkeeperPackage");
    let g = v.general.expect("PKDT");
    assert_eq!((g.kind, g.preferred_speed, g.flags), (18, 2, 0x2000));
    assert!(!v.is_template());
    let s = v.schedule.expect("PSDT");
    assert_eq!((s.month, s.day_of_week, s.date), (-1, 7, 0));
    assert_eq!((s.hour, s.minute, s.duration), (22, -1, 480));
    assert_eq!(v.conditions.len(), 1);
    assert_eq!(v.combat_style, Some(FormRef(0x55)));
    assert_eq!(v.template.map(|t| t.template), Some(FormRef(0x1C254)));
    assert_eq!(v.inputs.len(), 4);
    assert_eq!(
        v.input_of_kind("Location", 0),
        Some(&InputValue::Location(PackageLocation {
            kind: 0,
            target: 0x2BE15,
            radius: 100
        }))
    );
    assert_eq!(v.input_of_kind("bool", 0), Some(&InputValue::Bool(true)));
    assert_eq!(v.input_of_kind("Float", 0), Some(&InputValue::Float(50.0)));
    assert!(matches!(
        v.input_of_kind("SingleRef", 0),
        Some(InputValue::Target(PackageTarget { target: 0x14, .. }))
    ));
    assert_eq!(v.input_indexes, vec![0, 1, 2, 3]);
    assert_eq!(v.marker, Some(0x20));
    assert_eq!(v.owner_quest, Some(FormRef(0x7A)));
    assert!(v.on_begin.is_some() && v.on_end.is_some() && v.on_change.is_some());
    assert!(v.unknown.iter().all(|s| &s.signature.0 == b"PDTO"));
    assert_eq!(Typed::Pack(v).subrecords_raw(), b.data());
}

#[test]
fn package_template_decodes_its_procedure_tree_and_inputs() {
    let mut subs = vec![
        sub(b"EDID", b"Sandbox\0"),
        sub(b"PKDT", &[0, 0, 0, 0, 19, 0, 2, 0, 0xf7, 0xfe, 0, 0]),
        sub(b"PSDT", &[0xff, 0xff, 0, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 0]),
        sub(b"PKCU", &u32s(&[2, 0, 10])),
        sub(b"ANAM", b"Location\0"),
        sub(b"PLDT", &u32s(&[3, 0, 512])),
        sub(b"ANAM", b"Bool\0"),
        sub(b"CNAM", &[0]),
        sub(b"UNAM", &[0]),
        sub(b"UNAM", &[1]),
        sub(b"XNAM", &[0x20]),
        sub(b"ANAM", b"Sequence\0"),
        sub(b"CITC", &u32s(&[0])),
        sub(b"PRCB", &u32s(&[2, 0])),
        sub(b"ANAM", b"Procedure\0"),
        sub(b"CITC", &u32s(&[1])),
        sub(b"CTDA", &ctda(14)),
        sub(b"PNAM", b"Travel\0"),
        sub(b"FNAM", &u32s(&[0])),
        sub(b"PKC2", &[0]),
        sub(b"ANAM", b"Procedure\0"),
        sub(b"CITC", &u32s(&[0])),
        sub(b"PNAM", b"Sandbox\0"),
        sub(b"FNAM", &u32s(&[0])),
        sub(b"PKC2", &[0]),
        sub(b"PKC2", &[1]),
        // Sets Hellos, clears Idle Chatter; a speed and padding follow.
        sub(
            b"PFO2",
            &[0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0x80, 0, 1, 0, 0, 0],
        ),
        sub(b"UNAM", &[0]),
        sub(b"BNAM", b"Location\0"),
        sub(b"PNAM", &u32s(&[1])),
        sub(b"UNAM", &[1]),
        sub(b"BNAM", b"Allow Eating\0"),
        sub(b"PNAM", &u32s(&[1])),
    ];
    subs.extend(events());
    let bytes = rec(0x1C254, &subs);
    let b = body(&bytes);
    let v = Pack::decode(b, false).expect("decode");
    assert!(v.is_template());
    assert_eq!(v.branches.len(), 3);
    assert_eq!(
        v.procedures().collect::<Vec<_>>(),
        vec!["Travel", "Sandbox"]
    );
    assert_eq!(v.branches[0].root, Some((2, 0)));
    assert_eq!(v.branches[1].conditions.len(), 1);
    assert_eq!(v.branches[2].inputs, vec![0, 1]);
    let over = v.branches[2].interrupts;
    assert_eq!((over.set, over.clear), (1, 0x80));
    assert_eq!(over.apply(0x82), 0x03);
    assert_eq!(v.branches[1].interrupts, Default::default());
    assert_eq!(v.definitions.len(), 2);
    assert_eq!(v.definitions[1].name.as_deref(), Some("Allow Eating"));
    assert_eq!(v.definitions[1].flags, Some(1));
    assert_eq!(Typed::Pack(v).subrecords_raw(), b.data());
}

#[test]
fn an_override_of_the_wrong_length_is_an_error() {
    for (sig, len) in [(b"PFOR", 11), (b"PFOR", 16), (b"PFO2", 12), (b"PFO2", 17)] {
        let bytes = rec(
            1,
            &[
                sub(b"XNAM", &[0x20]),
                sub(b"ANAM", b"Procedure\0"),
                sub(sig, &vec![0; len]),
            ],
        );
        assert!(Pack::decode(body(&bytes), false).is_err(), "{sig:?} {len}");
    }
}

#[test]
fn truncated_package_fields_are_errors() {
    let bytes = rec(1, &[sub(b"PSDT", &[0xff; 11])]);
    assert!(Pack::decode(body(&bytes), false).is_err());
    let bytes = rec(
        1,
        &[
            sub(b"PKCU", &u32s(&[1, 2, 3])),
            sub(b"ANAM", b"Location\0"),
            sub(b"PLDT", &[0; 8]),
        ],
    );
    assert!(Pack::decode(body(&bytes), false).is_err());
}
