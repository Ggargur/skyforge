//! Synthetic `FACT`, `RELA`, `FLST` and `LVLI` records, plus the lock and
//! location subrecords of placed references.

use sky_esp::Record;

use super::*;
use crate::lists::{Flst, Lvli};
use crate::social::{Fact, REACTION_ALLY, REACTION_ENEMY, Rela};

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

fn xnam(faction: u32, modifier: i32, reaction: u32) -> Vec<u8> {
    let mut d = faction.to_le_bytes().to_vec();
    d.extend(modifier.to_le_bytes());
    d.extend(reaction.to_le_bytes());
    sub(b"XNAM", &d)
}

#[test]
fn fact_relations_and_flags_round_trip() {
    let bytes = rec(
        b"FACT",
        0x100,
        &[
            sub(b"EDID", &zs("BanditFaction")),
            sub(b"FULL", &zs("Bandits")),
            xnam(0x200, -5, 1),
            xnam(0x201, 0, 2),
            sub(b"DATA", &u32s(&[0x4])),
            sub(b"CRVA", &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]),
        ],
    );
    let b = body(&bytes);
    let f = Fact::decode(b, false).expect("fact");
    assert_eq!(f.edid, "BanditFaction");
    assert_eq!(f.flags, Some(4));
    assert_eq!(f.relations.len(), 2);
    assert_eq!(f.relations[0].faction, FormRef(0x200));
    assert_eq!(f.relations[0].modifier, -5);
    assert_eq!(f.relations[0].reaction, REACTION_ENEMY);
    assert_eq!(f.relations[1].reaction, REACTION_ALLY);
    assert_eq!(f.unknown.len(), 2, "FULL and CRVA stay raw");
    assert_eq!(f.subrecords_raw(), b.data());
    assert!(matches!(decode(b, false), Ok(Some(Typed::Fact(_)))));
}

#[test]
fn fact_rejects_a_short_relation() {
    let bytes = rec(b"FACT", 1, &[sub(b"XNAM", &[0; 8])]);
    assert!(Fact::decode(body(&bytes), false).is_err());
}

#[test]
fn rela_rank_flags_and_association() {
    let mut d = u32s(&[0x10, 0x11]);
    d.extend([3, 9, 0, 0x80]);
    d.extend(0x1E74Fu32.to_le_bytes());
    let bytes = rec(b"RELA", 0x300, &[sub(b"DATA", &d)]);
    let b = body(&bytes);
    let r = Rela::decode(b, false).expect("rela");
    assert_eq!(r.parent, Some(FormRef(0x10)));
    assert_eq!(r.child, Some(FormRef(0x11)));
    assert_eq!(r.rank, Some(3));
    assert_eq!(r.flags, Some(0x8000));
    assert_eq!(r.association, Some(FormRef(0x1E74F)));
    assert_eq!(r.subrecords_raw(), b.data());
    assert!(matches!(decode(b, false), Ok(Some(Typed::Rela(_)))));
    let bad = rec(b"RELA", 1, &[sub(b"DATA", &[0; 12])]);
    assert!(Rela::decode(body(&bad), false).is_err());
}

#[test]
fn flst_collects_every_lnam_in_order() {
    let bytes = rec(
        b"FLST",
        0x400,
        &[
            sub(b"EDID", &zs("List")),
            sub(b"LNAM", &u32s(&[0x7])),
            sub(b"LNAM", &u32s(&[0x5])),
            sub(b"LNAM", &u32s(&[0x7])),
        ],
    );
    let b = body(&bytes);
    let l = Flst::decode(b, false).expect("flst");
    assert_eq!(l.edid, "List");
    assert_eq!(l.forms, [FormRef(7), FormRef(5), FormRef(7)]);
    assert_eq!(l.subrecords_raw(), b.data());
    assert!(matches!(decode(b, false), Ok(Some(Typed::Flst(_)))));
    let bad = rec(b"FLST", 1, &[sub(b"LNAM", &[1, 2, 3])]);
    assert!(Flst::decode(body(&bad), false).is_err());
}

#[test]
fn lvli_entries_chance_and_flags() {
    let mut lvlo = 5u16.to_le_bytes().to_vec();
    lvlo.extend([0, 0]);
    lvlo.extend(0x55u32.to_le_bytes());
    lvlo.extend(3u16.to_le_bytes());
    lvlo.extend([0xAA, 0xBB]);
    let bytes = rec(
        b"LVLI",
        0x500,
        &[
            sub(b"EDID", &zs("LItem")),
            sub(b"LVLD", &[25]),
            sub(b"LVLF", &[3]),
            sub(b"LLCT", &[1]),
            sub(b"LVLO", &lvlo),
        ],
    );
    let b = body(&bytes);
    let l = Lvli::decode(b, false).expect("lvli");
    assert_eq!(l.chance_none, Some(25));
    assert_eq!(l.flags, Some(3));
    assert_eq!(l.entries.len(), 1);
    assert_eq!(l.entries[0].level, 5);
    assert_eq!(l.entries[0].form, FormRef(0x55));
    assert_eq!(l.entries[0].count, 3);
    assert_eq!(l.subrecords_raw(), b.data());
    assert!(matches!(decode(b, false), Ok(Some(Typed::Lvli(_)))));
    let bad = rec(b"LVLI", 1, &[sub(b"LVLO", &[0; 8])]);
    assert!(Lvli::decode(body(&bad), false).is_err());
}

fn placed(subs: &[Vec<u8>]) -> Vec<u8> {
    let mut all = vec![sub(b"NAME", &u32s(&[0x99]))];
    all.extend_from_slice(subs);
    rec(b"REFR", 0x600, &all)
}

#[test]
fn placed_lock_and_location_subrecords() {
    let mut xloc = vec![75, 1, 2, 3];
    xloc.extend(0x42u32.to_le_bytes());
    xloc.push(4);
    xloc.extend([0u8; 11]);
    let bytes = placed(&[
        sub(b"XLOC", &xloc),
        sub(b"XLCN", &u32s(&[0x70])),
        sub(b"XLRL", &u32s(&[0x71])),
    ]);
    let b = body(&bytes);
    let r = Refr::decode(b, false).expect("refr").0;
    let lock = r.lock.expect("lock");
    assert_eq!(lock.level, 75);
    assert_eq!(lock.key, FormRef(0x42));
    assert_eq!(lock.flags, 4);
    assert_eq!(r.persistent_location, Some(FormRef(0x70)));
    assert_eq!(r.location_reference, Some(FormRef(0x71)));
    assert!(r.unknown.is_empty());
    let raw = emit_subrecords(&r.subrecords);
    assert_eq!(raw, b.data());

    // The shorter lock block of older files decodes too.
    let short = placed(&[sub(b"XLOC", &xloc[..12])]);
    let lock = Refr::decode(body(&short), false)
        .expect("refr")
        .0
        .lock
        .expect("lock");
    assert_eq!((lock.level, lock.key, lock.flags), (75, FormRef(0x42), 4));
    let bad = placed(&[sub(b"XLOC", &xloc[..6])]);
    assert!(Refr::decode(body(&bad), false).is_err());
}
