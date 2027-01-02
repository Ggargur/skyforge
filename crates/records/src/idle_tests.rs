//! Synthetic `IDLE` and `FURN` records.

use sky_esp::Record;

use super::*;
use crate::idle::*;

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

fn zs(s: &str) -> Vec<u8> {
    let mut v = s.as_bytes().to_vec();
    v.push(0);
    v
}

fn u32s(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// `IsFurnitureEntryType == 0x10000` run on the subject.
fn ctda_entry_front() -> Vec<u8> {
    let mut d = vec![0u8; 32];
    d[4..8].copy_from_slice(&1.0f32.to_le_bytes());
    d[8..10].copy_from_slice(&614u16.to_le_bytes());
    d[12..16].copy_from_slice(&0x10000u32.to_le_bytes());
    d[28..32].copy_from_slice(&(-1i32).to_le_bytes());
    d
}

#[test]
fn idle_reads_its_place_in_the_tree_event_and_conditions() {
    let b = rec(
        b"IDLE",
        0x3B0D1,
        &[
            sub(b"EDID", &zs("EnterChairFront")),
            sub(b"CTDA", &ctda_entry_front()),
            sub(b"DNAM", &zs("Actors\\Character\\Behaviors\\0_Master.hkx")),
            sub(b"ENAM", &zs("IdleChairFrontEnter")),
            sub(b"ANAM", &u32s(&[0x1379F, 0x3B06F])),
            sub(b"DATA", &[0, 0, 0, 0xC1, 0, 0]),
        ],
    );
    let i = Idle::decode(body(&b), false).expect("decode");
    assert_eq!(i.edid, "EnterChairFront");
    assert_eq!(i.event, "IdleChairFrontEnter");
    assert_eq!(i.behavior, "Actors\\Character\\Behaviors\\0_Master.hkx");
    assert_eq!((i.parent, i.previous), (FormRef(0x1379F), FormRef(0x3B06F)));
    assert_eq!(i.conditions.len(), 1);
    assert_eq!(i.conditions[0].function, 614);
    assert_eq!(i.data, Some([0, 0, 0, 0xC1, 0, 0]));
    assert!(i.unknown.is_empty());
    assert_eq!(emit_subrecords(&i.subrecords), b[24..].to_vec());
}

#[test]
fn furniture_reads_used_markers_disabled_entries_and_entry_points() {
    let b = rec(
        b"FURN",
        0xB9E5C,
        &[
            sub(b"EDID", &zs("CommonChair02L")),
            sub(
                b"OBND",
                &[0xEC, 0xFF, 0xEE, 0xFF, 0, 0, 20, 0, 18, 0, 90, 0],
            ),
            sub(b"KSIZ", &u32s(&[1])),
            sub(b"KWDA", &u32s(&[0x88106])),
            sub(b"PNAM", &[0; 4]),
            sub(b"FNAM", &[0; 2]),
            sub(b"KNAM", &u32s(&[0x13794])),
            sub(b"MNAM", &u32s(&[0x4000_0001])),
            sub(b"WBDT", &[0, 0xFF]),
            sub(b"ENAM", &u32s(&[0])),
            sub(b"NAM0", &[0, 0, 7, 0]),
            sub(b"FNMK", &u32s(&[0x1234])),
            sub(b"FNPR", &[1, 0, 0x0D, 0]),
        ],
    );
    let f = Furn::decode(body(&b), false).expect("decode");
    assert_eq!(f.edid, "CommonChair02L");
    let b = f.bounds.expect("bounds");
    assert_eq!((b.min, b.max), ([-20, -18, 0], [20, 18, 90]));
    assert_eq!(f.keywords.forms, vec![FormRef(0x88106)]);
    assert!(f.uses_marker(0) && !f.uses_marker(1));
    assert_eq!(
        f.markers,
        vec![MarkerEntry {
            index: 0,
            disabled: 7,
            keyword: Some(FormRef(0x1234)),
        }]
    );
    // Front, behind and right disabled: entered from the left only.
    assert_eq!(f.disabled_entries(0), 7);
    assert_eq!(f.disabled_entries(1), 0);
    assert_eq!(f.entry_points, vec![(1, 0x0D)]);
    assert_eq!(f.workbench, Some((0, -1)));
}
