//! Unit tests with synthetic records.
#![allow(clippy::needless_borrow)]

use std::borrow::Cow;
use std::io::Write;

use sky_esp::{Record, Signature};
use sky_loadorder::{GlobalFormId, LoadOrder, PluginInfo};

use super::*;
use crate::items::GmstValue;
use crate::world::{CellLighting, CellLightingExtra, inherit};

fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend((data.len() as u16).to_le_bytes());
    v.extend(data);
    v
}

fn rec_flags(sig: &[u8; 4], flags: u32, form_id: u32, body: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend((body.len() as u32).to_le_bytes());
    v.extend(flags.to_le_bytes());
    v.extend(form_id.to_le_bytes());
    v.extend([0u8; 8]);
    v.extend(body);
    v
}

fn rec(sig: &[u8; 4], form_id: u32, subs: &[Vec<u8>]) -> Vec<u8> {
    rec_flags(sig, 0, form_id, &subs.concat())
}

fn zs(s: &str) -> Vec<u8> {
    let mut v = s.as_bytes().to_vec();
    v.push(0);
    v
}

fn f(x: f32) -> [u8; 4] {
    x.to_le_bytes()
}

fn le(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// Test-only: leaks the buffers so views can outlive the call.
fn body(bytes: &[u8]) -> &'static RecordBody<'static> {
    let bytes: &'static [u8] = Vec::leak(bytes.to_vec());
    let rec = Record::parse(bytes).expect("record");
    Box::leak(Box::new(RecordBody::new(&rec).expect("body")))
}

/// Decodes `bytes`, asserts the round trip, and returns nothing: used where
/// only the fidelity matters.
fn assert_round_trip(bytes: &[u8]) {
    let b = body(bytes);
    let t = decode(&b, false).unwrap().expect("supported");
    assert_eq!(t.subrecords_raw(), b.data());
}

fn weap_dnam() -> Vec<u8> {
    let mut d = vec![0u8; 100];
    d[0] = 1;
    d[4..8].copy_from_slice(&f(1.0));
    d[8..12].copy_from_slice(&f(0.7));
    d[12..14].copy_from_slice(&3u16.to_le_bytes());
    d[20] = 0xAA; // padding with data: must survive the round trip
    d[96..100].copy_from_slice(&f(0.25));
    d
}

#[test]
fn weap_core_fields_and_unknown_kept() {
    let mut data = 25u32.to_le_bytes().to_vec();
    data.extend(f(9.0));
    data.extend(7u16.to_le_bytes());
    let mut crdt = 5u16.to_le_bytes().to_vec();
    crdt.extend([0, 0]);
    crdt.extend(f(1.5));
    crdt.extend([1, 0, 0, 0]);
    crdt.extend(1u32.to_le_bytes()); // padding with data
    crdt.extend(0x77u32.to_le_bytes());
    crdt.extend([0u8; 4]);
    let bytes = rec(
        b"WEAP",
        0x12EB7,
        &[
            sub(b"EDID", &zs("IronSword")),
            sub(b"FULL", &zs("Iron Sword")),
            sub(b"KSIZ", &2u32.to_le_bytes()),
            sub(b"KWDA", &le(&[0x1E711, 0x1E712])),
            sub(b"ZZZZ", &[1, 2, 3]),
            sub(b"DATA", &data),
            sub(b"DNAM", &weap_dnam()),
            sub(b"CRDT", &crdt),
        ],
    );
    let b = body(&bytes);
    let w = Weap::decode(&b, false).unwrap();
    assert_eq!(w.form_id, 0x12EB7);
    assert_eq!(w.edid, "IronSword");
    assert!(matches!(w.edid, Cow::Borrowed(_)), "EDID is zero-copy");
    assert_eq!(w.full, Some(LString::Inline("Iron Sword".into())));
    assert_eq!(w.keywords.count, Some(2));
    assert_eq!(w.keywords.forms, vec![FormRef(0x1E711), FormRef(0x1E712)]);
    assert_eq!(w.data.unwrap().damage, 7);
    assert_eq!(w.data.unwrap().value, 25);
    let st = w.stats.unwrap();
    assert_eq!((st.reach, st.flags, st.stagger), (0.7, 3, 0.25));
    assert_eq!(w.crit.unwrap().percent_mult, 1.5);
    assert_eq!(w.crit.unwrap().effect, FormRef(0x77));
    assert_eq!(w.unknown.len(), 1);
    assert_eq!(w.unknown[0].signature, Signature(*b"ZZZZ"));
    assert_eq!(w.unknown[0].data, &[1, 2, 3]);
    assert_eq!(w.subrecords().len(), 8);
    assert_eq!(w.subrecords_raw(), b.data());
}

/// The iron sword's and the steel shield's impact fields: what their
/// blows and bashes do, and what a blow on them is when they block.
#[test]
fn weapon_and_shield_impact_fields() {
    let w = rec(
        b"WEAP",
        0x12EB7,
        &[
            sub(b"BIDS", &0x183FFu32.to_le_bytes()),
            sub(b"BAMT", &0x774C2u32.to_le_bytes()),
            sub(b"INAM", &0x13CACu32.to_le_bytes()),
        ],
    );
    let b = body(&w);
    let w = Weap::decode(&b, false).unwrap();
    assert_eq!(w.impacts, Some(FormRef(0x13CAC)));
    assert_eq!(w.bash_impacts, Some(FormRef(0x183FF)));
    assert_eq!(w.block_material, Some(FormRef(0x774C2)));
    assert_eq!(w.subrecords_raw(), b.data());
    let a = rec(
        b"ARMO",
        0x13955,
        &[
            sub(b"BIDS", &0x1BA9Du32.to_le_bytes()),
            sub(b"BAMT", &0x16978u32.to_le_bytes()),
        ],
    );
    let b = body(&a);
    let a = Armo::decode(&b, false).unwrap();
    assert_eq!(a.bash_impacts, Some(FormRef(0x1BA9D)));
    assert_eq!(a.block_material, Some(FormRef(0x16978)));
    assert_eq!(a.subrecords_raw(), b.data());
}

#[test]
fn ksiz_disagreeing_with_kwda_round_trips() {
    let bytes = rec(
        b"MISC",
        1,
        &[sub(b"KSIZ", &9u32.to_le_bytes()), sub(b"KWDA", &le(&[1]))],
    );
    let b = body(&bytes);
    let m = Misc::decode(&b, false).unwrap();
    assert_eq!(m.keywords.count, Some(9));
    assert_eq!(m.keywords.forms.len(), 1);
    assert_eq!(m.subrecords_raw(), b.data());
}

#[test]
fn localized_fields_pick_their_table() {
    let bytes = rec(
        b"BOOK",
        1,
        &[
            sub(b"FULL", &0x42u32.to_le_bytes()),
            sub(b"DESC", &0x43u32.to_le_bytes()),
        ],
    );
    let b = body(&bytes);
    let bk = Book::decode(&b, true).unwrap();
    assert_eq!(
        bk.full,
        Some(LString::Id {
            id: 0x42,
            table: StringTable::Strings
        })
    );
    assert_eq!(
        bk.text,
        Some(LString::Id {
            id: 0x43,
            table: StringTable::DlStrings
        })
    );
    // A 3-byte id is invalid when localized.
    let bad = rec(b"MISC", 1, &[sub(b"FULL", &[1, 2, 3])]);
    assert!(Misc::decode(&body(&bad), true).is_err());
}

#[test]
fn inline_strings_are_windows_1252_lossless() {
    let bytes = rec(b"MISC", 1, &[sub(b"FULL", b"Caf\xe9 \x80\x99\0")]);
    let b = body(&bytes);
    let m = Misc::decode(&b, false).unwrap();
    assert_eq!(
        m.full,
        Some(LString::Inline("Caf\u{e9} \u{20ac}\u{2122}".into()))
    );
    // Non-ASCII bytes after the NUL stay available in the raw payload.
    let bytes = rec(b"MISC", 1, &[sub(b"EDID", b"ab\0\xff\xfe")]);
    let b = body(&bytes);
    let m = Misc::decode(&b, false).unwrap();
    assert_eq!(m.edid, "ab");
    assert_eq!(m.subrecords_raw(), b.data());
}

#[test]
fn error_has_record_and_subrecord_context() {
    let bytes = rec(b"MISC", 0xABCD, &[sub(b"DATA", &[1, 2])]);
    let e = Misc::decode(&body(&bytes), false).unwrap_err();
    assert_eq!(e.form_id, 0xABCD);
    assert_eq!(e.subrecord, Some(Signature(*b"DATA")));
    let s = e.to_string();
    assert!(
        s.contains("MISC") && s.contains("0000ABCD") && s.contains("DATA"),
        "{s}"
    );
}

#[test]
fn trailing_bytes_on_fixed_fields_are_errors() {
    let long = rec(b"MISC", 1, &[sub(b"DATA", &[0; 9])]);
    let e = Misc::decode(&body(&long), false).unwrap_err();
    assert!(
        matches!(e.kind, ErrorKind::TrailingBytes { extra: 1 }),
        "{e}"
    );
    let rnam = rec(b"NPC_", 1, &[sub(b"RNAM", &[0; 5])]);
    assert!(Npc::decode(&body(&rnam), false).is_err());
    let bad_dnam = rec(b"WEAP", 1, &[sub(b"DNAM", &[0; 99])]);
    assert!(matches!(
        Weap::decode(&body(&bad_dnam), false).unwrap_err().kind,
        ErrorKind::BadSize { actual: 99, .. }
    ));
}

#[test]
fn wrong_record_type_is_error() {
    let bytes = rec(b"STAT", 1, &[]);
    assert!(Weap::decode(&body(&bytes), false).is_err());
}

#[test]
fn gmst_value_types_independent_of_order() {
    let f_ = rec(
        b"GMST",
        1,
        &[sub(b"EDID", &zs("fJumpHeight")), sub(b"DATA", &f(76.0))],
    );
    assert_eq!(
        Gmst::decode(&body(&f_), false).unwrap().value,
        Some(GmstValue::Float(76.0))
    );
    // DATA before EDID still types correctly.
    let rev = rec(
        b"GMST",
        1,
        &[sub(b"DATA", &f(76.0)), sub(b"EDID", &zs("fJumpHeight"))],
    );
    let b = body(&rev);
    let g = Gmst::decode(&b, false).unwrap();
    assert_eq!(g.value, Some(GmstValue::Float(76.0)));
    assert_eq!(g.subrecords_raw(), b.data());
    let i = rec(
        b"GMST",
        2,
        &[
            sub(b"EDID", &zs("iMaxLevel")),
            sub(b"DATA", &(-3i32).to_le_bytes()),
        ],
    );
    assert_eq!(
        Gmst::decode(&body(&i), false).unwrap().value,
        Some(GmstValue::Int(-3))
    );
    let s = rec(
        b"GMST",
        3,
        &[
            sub(b"EDID", &zs("sName")),
            sub(b"DATA", &9u32.to_le_bytes()),
        ],
    );
    assert_eq!(
        Gmst::decode(&body(&s), true).unwrap().value,
        Some(GmstValue::String(LString::Id {
            id: 9,
            table: StringTable::Strings
        }))
    );
}

#[test]
fn glob_kywd_txst() {
    let g = rec(
        b"GLOB",
        1,
        &[
            sub(b"EDID", &zs("TimeScale")),
            sub(b"FNAM", b"f"),
            sub(b"FLTV", &f(20.0)),
        ],
    );
    let g = Glob::decode(&body(&g), false).unwrap();
    assert_eq!((g.kind, g.value), (Some(b'f'), Some(20.0)));
    let k = rec(
        b"KYWD",
        2,
        &[
            sub(b"EDID", &zs("WeapTypeSword")),
            sub(b"CNAM", &[1, 2, 3, 4]),
        ],
    );
    assert_eq!(
        Kywd::decode(&body(&k), false).unwrap().color,
        Some(0x04030201)
    );
    let t = rec(
        b"TXST",
        3,
        &[
            sub(b"TX00", &zs("a.dds")),
            sub(b"TX07", &zs("h.dds")),
            sub(b"DNAM", &[1, 0]),
        ],
    );
    let t = Txst::decode(&body(&t), false).unwrap();
    assert_eq!(t.textures[0].as_deref(), Some("a.dds"));
    assert_eq!(t.textures[7].as_deref(), Some("h.dds"));
    assert_eq!(t.flags, Some(1));
}

#[test]
fn a_book_says_what_it_teaches_and_what_it_is_drawn_as() {
    let data = |flags: u8, teaches: u32| {
        let mut bk = vec![flags, 0, 0, 0];
        bk.extend(teaches.to_le_bytes());
        bk.extend(50u32.to_le_bytes());
        bk.extend(f(1.0));
        bk
    };
    let skill = rec(
        b"BOOK",
        6,
        &[
            sub(b"DATA", &data(0x01, 20)),
            sub(b"INAM", &0x0001_53D4u32.to_le_bytes()),
            sub(b"CNAM", &zs("A card")),
        ],
    );
    let b = Book::decode(&body(&skill), false).unwrap();
    // Actor value 20 is Destruction.
    assert_eq!(b.data.unwrap().teaches(), BookTeaches::Skill(20));
    assert_eq!(b.inventory_art, Some(FormRef(0x0001_53D4)));
    assert_eq!(b.description, Some(LString::Inline("A card".into())));
    assert!(!b.data.unwrap().cant_be_taken());
    let tome = rec(b"BOOK", 7, &[sub(b"DATA", &data(0x04, 0x0001_2FD0))]);
    let b = Book::decode(&body(&tome), false).unwrap();
    assert_eq!(
        b.data.unwrap().teaches(),
        BookTeaches::Spell(FormRef(0x0001_2FD0))
    );
    // A skill flag with no skill (-1) teaches nothing; flag 2 is "can't
    // be taken".
    let odd = rec(b"BOOK", 8, &[sub(b"DATA", &data(0x03, u32::MAX))]);
    let b = Book::decode(&body(&odd), false).unwrap();
    assert_eq!(b.data.unwrap().teaches(), BookTeaches::Nothing);
    assert!(b.data.unwrap().cant_be_taken());
}

#[test]
fn armo_alch_book_ingr() {
    let mut bod2 = 0x4u32.to_le_bytes().to_vec();
    bod2.extend(1u32.to_le_bytes());
    let mut data = 100i32.to_le_bytes().to_vec();
    data.extend(f(2.5));
    let a = rec(
        b"ARMO",
        1,
        &[
            sub(b"RNAM", &0x13740u32.to_le_bytes()),
            sub(b"BOD2", &bod2),
            sub(b"DATA", &data),
            sub(b"DNAM", &2500i32.to_le_bytes()),
        ],
    );
    let a = Armo::decode(&body(&a), false).unwrap();
    assert_eq!(a.body.unwrap().slots, 4);
    assert_eq!(a.data.unwrap().value, 100);
    assert_eq!(a.data.unwrap().weight, 2.5);
    assert_eq!(a.armor_rating, Some(2500));

    let mut enit = 5i32.to_le_bytes().to_vec();
    enit.extend(1u32.to_le_bytes());
    enit.extend([0u8; 12]);
    let mut efit = f(25.0).to_vec();
    efit.extend(0u32.to_le_bytes());
    efit.extend(10u32.to_le_bytes());
    let al = rec(
        b"ALCH",
        2,
        &[
            sub(b"DATA", &f(0.5)),
            sub(b"ENIT", &enit),
            sub(b"EFID", &0x3EB4u32.to_le_bytes()),
            sub(b"EFIT", &efit),
        ],
    );
    let b = body(&al);
    let al = Alch::decode(&b, false).unwrap();
    assert_eq!(al.weight, Some(0.5));
    assert_eq!(al.data.unwrap().value, 5);
    assert_eq!(al.effects.len(), 1);
    assert_eq!(al.effects[0].effect, FormRef(0x3EB4));
    assert_eq!(al.effects[0].duration, 10);
    assert_eq!(al.subrecords_raw(), b.data());
    // EFIT without EFID is an error.
    let bad = rec(b"ALCH", 3, &[sub(b"EFIT", &efit)]);
    assert!(Alch::decode(&body(&bad), false).is_err());

    let mut bk = vec![0u8, 255, 0, 0];
    bk.extend(0u32.to_le_bytes());
    bk.extend(30u32.to_le_bytes());
    bk.extend(f(1.0));
    let b = rec(b"BOOK", 4, &[sub(b"DESC", &zs("text")), sub(b"DATA", &bk)]);
    let b = Book::decode(&body(&b), false).unwrap();
    assert_eq!(b.data.unwrap().book_type, 255);
    assert_eq!(b.data.unwrap().value, 30);
    assert_eq!(b.text, Some(LString::Inline("text".into())));
    assert_eq!(b.data.unwrap().teaches(), BookTeaches::Nothing);
    assert_eq!(b.inventory_art, None);

    let mut ienit = 7i32.to_le_bytes().to_vec();
    ienit.extend(0u32.to_le_bytes());
    let i = rec(b"INGR", 5, &[sub(b"ENIT", &ienit), sub(b"DATA", &[0u8; 8])]);
    assert_eq!(Ingr::decode(&body(&i), false).unwrap().base_cost, Some(7));
}

#[test]
fn npc_fields() {
    let mut acbs = 1u32.to_le_bytes().to_vec();
    for v in [0u16, 0, 12, 1, 50, 100, 0, 0, 0, 0] {
        acbs.extend(v.to_le_bytes());
    }
    assert_eq!(acbs.len(), 24);
    let mut snam = 0x28348u32.to_le_bytes().to_vec();
    snam.extend([2, 7, 8, 9]);
    let mut cnto = 0xFu32.to_le_bytes().to_vec();
    cnto.extend(500i32.to_le_bytes());
    let n = rec(
        b"NPC_",
        0x13BBF,
        &[
            sub(b"EDID", &zs("Ulfric")),
            sub(b"ACBS", &acbs),
            sub(b"SNAM", &snam),
            sub(b"RNAM", &0x13746u32.to_le_bytes()),
            sub(b"CNAM", &0x1CE9Au32.to_le_bytes()),
            sub(b"COCT", &1u32.to_le_bytes()),
            sub(b"CNTO", &cnto),
            sub(b"COED", &[0; 12]),
        ],
    );
    let b = body(&n);
    let n = Npc::decode(&b, false).unwrap();
    let base = n.base.unwrap();
    assert_eq!((base.flags, base.level, base.calc_max_level), (1, 12, 50));
    assert_eq!(n.factions[0].rank, 2);
    assert_eq!(n.inventory[0].count, 500);
    assert_eq!(n.inventory_count, Some(1));
    assert_eq!(n.race, Some(FormRef(0x13746)));
    assert_eq!(n.class, Some(FormRef(0x1CE9A)));
    assert_eq!(n.unknown.len(), 1);
    assert_eq!(n.subrecords_raw(), b.data(), "SNAM padding preserved");
}

fn cell_data_round_trip(data_len: usize, xclc_len: usize) {
    let bytes = rec(
        b"CELL",
        2,
        &[
            sub(b"DATA", &vec![1u8; data_len][..]),
            sub(b"XCLC", &vec![0u8; xclc_len][..]),
        ],
    );
    let b = body(&bytes);
    let c = Cell::decode(&b, false).unwrap();
    assert_eq!(c.flags, Some(0x01 | if data_len == 2 { 0x0100 } else { 0 }));
    assert_eq!(c.grid.unwrap().flags.is_some(), xclc_len == 12);
    assert_eq!(c.subrecords_raw(), b.data());
}

#[test]
fn cell_data_and_xclc_keep_their_length() {
    cell_data_round_trip(1, 8);
    cell_data_round_trip(2, 12);
    let bad = rec(b"CELL", 2, &[sub(b"DATA", &[0; 3])]);
    assert!(Cell::decode(&body(&bad), false).is_err());
    let bad = rec(b"CELL", 2, &[sub(b"XCLC", &[0; 9])]);
    assert!(Cell::decode(&body(&bad), false).is_err());
}

/// `XCLC` land flags: the low byte hides quadrants (bit n, quadrant n);
/// the other three bytes are left-over garbage in vanilla (`0x24be0c`).
#[test]
fn xclc_low_byte_hides_land_quadrants() {
    let grid = |flags: Option<u32>| world::CellGrid { x: 5, y: -3, flags };
    assert_eq!(grid(None).hidden_quadrants(), [false; 4]);
    assert_eq!(grid(Some(0)).hidden_quadrants(), [false; 4]);
    assert_eq!(
        grid(Some(0x0024_be0c)).hidden_quadrants(),
        [false, false, true, true]
    );
    assert_eq!(
        grid(Some(0x0053_d405)).hidden_quadrants(),
        [true, false, true, false]
    );
    assert_eq!(grid(Some(0x0053_d400)).hidden_quadrants(), [false; 4]);
    assert_eq!(grid(Some(0xf)).hidden_quadrants(), [true; 4]);
}

#[test]
fn race_cell_refr_stat_ligh() {
    let mut rd = Vec::new();
    for i in 0..7u8 {
        rd.extend([i, 10]);
    }
    rd.extend([0, 0]);
    for x in [1.0f32, 0.9, 1.1, 1.2] {
        rd.extend(f(x));
    }
    rd.extend(5u32.to_le_bytes());
    rd.resize(128, 0xEE);
    let b = rec(b"RACE", 1, &[sub(b"DATA", &rd)]);
    let bb = body(&b);
    let r = Race::decode(&bb, false).unwrap();
    assert_eq!(r.data.unwrap().skill_boosts[3], (3, 10));
    assert_eq!(r.data.unwrap().flags, 5);
    assert_eq!(r.subrecords_raw(), bb.data());

    let mut xclc = 3i32.to_le_bytes().to_vec();
    xclc.extend((-4i32).to_le_bytes());
    xclc.extend(1u32.to_le_bytes());
    let mut xcll = Vec::new();
    xcll.extend(0x11223344u32.to_le_bytes());
    xcll.extend(0x55667788u32.to_le_bytes());
    xcll.extend(0u32.to_le_bytes());
    xcll.extend(f(10.0));
    xcll.extend(f(100.0));
    xcll.extend([0u8; 8]);
    xcll.extend(f(1.0));
    xcll.extend(f(2.0));
    xcll.extend(f(3.0));
    xcll.extend(le(&[1, 2, 3, 4, 5, 6]));
    xcll.extend(0x01020304u32.to_le_bytes());
    xcll.extend(f(2.0));
    xcll.extend(0x0A0B0C0Du32.to_le_bytes());
    xcll.extend(f(0.75));
    xcll.resize(92, 0x5A);
    let c = rec(
        b"CELL",
        2,
        &[
            sub(b"DATA", &[1, 0]),
            sub(b"XCLC", &xclc),
            sub(b"XCLL", &xcll),
        ],
    );
    let cb = body(&c);
    let c = Cell::decode(&cb, false).unwrap();
    assert_eq!(c.flags, Some(1));
    assert_eq!((c.grid.unwrap().x, c.grid.unwrap().y), (3, -4));
    let l = c.lighting.unwrap();
    assert_eq!(l.fog_far, 100.0);
    assert_eq!(l.fog_power, 3.0);
    assert_eq!(l.ambient_cube, Some([1, 2, 3, 4, 5, 6]));
    assert_eq!(l.tail.len(), 28);
    let e = l.extra.unwrap();
    assert_eq!((e.specular, e.fresnel_power), (0x01020304, 2.0));
    assert_eq!((e.fog_far_color, e.fog_max), (0x0A0B0C0D, 0.75));
    assert_eq!(c.subrecords_raw(), cb.data());

    let mut data = Vec::new();
    for x in [1.0f32, 2.0, 3.0, 0.0, 0.0, 1.5] {
        data.extend(f(x));
    }
    let mut xesp = 0x77u32.to_le_bytes().to_vec();
    xesp.extend([1, 4, 5, 6]);
    let mut xtel = 0x99u32.to_le_bytes().to_vec();
    for x in [1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0] {
        xtel.extend(f(x));
    }
    xtel.extend(0u32.to_le_bytes());
    let refr = rec(
        b"REFR",
        3,
        &[
            sub(b"NAME", &0x55u32.to_le_bytes()),
            sub(b"XSCL", &f(2.0)),
            sub(b"DATA", &data),
            sub(b"XESP", &xesp),
            sub(b"XTEL", &xtel),
            sub(b"XLRT", &[9; 4]),
        ],
    );
    let rb = body(&refr);
    let r = Refr::decode(&rb, false).unwrap();
    assert_eq!(r.subrecords_raw(), rb.data());
    let r = r.0;
    assert_eq!(r.base, Some(FormRef(0x55)));
    assert_eq!(r.scale, Some(2.0));
    assert_eq!(r.placement.unwrap().rotation[2], 1.5);
    assert_eq!(r.enable_parent.unwrap().parent, FormRef(0x77));
    assert_eq!(r.teleport.unwrap().rotation, [4.0, 5.0, 6.0]);
    assert!(r.unknown.is_empty());
    assert_eq!(r.location_ref_types, vec![FormRef(0x0909_0909)]);
    let achr = rec(b"ACHR", 4, &[sub(b"NAME", &1u32.to_le_bytes())]);
    assert!(Achr::decode(&body(&achr), false).is_ok());

    let mut dnam = f(60.0).to_vec();
    dnam.extend(0x1234u32.to_le_bytes());
    let s = rec(
        b"STAT",
        5,
        &[sub(b"MODL", &zs("m.nif")), sub(b"DNAM", &dnam)],
    );
    let s = Stat::decode(&body(&s), false).unwrap();
    assert_eq!(s.model.as_deref(), Some("m.nif"));
    assert_eq!(s.material, Some(FormRef(0x1234)));

    let mut ld = Vec::new();
    ld.extend((-1i32).to_le_bytes());
    ld.extend(256u32.to_le_bytes());
    for _ in 0..10 {
        ld.extend(1u32.to_le_bytes());
    }
    let l = rec(b"LIGH", 6, &[sub(b"DATA", &ld)]);
    assert_eq!(
        Ligh::decode(&body(&l), false).unwrap().data.unwrap().radius,
        256
    );
}

#[test]
fn dispatch_by_signature() {
    let b = rec(b"STAT", 1, &[]);
    assert!(matches!(decode(&body(&b), false), Ok(Some(Typed::Stat(_)))));
    let b = rec(b"SMBN", 1, &[]);
    assert!(matches!(decode(&body(&b), false), Ok(None)));
}

#[test]
fn compressed_records_decode_and_round_trip() {
    let inner = [sub(b"EDID", &zs("Zlib")), sub(b"DATA", &[0; 8])].concat();
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(&inner).unwrap();
    let mut payload = (inner.len() as u32).to_le_bytes().to_vec();
    payload.extend(enc.finish().unwrap());
    let bytes = rec_flags(b"MISC", 0x0004_0000, 9, &payload);
    let b = body(&bytes);
    let m = Misc::decode(&b, false).unwrap();
    assert_eq!(m.edid, "Zlib");
    assert_eq!(m.subrecords_raw(), inner);
}

#[test]
fn oversized_subrecord_round_trips_via_xxxx() {
    let big = vec![7u8; 70_000];
    let mut inner = sub(b"XXXX", &(big.len() as u32).to_le_bytes());
    inner.extend(b"ZZZZ");
    inner.extend(0u16.to_le_bytes());
    inner.extend(&big);
    let bytes = rec_flags(b"STAT", 0, 1, &inner);
    let b = body(&bytes);
    let s = Stat::decode(&b, false).unwrap();
    assert_eq!(s.unknown[0].data.len(), 70_000);
    assert_eq!(s.subrecords_raw(), inner);
}

#[test]
fn xtel_decodes_both_sizes_and_round_trips_byte_exact() {
    let xtel = |extra: Option<u32>| {
        let mut d = 0x0001_2345u32.to_le_bytes().to_vec();
        for x in [5000.0f32, -9000.5, 10.25, 0.0, -0.5, 3.0] {
            d.extend(f(x));
        }
        d.extend(world::XTEL_NO_ALARM.to_le_bytes());
        if let Some(e) = extra {
            d.extend(e.to_le_bytes());
        }
        d
    };
    for extra in [None, Some(0x0000_0ABC)] {
        let bytes = rec(
            b"REFR",
            7,
            &[
                sub(b"NAME", &0x55u32.to_le_bytes()),
                sub(b"XTEL", &xtel(extra)),
                sub(b"DATA", &[0; 24]),
            ],
        );
        let b = body(&bytes);
        let r = Refr::decode(&b, false).unwrap();
        assert_eq!(r.subrecords_raw(), b.data(), "byte-exact round trip");
        let t = r.0.teleport.expect("teleport");
        assert_eq!(t.destination, FormRef(0x0001_2345));
        assert_eq!(t.position, [5000.0, -9000.5, 10.25]);
        assert_eq!(t.rotation, [0.0, -0.5, 3.0]);
        assert_eq!(t.flags, world::XTEL_NO_ALARM);
        assert_eq!(t.extra, extra.map(FormRef));
        assert!(r.0.unknown.is_empty());
    }
    // Any other size is an error, not a silent misread.
    let bad = rec(b"REFR", 7, &[sub(b"XTEL", &[0; 40])]);
    assert!(Refr::decode(&body(&bad), false).is_err());
}

#[test]
fn xprm_and_xtri_decode_a_primitive() {
    let mut xprm = Vec::new();
    for x in [64.0f32, 32.0, 16.0, 0.5, 0.25, 1.0, 0.0] {
        xprm.extend(f(x));
    }
    xprm.extend(1u32.to_le_bytes());
    let bytes = rec(
        b"REFR",
        7,
        &[
            sub(b"NAME", &0x55u32.to_le_bytes()),
            sub(b"XPRM", &xprm),
            sub(b"XTRI", &15u32.to_le_bytes()),
            sub(b"DATA", &[0; 24]),
        ],
    );
    let b = body(&bytes);
    let r = Refr::decode(&b, false).unwrap();
    assert_eq!(r.subrecords_raw(), b.data(), "byte-exact round trip");
    let p = r.0.primitive.expect("primitive");
    assert_eq!(p.half_extents, [64.0, 32.0, 16.0]);
    assert_eq!(p.kind, world::PrimitiveKind::Box);
    assert_eq!(r.0.collision_layer, Some(15));
    assert!(r.0.unknown.is_empty());
    let bad = rec(b"REFR", 7, &[sub(b"XPRM", &[0; 28])]);
    assert!(Refr::decode(&body(&bad), false).is_err());
}

#[test]
fn every_type_round_trips() {
    let samples: Vec<(&[u8; 4], Vec<Vec<u8>>)> = vec![
        (
            b"WEAP",
            vec![sub(b"DNAM", &weap_dnam()), sub(b"QQQQ", &[1])],
        ),
        (b"ARMO", vec![sub(b"BOD2", &[0; 8]), sub(b"DATA", &[0; 8])]),
        (b"NPC_", vec![sub(b"ACBS", &[9; 24]), sub(b"SNAM", &[7; 8])]),
        (b"CELL", vec![sub(b"XCLL", &[3; 40]), sub(b"XCLC", &[2; 8])]),
        (b"REFR", vec![sub(b"XTEL", &[4; 36]), sub(b"XESP", &[5; 8])]),
        (b"ACHR", vec![sub(b"DATA", &[6; 24])]),
        (b"LIGH", vec![sub(b"DATA", &[1; 48])]),
        (
            b"TXST",
            vec![sub(b"TX03", &zs("x")), sub(b"DODT", &[1; 36])],
        ),
        (b"KYWD", vec![sub(b"CNAM", &[1; 4])]),
    ];
    for (sig, subs) in samples {
        assert_round_trip(&rec(sig, 1, &subs));
    }
}

#[test]
fn a_cell_takes_from_its_lighting_template_what_its_flags_name() {
    let words = |v: &[u32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<_>>();
    // A template's DATA: colours 0x11.., near 128, far 2000, rotation,
    // fade 1, clip 3000, power 2, 32 unused bytes, far colour, fog max,
    // light fade, 4 unused.
    let mut data = words(&[0x11, 0x12, 0x13]);
    data.extend([f(128.0), f(2000.0)].concat());
    data.extend(words(&[180, 5]));
    data.extend([f(1.0), f(3000.0), f(2.0)].concat());
    data.extend([0; 32]);
    data.extend(words(&[0x14]));
    data.extend([f(0.5), f(10.0), f(20.0)].concat());
    data.extend([0; 4]);
    let dalc = words(&[1, 2, 3, 4, 5, 6, 0, 0]);
    let r = rec(b"LGTM", 1, &[sub(b"DATA", &data), sub(b"DALC", &dalc)]);
    let body_ = body(&r);
    let t = LightingTemplate::decode(&body_, false).unwrap();
    assert_eq!(t.directional_ambient, Some([1, 2, 3, 4, 5, 6]));
    let own = |inherits| CellLighting {
        ambient: 0xaa,
        directional: 0xbb,
        ambient_cube: Some([9; 6]),
        extra: Some(CellLightingExtra {
            specular: 0x77,
            inherits,
            ..Default::default()
        }),
        ..Default::default()
    };
    // Each bit alone takes its own fields and nothing else.
    type Take = fn(&mut CellLighting);
    let cases: [(u32, Take); 12] = [
        (0, |_| {}),
        (inherit::AMBIENT, |l| {
            (l.ambient, l.ambient_cube) = (0x11, Some([1, 2, 3, 4, 5, 6]));
        }),
        (inherit::DIRECTIONAL, |l| l.directional = 0x12),
        (inherit::FOG_COLOR, |l| {
            l.fog_near_color = 0x13;
            l.extra.as_mut().unwrap().fog_far_color = 0x14;
        }),
        (inherit::FOG_NEAR, |l| l.fog_near = 128.0),
        (inherit::FOG_FAR, |l| l.fog_far = 2000.0),
        (inherit::DIRECTIONAL_ROTATION, |l| {
            (l.directional_rot_xy, l.directional_rot_z) = (180, 5);
        }),
        (inherit::DIRECTIONAL_FADE, |l| l.directional_fade = 1.0),
        (inherit::CLIP_DISTANCE, |l| l.fog_clip_distance = 3000.0),
        (inherit::FOG_POWER, |l| l.fog_power = 2.0),
        (inherit::FOG_MAX, |l| {
            l.extra.as_mut().unwrap().fog_max = 0.5
        }),
        (inherit::LIGHT_FADE, |l| {
            let e = l.extra.as_mut().unwrap();
            (e.light_fade_begin, e.light_fade_end) = (10.0, 20.0);
        }),
    ];
    for (bit, take) in cases {
        let (mut got, mut want) = (own(bit), own(bit));
        got.inherit(&t);
        take(&mut want);
        assert_eq!(got, want, "flag {bit:#x}");
    }
    // The short layouts of older templates, and hostile sizes.
    for n in [64, 72, 92] {
        let r = rec(b"LGTM", 1, &[sub(b"DATA", &data[..n])]);
        assert!(LightingTemplate::decode(&body(&r), false).is_ok(), "{n}");
    }
    for bad in [sub(b"DATA", &data[..40]), sub(b"DALC", &dalc[..20])] {
        let r = rec(b"LGTM", 1, &[bad]);
        assert!(LightingTemplate::decode(&body(&r), false).is_err());
    }
}

#[test]
fn truncated_subrecord_data_never_panics() {
    // For every type, truncate each subrecord payload at every length.
    let samples: Vec<(&[u8; 4], Vec<Vec<u8>>)> = vec![
        (
            b"WEAP",
            vec![
                sub(b"DATA", &[0; 10]),
                sub(b"DNAM", &[0; 100]),
                sub(b"CRDT", &[0; 24]),
            ],
        ),
        (b"ARMO", vec![sub(b"BOD2", &[0; 8]), sub(b"DATA", &[0; 8])]),
        (
            b"NPC_",
            vec![
                sub(b"ACBS", &[0; 24]),
                sub(b"SNAM", &[0; 8]),
                sub(b"CNTO", &[0; 8]),
            ],
        ),
        (b"RACE", vec![sub(b"DATA", &[0; 128])]),
        (
            b"CELL",
            vec![sub(b"XCLL", &[0; 92]), sub(b"XCLC", &[0; 12])],
        ),
        (
            b"REFR",
            vec![
                sub(b"DATA", &[0; 24]),
                sub(b"XTEL", &[0; 32]),
                sub(b"XESP", &[0; 8]),
            ],
        ),
        (b"LIGH", vec![sub(b"DATA", &[0; 48])]),
        (b"BOOK", vec![sub(b"DATA", &[0; 16])]),
        (b"STAT", vec![sub(b"OBND", &[0; 12]), sub(b"DNAM", &[0; 8])]),
        (b"ALCH", vec![sub(b"ENIT", &[0; 20])]),
    ];
    for (sig, subs) in samples {
        for s in &subs {
            let (ssig, full) = (&s[0..4], &s[6..]);
            let mut ssg = [0u8; 4];
            ssg.copy_from_slice(ssig);
            // Every shorter length is an error (the size lists are exact,
            // except where an older shorter layout is valid).
            for n in 0..full.len() {
                let bytes = rec(sig, 1, &[sub(&ssg, &full[..n])]);
                let r = decode(&body(&bytes), false);
                let old_layout = matches!((sig, &ssg), (b"CELL", b"XCLL") | (b"CELL", b"XCLC"))
                    && matches!(n, 8 | 40 | 64)
                    // LE's `CRDT`.
                    || (sig, &ssg) == (b"WEAP", b"CRDT") && n == 16;
                assert!(r.is_err() || old_layout, "{sig:?} {ssg:?} len {n}");
            }
            // And one byte too many is an error as well.
            let mut longer = full.to_vec();
            longer.push(0);
            let bytes = rec(sig, 1, &[sub(&ssg, &longer)]);
            if !matches!(&ssg, b"CNTO") {
                assert!(decode(&body(&bytes), false).is_err(), "{sig:?} {ssg:?} +1");
            }
        }
        // Whole-record truncation: Record::parse or decode must not panic.
        let bytes = rec(sig, 1, &subs);
        for n in 0..bytes.len() {
            if let Ok(r) = Record::parse(&bytes[..n])
                && let Ok(b) = RecordBody::new(&r)
            {
                let _ = decode(&b, false);
            }
        }
    }
}

#[test]
fn form_refs_resolve_through_load_order() {
    let infos = vec![
        PluginInfo::new("Skyrim.esm", vec![], true, false),
        PluginInfo::new("Mod.esp", vec!["Skyrim.esm".into()], false, false),
    ];
    let (lo, report) = LoadOrder::build(infos, &[]);
    assert!(report.is_clean());
    assert_eq!(
        FormRef(0x00012EB7).resolve(&lo, 1).unwrap(),
        GlobalFormId::new(0, 0x12EB7)
    );
    assert_eq!(
        FormRef(0x01000800).resolve(&lo, 1).unwrap(),
        GlobalFormId::new(1, 0x800)
    );
    assert_eq!(
        FormRef(0x05000800).resolve(&lo, 1).unwrap(),
        GlobalFormId::new(1, 0x800)
    );
    assert!(FormRef(0).is_null());
}

#[path = "land_tests.rs"]
mod land_tests;

#[test]
fn containers_keys_and_soul_gems_decode() {
    let mut data = vec![crate::items::CONT_RESPAWNS];
    data.extend(f(30.0));
    let bytes = rec(
        b"CONT",
        2,
        &[
            sub(b"EDID", &zs("Chest")),
            sub(
                b"CNTO",
                &[le(&[0x10]), (-2i32).to_le_bytes().to_vec()].concat(),
            ),
            sub(b"COED", &[0; 12]),
            sub(b"CNTO", &le(&[0x11, 3])),
            sub(b"DATA", &data),
            sub(b"SNAM", &le(&[0x20])),
        ],
    );
    let b = body(&bytes);
    let c = Cont::decode(&b, false).unwrap();
    assert_eq!(c.subrecords_raw(), b.data());
    assert_eq!(c.items, vec![(FormRef(0x10), -2), (FormRef(0x11), 3)]);
    assert_eq!(c.flags, Some(crate::items::CONT_RESPAWNS));
    assert_eq!(c.weight, Some(30.0));
    assert_eq!(c.open_sound, Some(FormRef(0x20)));
    assert_eq!(c.unknown.len(), 1, "COED stays raw");
    let bad = rec(b"CONT", 2, &[sub(b"CNTO", &[0; 7])]);
    assert!(Cont::decode(&body(&bad), false).is_err());

    let vw = [5u32.to_le_bytes(), f(0.5)].concat();
    let k = rec(b"KEYM", 3, &[sub(b"DATA", &vw)]);
    let kb = body(&k);
    let key = Keym::decode(&kb, false).unwrap();
    assert_eq!(key.data.map(|d| (d.value, d.weight)), Some((5, 0.5)));
    let g = rec(
        b"SLGM",
        4,
        &[sub(b"DATA", &vw), sub(b"SOUL", &[2]), sub(b"SLCP", &[3])],
    );
    let gb = body(&g);
    let gem = Slgm::decode(&gb, false).unwrap();
    assert_eq!((gem.soul, gem.capacity), (Some(2), Some(3)));
    for bytes in [bytes, k, g] {
        assert_round_trip(&bytes);
    }
}

#[test]
fn placed_items_keep_owner_and_count() {
    let bytes = rec(
        b"REFR",
        5,
        &[
            sub(b"NAME", &le(&[0x55])),
            sub(b"XOWN", &le(&[0x1234, 0, 0])),
            sub(b"XRNK", &2i32.to_le_bytes()),
            sub(b"XCNT", &12i32.to_le_bytes()),
        ],
    );
    let b = body(&bytes);
    let r = Refr::decode(&b, false).unwrap();
    assert_eq!(r.subrecords_raw(), b.data());
    assert_eq!(r.0.owner, Some(FormRef(0x1234)));
    assert_eq!(r.0.owner_rank, Some(2));
    assert_eq!(r.0.item_count, Some(12));
    let four = rec(b"REFR", 5, &[sub(b"XOWN", &le(&[0x9]))]);
    assert_eq!(
        Refr::decode(&body(&four), false).unwrap().0.owner,
        Some(FormRef(0x9))
    );
}

#[test]
fn placed_references_keep_their_emittance() {
    // Warmaiden's (`WRHouseBlackSmith01`, 00022E47): `XEMI` names the
    // region `FXLightRegionInvertWindowWhiterun` (0008277B).
    let bytes = rec(
        b"REFR",
        0x22e47,
        &[sub(b"NAME", &le(&[0x22e46])), sub(b"XEMI", &le(&[0x8277b]))],
    );
    let b = body(&bytes);
    let r = Refr::decode(&b, false).unwrap();
    assert_eq!(r.subrecords_raw(), b.data());
    assert_eq!(r.0.emittance, Some(FormRef(0x8277b)));
    let none = rec(b"REFR", 5, &[sub(b"NAME", &le(&[0x55]))]);
    assert_eq!(Refr::decode(&body(&none), false).unwrap().0.emittance, None);
}

/// A Dark Elf corpse's ragdoll pose (00002FB40), its first two bodies:
/// the root (pelvis) at the reference and the left thigh hung from it.
#[test]
fn achr_reads_its_ragdoll_pose() {
    let entry = |part: u8, pos: [f32; 3], rot: [f32; 3]| {
        let mut e = vec![part, 0, 0, 0];
        for v in pos.iter().chain(&rot) {
            e.extend(v.to_le_bytes());
        }
        e
    };
    let mut xrgd = entry(2, [0.0; 3], [1.332, -0.038, 0.094]);
    xrgd.extend(entry(8, [-6.654, 0.01, -0.005], [2.887, -0.165, -3.032]));
    let bytes = rec(
        b"ACHR",
        0x2fb40,
        &[sub(b"NAME", &le(&[0x1a768])), sub(b"XRGD", &xrgd)],
    );
    let b = body(&bytes);
    let a = Achr::decode(&b, false).unwrap();
    assert_eq!(a.subrecords_raw(), b.data());
    let bones = &a.0.ragdoll;
    assert_eq!(bones.len(), 2);
    assert_eq!(bones[0].part, 2);
    assert_eq!(bones[0].rotation, [1.332, -0.038, 0.094]);
    assert_eq!(bones[1].part, 8);
    assert_eq!(bones[1].position, [-6.654, 0.01, -0.005]);
    // Only whole entries: a broken pose is dropped, the reference kept.
    let bad = rec(
        b"ACHR",
        1,
        &[sub(b"NAME", &le(&[0x55])), sub(b"XRGD", &xrgd[..30])],
    );
    let a = Achr::decode(&body(&bad), false).unwrap();
    assert!(a.0.ragdoll.is_empty());
    assert_eq!(a.0.base, Some(FormRef(0x55)));
    assert!(crate::world::decode_ragdoll(&xrgd[..30]).is_err());
    let none = rec(b"ACHR", 2, &[sub(b"NAME", &le(&[0x55]))]);
    assert!(
        Achr::decode(&body(&none), false)
            .unwrap()
            .0
            .ragdoll
            .is_empty()
    );
}

#[test]
fn a_placed_actor_reads_its_horse() {
    let bytes = rec(b"ACHR", 0x2bfa2, &[sub(b"XHOR", &le(&[0x654e1]))]);
    let b = body(&bytes);
    let a = Achr::decode(&b, false).unwrap();
    assert_eq!(a.0.horse.map(|h| h.raw()), Some(0x654e1));
    assert_eq!(a.subrecords_raw(), b.data());
}
