//! Synthetic `LCTN` records and the location fields of placed references.

use sky_esp::Record;

use super::*;
use crate::location::*;

fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend((data.len() as u16).to_le_bytes());
    v.extend(data);
    v
}

fn rec(sig: &[u8; 4], form_id: u32, subs: &[Vec<u8>]) -> Vec<u8> {
    let body = subs.concat();
    let mut v = sig.to_vec();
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

fn grid(form: &[u32], y: i16, x: i16) -> Vec<u8> {
    let mut d = u32s(form);
    d.extend(y.to_le_bytes());
    d.extend(x.to_le_bytes());
    d
}

#[test]
fn location_lists_merge_master_added_and_removed() {
    let mut ep = u32s(&[0x30, 0x31]);
    ep.extend([1, 9, 8, 7]);
    let bytes = rec(
        b"LCTN",
        0x500,
        &[
            sub(b"EDID", b"WhiterunLocation\0"),
            sub(b"ACPR", &grid(&[0x10, 0x3C], -1, 2)),
            sub(
                b"LCPR",
                &[grid(&[0x11, 0x3C], 0, 0), grid(&[0x12, 0x3C], 0, 1)].concat(),
            ),
            sub(b"RCPR", &u32s(&[0x12])),
            sub(b"LCUN", &u32s(&[0x40, 0x41, 0x500])),
            sub(b"LCSR", &grid(&[0x60, 0x20, 0x3C], 3, 4)),
            sub(b"ACSR", &grid(&[0x61, 0x21, 0x3C], 3, 4)),
            sub(b"RCSR", &u32s(&[0x20])),
            sub(b"LCEP", &ep),
            sub(b"FULL", b"Whiterun\0"),
            sub(b"KSIZ", &u32s(&[1])),
            sub(b"KWDA", &u32s(&[0x70])),
            sub(b"PNAM", &u32s(&[0x501])),
            sub(b"MNAM", &u32s(&[0x80])),
            sub(b"RNAM", &1000.0f32.to_le_bytes()),
            sub(b"CNAM", &[1, 2, 3, 4]),
        ],
    );
    let b = body(&bytes);
    let l = Lctn::decode(b, false).unwrap();
    assert_eq!(l.edid, "WhiterunLocation");
    assert_eq!(l.parent, Some(FormRef(0x501)));
    assert_eq!(l.keywords.forms, vec![FormRef(0x70)]);
    let p: Vec<_> = l.persistent_refs().iter().map(|r| r.reference.0).collect();
    assert_eq!(p, vec![0x11, 0x10]);
    assert_eq!(l.added_persistent[0].grid_y, -1);
    assert_eq!(l.added_persistent[0].grid_x, 2);
    let s = l.special_refs();
    assert_eq!(s.len(), 1);
    assert_eq!(
        (s[0].ref_type, s[0].reference),
        (FormRef(0x61), FormRef(0x21))
    );
    assert_eq!(l.unique_actors()[0].actor, FormRef(0x41));
    assert_eq!(l.master_enable_points[0].parent, FormRef(0x31));
    assert_eq!(l.master_enable_points[0].flags, 1);
    assert_eq!(l.marker, Some(FormRef(0x80)));
    assert_eq!(l.radius, Some(1000.0));
    assert_eq!(l.unknown.len(), 1);
    assert_eq!(l.subrecords_raw(), b.data());
    assert!(matches!(decode(b, false).unwrap(), Some(Typed::Lctn(_))));
    let bad = body(&rec(b"LCTN", 0x502, &[sub(b"LCSR", &[0u8; 15])]));
    assert!(Lctn::decode(bad, false).is_err());
}

#[test]
fn placed_linked_refs_and_location_ref_types() {
    let bytes = rec(
        b"REFR",
        0x900,
        &[
            sub(b"NAME", &u32s(&[0x10])),
            sub(b"XLKR", &u32s(&[0x70, 0x901])),
            sub(b"XLKR", &u32s(&[0x902])),
            sub(b"XLRT", &u32s(&[0x60, 0x61])),
            sub(b"DATA", &[0u8; 24]),
        ],
    );
    let b = body(&bytes);
    let r = Refr::decode(b, false).unwrap().0;
    assert_eq!(
        r.linked_refs,
        vec![
            (Some(FormRef(0x70)), FormRef(0x901)),
            (None, FormRef(0x902))
        ]
    );
    assert_eq!(r.location_ref_types, vec![FormRef(0x60), FormRef(0x61)]);
    assert!(r.unknown.is_empty());
    let bad = body(&rec(b"REFR", 0x903, &[sub(b"XLKR", &[0u8; 6])]));
    assert!(Refr::decode(bad, false).is_err());
}
