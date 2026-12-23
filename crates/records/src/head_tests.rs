//! Synthetic tests for the head records: `HDPT`, `CLFM`, the NPC face
//! morph fields and the race head data.

use super::actor_tests::{body, f, id, rec, sub, zs};
use super::*;
use crate::actors::{HeadPartType, TriKind};
use crate::actors::{NpcTint, TintPreset};

#[test]
fn hdpt_fields_extra_parts_and_tri_files() {
    let h = rec(
        b"HDPT",
        0x10,
        &[
            sub(b"EDID", &zs("FemaleEyesHumanLightBlue")),
            sub(b"FULL", &id(0x313)),
            sub(
                b"MODL",
                &zs("Actors\\Character\\Character Assets\\EyesFemale.nif"),
            ),
            sub(b"MODT", &[2, 0, 0, 0]),
            sub(b"DATA", &[0x05]),
            sub(b"PNAM", &id(2)),
            sub(b"HNAM", &id(0x20)),
            sub(b"HNAM", &id(0x21)),
            sub(b"NAM0", &id(1)),
            sub(b"NAM1", &zs("EyesFemale.tri")),
            sub(b"NAM0", &id(2)),
            sub(b"NAM1", &zs("EyesFemaleChargen.tri")),
            sub(b"TNAM", &id(0x8999)),
            sub(b"CNAM", &id(0x30)),
            sub(b"RNAM", &id(0xA8026)),
        ],
    );
    let b = body(&h);
    let h = Hdpt::decode(b, false).unwrap();
    assert_eq!(
        h.model.as_deref(),
        Some("Actors\\Character\\Character Assets\\EyesFemale.nif")
    );
    assert_eq!(h.part_type, Some(HeadPartType::Eyes));
    assert_eq!(h.flags, Some(0x05));
    assert!(h.is_female() && !h.is_male() && !h.is_extra());
    assert_eq!(h.extra_parts, [FormRef(0x20), FormRef(0x21)]);
    assert_eq!(
        h.tri_files,
        [
            (TriKind::Tri, "EyesFemale.tri".into()),
            (TriKind::Chargen, "EyesFemaleChargen.tri".into())
        ]
    );
    assert_eq!(h.texture_set, Some(FormRef(0x8999)));
    assert_eq!(h.color, Some(FormRef(0x30)));
    assert_eq!(h.valid_races, Some(FormRef(0xA8026)));
    assert_eq!(h.subrecords_raw(), b.data());
}

#[test]
fn hdpt_tri_files_without_kind_markers_are_positional() {
    // MaleHeadRedguard: three NAM1 and no NAM0 (race, base, chargen).
    let h = rec(
        b"HDPT",
        0x11,
        &[
            sub(b"NAM1", &zs("MaleHeadRaces.tri")),
            sub(b"NAM1", &zs("MaleHead.tri")),
            sub(b"NAM1", &zs("MaleHeadCustomizations.tri")),
        ],
    );
    let h = Hdpt::decode(body(&h), false).unwrap();
    let kinds: Vec<TriKind> = h.tri_files.iter().map(|t| t.0).collect();
    assert_eq!(kinds, [TriKind::Race, TriKind::Tri, TriKind::Chargen]);
    assert_eq!(h.tri_file(TriKind::Tri), Some("MaleHead.tri"));
    assert_eq!(
        h.tri_file(TriKind::Chargen),
        Some("MaleHeadCustomizations.tri")
    );
}

#[test]
fn hdpt_part_types_and_hostile_input() {
    for (v, t) in [
        (0u32, HeadPartType::Misc),
        (1, HeadPartType::Face),
        (2, HeadPartType::Eyes),
        (3, HeadPartType::Hair),
        (4, HeadPartType::FacialHair),
        (5, HeadPartType::Scar),
        (6, HeadPartType::Eyebrows),
    ] {
        let h = rec(b"HDPT", 1, &[sub(b"PNAM", &id(v))]);
        assert_eq!(Hdpt::decode(body(&h), false).unwrap().part_type, Some(t));
    }
    let odd = rec(b"HDPT", 1, &[sub(b"PNAM", &id(99))]);
    assert_eq!(
        Hdpt::decode(body(&odd), false).unwrap().part_type,
        Some(HeadPartType::Other(99))
    );
    for bad in [
        rec(b"HDPT", 1, &[sub(b"PNAM", &[1, 0])]),
        rec(b"HDPT", 1, &[sub(b"DATA", &[])]),
        rec(b"HDPT", 1, &[sub(b"TNAM", &[1, 2, 3])]),
        rec(b"HDPT", 1, &[sub(b"NAM0", &[1])]),
        rec(b"HDPT", 1, &[sub(b"HNAM", &[])]),
    ] {
        assert!(Hdpt::decode(body(&bad), false).is_err());
    }
    // An unknown tri kind and a dangling NAM0 are kept raw, not rejected.
    let h = rec(
        b"HDPT",
        2,
        &[
            sub(b"NAM0", &id(9)),
            sub(b"NAM1", &zs("x.tri")),
            sub(b"NAM0", &id(1)),
        ],
    );
    let b = body(&h);
    let h = Hdpt::decode(b, false).unwrap();
    assert_eq!(h.tri_files, [(TriKind::Other(9), "x.tri".into())]);
    assert_eq!(h.subrecords_raw(), b.data());
}

#[test]
fn clfm_color_is_rgb_bytes() {
    let c = rec(
        b"CLFM",
        1,
        &[
            sub(b"EDID", &zs("HairColor03BrightBlond")),
            sub(b"FULL", &id(0x8143)),
            sub(b"CNAM", &[0x51, 0x4D, 0x39, 0x00]),
            sub(b"FNAM", &id(1)),
        ],
    );
    let b = body(&c);
    let c = Clfm::decode(b, false).unwrap();
    assert_eq!(c.color, Some([0x51, 0x4D, 0x39, 0]));
    assert_eq!(c.flags, Some(1));
    let rgb = c.rgb().unwrap();
    assert!((rgb[0] - 81.0 / 255.0).abs() < 1e-6);
    assert_eq!(c.subrecords_raw(), b.data());
    let bad = rec(b"CLFM", 1, &[sub(b"CNAM", &[1, 2, 3])]);
    assert!(Clfm::decode(body(&bad), false).is_err());
}

#[test]
fn npc_face_morph_values_and_presets() {
    let mut nam9 = Vec::new();
    for i in 0..19 {
        nam9.extend(f(i as f32 * 0.1));
    }
    let nama = [id(4), id(0xFFFF_FFFF), id(9), id(12)].concat();
    let n = rec(b"NPC_", 1, &[sub(b"NAM9", &nam9), sub(b"NAMA", &nama)]);
    let b = body(&n);
    let n = Npc::decode(b, false).unwrap();
    let m = n.face_morphs.unwrap();
    assert_eq!(m.len(), 19);
    assert!((m[18] - 1.8).abs() < 1e-5);
    assert_eq!(n.face_presets, Some([4, 0xFFFF_FFFF, 9, 12]));
    assert!(n.unknown.is_empty());
    assert_eq!(n.subrecords_raw(), b.data());
    for bad in [
        rec(b"NPC_", 1, &[sub(b"NAM9", &[0; 72])]),
        rec(b"NPC_", 1, &[sub(b"NAMA", &[0; 12])]),
    ] {
        assert!(Npc::decode(body(&bad), false).is_err());
    }
}

#[test]
fn race_head_data_per_sex() {
    let r = rec(
        b"RACE",
        1,
        &[
            sub(b"HCLF", &[id(0x40), id(0x41)].concat()),
            // Body data markers and parts: not head data.
            sub(b"MNAM", &[]),
            sub(b"INDX", &id(7)),
            sub(b"HEAD", &id(0x999)),
            sub(b"NAM0", &[]),
            sub(b"MNAM", &[]),
            sub(b"INDX", &id(0)),
            sub(b"HEAD", &id(0x100)),
            sub(b"INDX", &id(1)),
            sub(b"HEAD", &id(0x101)),
            sub(b"DFTM", &id(0x500)),
            sub(b"NAM0", &[]),
            sub(b"FNAM", &[]),
            sub(b"INDX", &id(0)),
            sub(b"HEAD", &id(0x200)),
            sub(b"DFTF", &id(0x501)),
        ],
    );
    let b = body(&r);
    let r = Race::decode(b, false).unwrap();
    assert_eq!(r.head_parts(false), [FormRef(0x100), FormRef(0x101)]);
    assert_eq!(r.head_parts(true), [FormRef(0x200)]);
    assert_eq!(r.default_face_texture(false), Some(FormRef(0x500)));
    assert_eq!(r.default_face_texture(true), Some(FormRef(0x501)));
    assert_eq!(r.hair_color(false), Some(FormRef(0x40)));
    assert_eq!(r.hair_color(true), Some(FormRef(0x41)));
    assert_eq!(r.subrecords_raw(), b.data());
    for bad in [
        rec(b"RACE", 2, &[sub(b"HCLF", &[0; 6])]),
        rec(b"RACE", 2, &[sub(b"DFTM", &[0; 2])]),
        rec(b"RACE", 2, &[sub(b"NAM0", &[]), sub(b"HEAD", &[0; 2])]),
    ] {
        assert!(Race::decode(body(&bad), false).is_err());
    }
}

#[test]
fn npc_face_texture_and_face_part_morphs() {
    let fmrs = [f(1.0), f(-2.0), f(0.5)].concat();
    let n = rec(
        b"NPC_",
        1,
        &[
            sub(b"FTST", &id(0x6_45DB)),
            sub(b"FMRI", &id(3)),
            sub(b"FMRS", &fmrs),
            sub(b"FMRI", &id(7)),
            sub(b"FMRS", &f(4.0)),
        ],
    );
    let b = body(&n);
    let n = Npc::decode(b, false).unwrap();
    assert_eq!(n.face_texture, Some(FormRef(0x6_45DB)));
    assert_eq!(n.face_parts, [(3, vec![1.0, -2.0, 0.5]), (7, vec![4.0])]);
    assert!(n.unknown.is_empty());
    assert_eq!(n.subrecords_raw(), b.data());
    for bad in [
        rec(b"NPC_", 1, &[sub(b"FTST", &[0; 3])]),
        rec(b"NPC_", 1, &[sub(b"FMRI", &[0; 2])]),
        rec(b"NPC_", 1, &[sub(b"FMRI", &id(1)), sub(b"FMRS", &[0; 6])]),
    ] {
        assert!(Npc::decode(body(&bad), false).is_err());
    }
}

#[test]
fn race_morph_race() {
    let r = rec(b"RACE", 1, &[sub(b"NAM8", &id(0x13746))]);
    let b = body(&r);
    let r = Race::decode(b, false).unwrap();
    assert_eq!(r.morph_race, Some(FormRef(0x13746)));
    assert_eq!(r.subrecords_raw(), b.data());
    let bad = rec(b"RACE", 1, &[sub(b"NAM8", &[0; 2])]);
    assert!(Race::decode(body(&bad), false).is_err());
}

/// `MPAV`'s first eight bytes are the flags of the list `MPAI` names.
#[test]
fn race_face_types() {
    let list = |i: u32, flags: u64| {
        let mut data = flags.to_le_bytes().to_vec();
        data.resize(32, 0xFF);
        [sub(b"MPAI", &i.to_le_bytes()), sub(b"MPAV", &data)]
    };
    let mut subs = vec![sub(b"NAM0", &[]), sub(b"MNAM", &[])];
    subs.extend(list(0, 0b110));
    subs.extend(list(2, 1 << 37));
    subs.extend(list(9, 1));
    subs.extend([sub(b"NAM0", &[]), sub(b"FNAM", &[])]);
    subs.extend(list(3, 8));
    let r = rec(b"RACE", 1, &subs);
    let r = Race::decode(body(&r), false).unwrap();
    assert_eq!(r.head_data[0].face_types, [0b110, 0, 1 << 37, 0]);
    assert_eq!(r.head_data[1].face_types, [0, 0, 0, 8]);
}

#[test]
fn race_presets() {
    let r = rec(
        b"RACE",
        1,
        &[
            sub(b"NAM0", &[]),
            sub(b"MNAM", &[]),
            sub(b"RPRM", &id(0x40)),
            sub(b"RPRM", &id(0x41)),
            sub(b"NAM0", &[]),
            sub(b"FNAM", &[]),
            sub(b"RPRF", &id(0x50)),
        ],
    );
    let r = Race::decode(body(&r), false).unwrap();
    assert_eq!(r.head_data[0].presets, [FormRef(0x40), FormRef(0x41)]);
    assert_eq!(r.head_data[1].presets, [FormRef(0x50)]);
}

#[test]
fn race_and_npc_tint_layers() {
    let value = |v: f32| sub(b"TINV", &f(v));
    let r = rec(
        b"RACE",
        1,
        &[
            sub(b"NAM0", &[]),
            sub(b"MNAM", &[]),
            sub(b"TINI", &7u16.to_le_bytes()),
            sub(b"TINT", &zs("Actors\\x.dds")),
            sub(b"TINP", &6u16.to_le_bytes()),
            sub(b"TIND", &id(0x20)),
            sub(b"TINC", &id(0x20)),
            value(0.5),
            sub(b"TIRS", &9u16.to_le_bytes()),
            sub(b"NAM0", &[]),
            sub(b"FNAM", &[]),
            sub(b"TINI", &8u16.to_le_bytes()),
        ],
    );
    let b = body(&r);
    let r = Race::decode(b, false).unwrap();
    let male = &r.head_data[0].tints;
    assert_eq!((male[0].index, male[0].mask), (7, 6));
    assert_eq!(male[0].default, Some(FormRef(0x20)));
    assert_eq!(male[0].file, "Actors\\x.dds");
    let preset = TintPreset {
        color: FormRef(0x20),
        value: 0.5,
        index: 9,
    };
    assert_eq!(male[0].presets, [preset]);
    assert_eq!(r.head_data[1].tints[0].index, 8);
    assert_eq!(r.subrecords_raw(), b.data());

    let n = rec(
        b"NPC_",
        1,
        &[
            sub(b"TINI", &7u16.to_le_bytes()),
            sub(b"TINC", &[1, 2, 3, 0]),
            sub(b"TINV", &id(40)),
            sub(b"TIAS", &5i16.to_le_bytes()),
        ],
    );
    let n = Npc::decode(body(&n), false).unwrap();
    let tint = NpcTint {
        index: 7,
        color: [1, 2, 3, 0],
        value: 40,
        preset: 5,
    };
    assert_eq!(n.tints, [tint]);
}
