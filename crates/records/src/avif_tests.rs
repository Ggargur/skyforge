//! Synthetic `AVIF` records: a skill with its learning values and a
//! three-node perk tree.

use sky_esp::Record;

use crate::avif::{Avif, PerkNode, SkillData};
use crate::field::{FormRef, RecordBody};
use crate::items::RecordView;
use crate::strings::LString;

fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend((data.len() as u16).to_le_bytes());
    v.extend(data);
    v
}

fn rec(subs: &[Vec<u8>]) -> &'static RecordBody<'static> {
    let body = subs.concat();
    let mut v = b"AVIF".to_vec();
    v.extend((body.len() as u32).to_le_bytes());
    v.extend(0u32.to_le_bytes());
    v.extend(0x44Fu32.to_le_bytes());
    v.extend([0u8; 8]);
    v.extend(body);
    let bytes: &'static [u8] = Vec::leak(v);
    let rec = Record::parse(bytes).expect("record");
    Box::leak(Box::new(RecordBody::new(&rec).expect("body")))
}

fn u32s(v: u32) -> Vec<u8> {
    v.to_le_bytes().to_vec()
}

fn f32s(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}

fn node(
    perk: u32,
    grid: (u32, u32),
    offset: (f32, f32),
    children: &[u32],
    index: u32,
) -> Vec<Vec<u8>> {
    let mut out = vec![
        sub(b"PNAM", &u32s(perk)),
        sub(b"FNAM", &u32s(1)),
        sub(b"XNAM", &u32s(grid.0)),
        sub(b"YNAM", &u32s(grid.1)),
        sub(b"HNAM", &f32s(&[offset.0])),
        sub(b"VNAM", &f32s(&[offset.1])),
        sub(b"SNAM", &u32s(0x44F)),
    ];
    out.extend(children.iter().map(|&c| sub(b"CNAM", &u32s(c))));
    out.push(sub(b"INAM", &u32s(index)));
    out
}

#[test]
fn a_skill_decodes_its_learning_and_its_perk_tree() {
    let mut subs = vec![
        sub(b"EDID", b"AVOneHanded\0"),
        sub(b"FULL", b"One-handed\0"),
        sub(b"DESC", b"Swords and maces.\0"),
        sub(b"ANAM", b"OneHanded\0"),
        sub(b"CNAM", &u32s(0)),
        sub(b"AVSK", &f32s(&[6.3, 0.0, 2.0, 0.0])),
    ];
    subs.extend(node(0, (0, 0), (0.0, 0.0), &[1], 0));
    subs.extend(node(0xBABE4, (2, 0), (0.25, -0.5), &[2], 1));
    subs.extend(node(0x52D50, (2, 1), (0.0, 0.0), &[], 2));
    let a = Avif::decode(rec(&subs), false).expect("decodes");
    assert_eq!(a.edid, "AVOneHanded");
    assert_eq!(a.full, Some(LString::Inline("One-handed".into())));
    assert_eq!(a.abbreviation.as_deref(), Some("OneHanded"));
    assert_eq!(a.category, Some(0));
    assert_eq!(
        a.skill,
        Some(SkillData {
            use_mult: 6.3,
            use_offset: 0.0,
            improve_mult: 2.0,
            improve_offset: 0.0
        })
    );
    assert_eq!(a.nodes.len(), 3);
    assert!(a.nodes[0].perk.is_null());
    assert_eq!(
        a.nodes[1],
        PerkNode {
            perk: FormRef(0xBABE4),
            flags: 1,
            grid: (2, 0),
            offset: (0.25, -0.5),
            skill: Some(FormRef(0x44F)),
            children: vec![2],
            index: 1,
        }
    );
    assert!(a.nodes[2].children.is_empty());
    // Byte for byte.
    assert_eq!(crate::emit_subrecords(&a.subrecords), subs.concat());
}

#[test]
fn a_node_field_before_any_node_is_refused() {
    let subs = [sub(b"EDID", b"AVBad\0"), sub(b"XNAM", &u32s(1))];
    assert!(Avif::decode(rec(&subs), false).is_err());
    let short = [sub(b"AVSK", &f32s(&[1.0, 2.0]))];
    assert!(Avif::decode(rec(&short), false).is_err());
}
