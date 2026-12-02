//! Unit tests with synthetic records.

use sky_esp::Record;
use sky_loadorder::{GlobalFormId, LoadOrder, PluginInfo};

use super::*;

fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend((data.len() as u16).to_le_bytes());
    v.extend(data);
    v
}

fn rec(sig: &[u8; 4], form_id: u32, subs: &[Vec<u8>]) -> Vec<u8> {
    let body: Vec<u8> = subs.concat();
    let mut v = sig.to_vec();
    v.extend((body.len() as u32).to_le_bytes());
    v.extend(0u32.to_le_bytes());
    v.extend(form_id.to_le_bytes());
    v.extend([0u8; 8]);
    v.extend(body);
    v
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

fn parse(bytes: &[u8]) -> Record<'_> {
    Record::parse(bytes).expect("record")
}

#[test]
fn weap_core_fields_and_unknown_kept() {
    let mut data = 25u32.to_le_bytes().to_vec();
    data.extend(f(9.0));
    data.extend(7u16.to_le_bytes());
    let mut dnam = vec![1u8, 0, 0, 0];
    dnam.extend(f(1.0));
    dnam.extend(f(0.7));
    dnam.extend(3u16.to_le_bytes());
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
            sub(b"DNAM", &dnam),
        ],
    );
    let w = Weap::decode(&parse(&bytes), false).unwrap();
    assert_eq!(w.form_id, 0x12EB7);
    assert_eq!(w.edid, "IronSword");
    assert_eq!(w.full, Some(LString::Inline("Iron Sword".into())));
    assert_eq!(w.keywords, vec![FormRef(0x1E711), FormRef(0x1E712)]);
    assert_eq!(w.data.unwrap().damage, 7);
    assert_eq!(w.data.unwrap().value, 25);
    assert_eq!(w.stats.unwrap().reach, 0.7);
    assert_eq!(w.unknown.len(), 1);
    assert_eq!(w.unknown[0].signature, sky_esp::Signature(*b"ZZZZ"));
    assert_eq!(w.unknown[0].data, vec![1, 2, 3]);
}

#[test]
fn localized_full_is_id() {
    let bytes = rec(b"MISC", 1, &[sub(b"FULL", &0x42u32.to_le_bytes())]);
    let m = Misc::decode(&parse(&bytes), true).unwrap();
    assert_eq!(m.full, Some(LString::Id(0x42)));
    // 3-byte id is invalid when localized.
    let bad = rec(b"MISC", 1, &[sub(b"FULL", &[1, 2, 3])]);
    assert!(Misc::decode(&parse(&bad), true).is_err());
}

#[test]
fn error_has_record_and_subrecord_context() {
    let bytes = rec(b"MISC", 0xABCD, &[sub(b"DATA", &[1, 2])]);
    let e = Misc::decode(&parse(&bytes), false).unwrap_err();
    assert_eq!(e.form_id, 0xABCD);
    assert_eq!(e.subrecord, Some(sky_esp::Signature(*b"DATA")));
    let s = e.to_string();
    assert!(
        s.contains("MISC") && s.contains("0000ABCD") && s.contains("DATA"),
        "{s}"
    );
}

#[test]
fn wrong_record_type_is_error() {
    let bytes = rec(b"STAT", 1, &[]);
    assert!(Weap::decode(&parse(&bytes), false).is_err());
}

#[test]
fn gmst_value_types() {
    let f_ = rec(
        b"GMST",
        1,
        &[sub(b"EDID", &zs("fJumpHeight")), sub(b"DATA", &f(76.0))],
    );
    assert_eq!(
        Gmst::decode(&parse(&f_), false).unwrap().value,
        Some(items::GmstValue::Float(76.0))
    );
    let i = rec(
        b"GMST",
        2,
        &[
            sub(b"EDID", &zs("iMaxLevel")),
            sub(b"DATA", &(-3i32).to_le_bytes()),
        ],
    );
    assert_eq!(
        Gmst::decode(&parse(&i), false).unwrap().value,
        Some(items::GmstValue::Int(-3))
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
        Gmst::decode(&parse(&s), true).unwrap().value,
        Some(items::GmstValue::String(LString::Id(9)))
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
    let g = Glob::decode(&parse(&g), false).unwrap();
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
        Kywd::decode(&parse(&k), false).unwrap().color,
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
    let t = Txst::decode(&parse(&t), false).unwrap();
    assert_eq!(t.textures[0].as_deref(), Some("a.dds"));
    assert_eq!(t.textures[7].as_deref(), Some("h.dds"));
    assert_eq!(t.flags, Some(1));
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
    let a = Armo::decode(&parse(&a), false).unwrap();
    assert_eq!(a.body, Some((4, 1)));
    assert_eq!((a.value, a.weight), (Some(100), Some(2.5)));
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
    let al = Alch::decode(&parse(&al), false).unwrap();
    assert_eq!(al.weight, Some(0.5));
    assert_eq!(al.effects.len(), 1);
    assert_eq!(al.effects[0].effect, FormRef(0x3EB4));
    assert_eq!(al.effects[0].duration, 10);
    // EFIT without EFID is an error.
    let bad = rec(b"ALCH", 3, &[sub(b"EFIT", &efit)]);
    assert!(Alch::decode(&parse(&bad), false).is_err());

    let mut bk = vec![0u8, 255, 0, 0];
    bk.extend(0u32.to_le_bytes());
    bk.extend(30u32.to_le_bytes());
    bk.extend(f(1.0));
    let b = rec(b"BOOK", 4, &[sub(b"DESC", &zs("text")), sub(b"DATA", &bk)]);
    let b = Book::decode(&parse(&b), false).unwrap();
    assert_eq!(b.data.unwrap().book_type, 255);
    assert_eq!(b.data.unwrap().value, 30);
    assert_eq!(b.text, Some(LString::Inline("text".into())));

    let mut ienit = 7i32.to_le_bytes().to_vec();
    ienit.extend(0u32.to_le_bytes());
    let i = rec(b"INGR", 5, &[sub(b"ENIT", &ienit), sub(b"DATA", &[0u8; 8])]);
    assert_eq!(Ingr::decode(&parse(&i), false).unwrap().base_cost, Some(7));
}

#[test]
fn npc_fields() {
    let mut acbs = 1u32.to_le_bytes().to_vec();
    for v in [0u16, 0, 12, 1, 50, 100, 0, 0, 0, 0] {
        acbs.extend(v.to_le_bytes());
    }
    assert_eq!(acbs.len(), 24);
    let mut snam = 0x28348u32.to_le_bytes().to_vec();
    snam.extend([2, 0, 0, 0]);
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
    let n = Npc::decode(&parse(&n), false).unwrap();
    let base = n.base.unwrap();
    assert_eq!((base.flags, base.level, base.calc_max_level), (1, 12, 50));
    assert_eq!(n.factions[0].rank, 2);
    assert_eq!(n.inventory[0].count, 500);
    assert_eq!(n.inventory_count, Some(1));
    assert_eq!(n.race, Some(FormRef(0x13746)));
    assert_eq!(n.class, Some(FormRef(0x1CE9A)));
    assert_eq!(n.unknown.len(), 1);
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
    let r = Race::decode(&parse(&rec(b"RACE", 1, &[sub(b"DATA", &rd)])), false).unwrap();
    assert_eq!(r.data.unwrap().skill_boosts[3], (3, 10));
    assert_eq!(r.data.unwrap().flags, 5);

    let mut xclc = 3i32.to_le_bytes().to_vec();
    xclc.extend((-4i32).to_le_bytes());
    xclc.push(1);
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
    let c = rec(
        b"CELL",
        2,
        &[
            sub(b"DATA", &[1, 0]),
            sub(b"XCLC", &xclc),
            sub(b"XCLL", &xcll),
        ],
    );
    let c = Cell::decode(&parse(&c), false).unwrap();
    assert_eq!(c.flags, Some(1));
    assert_eq!((c.grid.unwrap().x, c.grid.unwrap().y), (3, -4));
    assert_eq!(c.lighting.unwrap().fog_far, 100.0);
    assert_eq!(c.lighting.unwrap().fog_power, 3.0);

    let mut data = Vec::new();
    for x in [1.0f32, 2.0, 3.0, 0.0, 0.0, 1.5] {
        data.extend(f(x));
    }
    let mut xesp = 0x77u32.to_le_bytes().to_vec();
    xesp.extend([1, 0, 0, 0]);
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
            sub(b"XLOC", &[9; 4]),
        ],
    );
    let r = Refr::decode(&parse(&refr), false).unwrap().0;
    assert_eq!(r.base, Some(FormRef(0x55)));
    assert_eq!(r.scale, Some(2.0));
    assert_eq!(r.placement.unwrap().rotation[2], 1.5);
    assert_eq!(r.enable_parent.unwrap().parent, FormRef(0x77));
    assert_eq!(r.teleport.unwrap().rotation, [4.0, 5.0, 6.0]);
    assert_eq!(r.unknown.len(), 1);
    let achr = rec(b"ACHR", 4, &[sub(b"NAME", &1u32.to_le_bytes())]);
    assert!(Achr::decode(&parse(&achr), false).is_ok());

    let mut dnam = f(60.0).to_vec();
    dnam.extend(0x1234u32.to_le_bytes());
    let s = rec(
        b"STAT",
        5,
        &[sub(b"MODL", &zs("m.nif")), sub(b"DNAM", &dnam)],
    );
    let s = Stat::decode(&parse(&s), false).unwrap();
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
        Ligh::decode(&parse(&l), false)
            .unwrap()
            .data
            .unwrap()
            .radius,
        256
    );
}

#[test]
fn dispatch_by_signature() {
    let b = rec(b"STAT", 1, &[]);
    assert!(matches!(
        decode(&parse(&b), false),
        Ok(Some(Typed::Stat(_)))
    ));
    let b = rec(b"DIAL", 1, &[]);
    assert!(matches!(decode(&parse(&b), false), Ok(None)));
}

#[test]
fn truncated_subrecord_data_never_panics() {
    // For every type, truncate each subrecord payload at every length.
    let samples: Vec<(&[u8; 4], Vec<Vec<u8>>)> = vec![
        (
            b"WEAP",
            vec![sub(b"DATA", &[0; 10]), sub(b"DNAM", &[0; 14])],
        ),
        (b"ARMO", vec![sub(b"BOD2", &[0; 8]), sub(b"DATA", &[0; 8])]),
        (
            b"NPC_",
            vec![
                sub(b"ACBS", &[0; 24]),
                sub(b"SNAM", &[0; 5]),
                sub(b"CNTO", &[0; 8]),
            ],
        ),
        (b"RACE", vec![sub(b"DATA", &[0; 36])]),
        (b"CELL", vec![sub(b"XCLL", &[0; 40]), sub(b"XCLC", &[0; 8])]),
        (
            b"REFR",
            vec![
                sub(b"DATA", &[0; 24]),
                sub(b"XTEL", &[0; 32]),
                sub(b"XESP", &[0; 5]),
            ],
        ),
        (b"LIGH", vec![sub(b"DATA", &[0; 48])]),
        (b"BOOK", vec![sub(b"DATA", &[0; 16])]),
        (b"STAT", vec![sub(b"OBND", &[0; 12]), sub(b"DNAM", &[0; 8])]),
    ];
    for (sig, subs) in samples {
        for s in &subs {
            let (ssig, full) = (&s[0..4], &s[6..]);
            for n in 0..full.len() {
                let mut ssg = [0u8; 4];
                ssg.copy_from_slice(ssig);
                let bytes = rec(sig, 1, &[sub(&ssg, &full[..n])]);
                let r = decode(&parse(&bytes), false);
                assert!(r.is_err(), "{:?} {:?} len {n} should fail", sig, ssg);
            }
        }
        // Whole-record truncation: Record::parse or decode must not panic.
        let bytes = rec(sig, 1, &subs);
        for n in 0..bytes.len() {
            if let Ok(r) = Record::parse(&bytes[..n]) {
                let _ = decode(&r, false);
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
    assert!(FormRef(0x05000800).resolve(&lo, 1).is_err());
    assert!(FormRef(0).is_null());
}
