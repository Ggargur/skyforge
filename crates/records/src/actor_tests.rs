//! Synthetic tests for the actor appearance records: `NPC_`, `RACE`,
//! `ARMO`, `ARMA`, `OTFT` and `LVLN`.

use sky_esp::Record;

use super::*;

pub(crate) fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend((data.len() as u16).to_le_bytes());
    v.extend(data);
    v
}

pub(crate) fn rec(sig: &[u8; 4], form_id: u32, subs: &[Vec<u8>]) -> Vec<u8> {
    let body = subs.concat();
    let mut v = sig.to_vec();
    v.extend((body.len() as u32).to_le_bytes());
    v.extend(0u32.to_le_bytes());
    v.extend(form_id.to_le_bytes());
    v.extend([0u8; 8]);
    v.extend(body);
    v
}

pub(crate) fn zs(s: &str) -> Vec<u8> {
    let mut v = s.as_bytes().to_vec();
    v.push(0);
    v
}

pub(crate) fn f(x: f32) -> [u8; 4] {
    x.to_le_bytes()
}

pub(crate) fn id(x: u32) -> [u8; 4] {
    x.to_le_bytes()
}

/// Test-only: leaks the buffers so views can outlive the call.
pub(crate) fn body(bytes: &[u8]) -> &'static RecordBody<'static> {
    let bytes: &'static [u8] = Vec::leak(bytes.to_vec());
    let rec = Record::parse(bytes).expect("record");
    Box::leak(Box::new(RecordBody::new(&rec).expect("body")))
}

#[test]
fn npc_appearance_fields() {
    let mut acbs = 1u32.to_le_bytes().to_vec();
    for v in [0u16, 0, 1, 1, 1, 100, 0, 0x0101, 0, 0] {
        acbs.extend(v.to_le_bytes());
    }
    let qnam = [f(0.5), f(0.25), f(1.0)].concat();
    let n = rec(
        b"NPC_",
        0x1000,
        &[
            sub(b"ACBS", &acbs),
            sub(b"TPLT", &id(0x2000)),
            sub(b"RNAM", &id(0x13746)),
            sub(b"WNAM", &id(0x3000)),
            sub(b"PNAM", &id(0x10)),
            sub(b"PNAM", &id(0x11)),
            sub(b"HCLF", &id(0x12)),
            sub(b"NAM6", &f(1.05)),
            sub(b"NAM7", &f(60.0)),
            sub(b"DOFT", &id(0x4000)),
            sub(b"SOFT", &id(0x4001)),
            sub(b"QNAM", &qnam),
        ],
    );
    let b = body(&n);
    let n = Npc::decode(b, false).unwrap();
    assert!(n.is_female());
    assert_eq!(n.template_flags(), 0x0101);
    assert_eq!(n.template, Some(FormRef(0x2000)));
    assert_eq!(n.skin, Some(FormRef(0x3000)));
    assert_eq!(n.head_parts, [FormRef(0x10), FormRef(0x11)]);
    assert_eq!(n.hair_color, Some(FormRef(0x12)));
    assert_eq!((n.height, n.weight), (Some(1.05), Some(60.0)));
    assert_eq!(n.default_outfit, Some(FormRef(0x4000)));
    assert_eq!(n.sleep_outfit, Some(FormRef(0x4001)));
    assert_eq!(n.texture_lighting, Some([0.5, 0.25, 1.0]));
    assert!(n.unknown.is_empty());
    assert_eq!(n.subrecords_raw(), b.data());
    let bad = rec(b"NPC_", 1, &[sub(b"NAM7", &[0; 3])]);
    assert!(Npc::decode(body(&bad), false).is_err());
}

#[test]
fn race_skeletons_follow_the_sex_markers() {
    let r = rec(
        b"RACE",
        1,
        &[
            sub(b"WNAM", &id(0x0D64)),
            sub(b"RNAM", &id(0x19)),
            sub(b"MNAM", &[]),
            sub(b"ANAM", &zs("Actors/Character/skeleton.nif")),
            sub(b"MODT", &[1, 2, 3]),
            sub(b"FNAM", &[]),
            sub(b"ANAM", &zs("Actors/Character/skeleton_female.nif")),
            // Body data: models that are not behaviors.
            sub(b"NAM1", &[]),
            sub(b"MNAM", &[]),
            sub(b"INDX", &[0, 0, 0, 0]),
            sub(b"MODL", &zs("body.nif")),
            // Behavior graphs.
            sub(b"NAM3", &[]),
            sub(b"MNAM", &[]),
            sub(b"MODL", &zs("Actors\\Character\\DefaultMale.hkx")),
            sub(b"MODT", &[1, 2]),
            sub(b"FNAM", &[]),
            sub(b"MODL", &zs("Actors\\Character\\DefaultFemale.hkx")),
            sub(b"NAM4", &[0, 0, 0, 0]),
            // Head data: the markers come back, no skeleton after them.
            sub(b"NAM0", &[]),
            sub(b"MNAM", &[]),
            sub(b"ANAM", &zs("not a skeleton")),
        ],
    );
    let b = body(&r);
    let r = Race::decode(b, false).unwrap();
    assert_eq!(r.skin, Some(FormRef(0x0D64)));
    assert_eq!(r.armor_race, Some(FormRef(0x19)));
    assert_eq!(r.skeleton(false), Some("Actors/Character/skeleton.nif"));
    assert_eq!(
        r.skeleton(true),
        Some("Actors/Character/skeleton_female.nif")
    );
    assert_eq!(r.height(true), 1.0);
    assert_eq!(
        r.behavior(false),
        Some("Actors\\Character\\DefaultMale.hkx")
    );
    assert_eq!(
        r.behavior(true),
        Some("Actors\\Character\\DefaultFemale.hkx")
    );
    assert_eq!(r.subrecords_raw(), b.data());

    let male_only = rec(
        b"RACE",
        2,
        &[sub(b"MNAM", &[]), sub(b"ANAM", &zs("skel.nif"))],
    );
    let r = Race::decode(body(&male_only), false).unwrap();
    assert_eq!(r.skeleton(true), Some("skel.nif"), "female falls back");
    assert_eq!(r.behavior(true), None);
}

/// `NordRace`'s impact fields: its body's material, its unarmed impact
/// data set and its beheading blood.
#[test]
fn race_impact_material_and_sets() {
    let r = rec(
        b"RACE",
        3,
        &[
            sub(b"NAM3", &[]),
            sub(b"MNAM", &[]),
            sub(b"MODL", &zs("Actors\\Character\\DefaultMale.hkx")),
            sub(b"NAM4", &id(0x12F3F)),
            sub(b"NAM5", &id(0xC190F)),
            sub(b"NAM7", &id(0xA6EF5)),
            // A MODL after NAM4 is no behavior any more.
            sub(b"MODL", &zs("not a behavior")),
        ],
    );
    let b = body(&r);
    let race = Race::decode(b, false).unwrap();
    assert_eq!(race.impact_material, Some(FormRef(0x12F3F)));
    assert_eq!(race.unarmed_impacts, Some(FormRef(0xC190F)));
    assert_eq!(race.decapitation_effect, Some(FormRef(0xA6EF5)));
    assert_eq!(
        race.behavior(false),
        Some("Actors\\Character\\DefaultMale.hkx")
    );
    assert_eq!(race.subrecords_raw(), b.data());
    // A null material is none.
    let r = rec(b"RACE", 4, &[sub(b"NAM4", &id(0))]);
    assert_eq!(Race::decode(body(&r), false).unwrap().impact_material, None);
}

#[test]
fn arma_fields_and_race_matching() {
    let bod2 = [id(0x4), id(2)].concat();
    let dnam = [vec![3u8, 5, 0x02, 0x00, 0xAB, 0xCD, 7, 0], f(0.5).to_vec()].concat();
    let a = rec(
        b"ARMA",
        1,
        &[
            sub(b"EDID", &zs("IronCuirassAA")),
            sub(b"BOD2", &bod2),
            sub(b"RNAM", &id(0x19)),
            sub(b"DNAM", &dnam),
            sub(b"MOD2", &zs("Armor/Iron/M/Cuirass_1.nif")),
            sub(b"MO2T", &[0; 12]),
            sub(b"MOD4", &zs("Armor/Iron/M/1stPerson_1.nif")),
            sub(b"NAM0", &id(0x77)),
            sub(b"MODL", &id(0x13746)),
            sub(b"MODL", &id(0x13740)),
        ],
    );
    let b = body(&a);
    let a = Arma::decode(b, false).unwrap();
    assert_eq!(a.body.unwrap().slots, 4);
    assert_eq!((a.priority(false), a.priority(true)), (3, 5));
    assert!(a.weight_slider(false));
    assert!(!a.weight_slider(true));
    assert!(a.fits(FormRef(0x19)));
    assert!(a.fits(FormRef(0x13740)));
    assert!(!a.fits(FormRef(0x13741)));
    assert_eq!(a.model(false), Some("Armor/Iron/M/Cuirass_1.nif"));
    assert_eq!(
        a.model(true),
        Some("Armor/Iron/M/Cuirass_1.nif"),
        "female falls back"
    );
    assert_eq!(
        a.first_person[0].as_deref(),
        Some("Armor/Iron/M/1stPerson_1.nif")
    );
    assert_eq!(a.skin_textures[0], Some(FormRef(0x77)));
    assert_eq!(a.unknown.len(), 1, "MO2T kept raw");
    assert_eq!(a.subrecords_raw(), b.data(), "DNAM tail preserved");
    let bad = rec(b"ARMA", 2, &[sub(b"DNAM", &[0; 8])]);
    assert!(Arma::decode(body(&bad), false).is_err());
}

/// The older `BODT` gives the slots when there is no `BOD2`: vanilla's
/// decapitation caps (`DecapitatedNeckAA`) carry only `BODT`, 12 bytes
/// (slots, flags and three unused bytes, armor type); 8-byte ones have
/// no armor type.
#[test]
fn arma_body_from_bodt() {
    let bodt = [id(1 << 21), [0, 0xa2, 0xcb, 0], id(2)].concat();
    let a = rec(b"ARMA", 1, &[sub(b"BODT", &bodt)]);
    let a = Arma::decode(body(&a), false).unwrap();
    let b = a.body.unwrap();
    assert_eq!((b.slots, b.armor_type), (1 << 21, 2));
    let short = rec(b"ARMA", 1, &[sub(b"BODT", &bodt[..8])]);
    let b = Arma::decode(body(&short), false).unwrap().body.unwrap();
    assert_eq!((b.slots, b.armor_type), (1 << 21, 0));
    // A BOD2 wins, in either order.
    let both = [id(4), id(1)].concat();
    for subs in [
        [sub(b"BODT", &bodt), sub(b"BOD2", &both)],
        [sub(b"BOD2", &both), sub(b"BODT", &bodt)],
    ] {
        let a = rec(b"ARMA", 1, &subs);
        assert_eq!(
            Arma::decode(body(&a), false).unwrap().body.unwrap().slots,
            4
        );
    }
}

/// `MO2S`/`MO3S`: per-shape texture sets (count, then name, `TXST`,
/// 3D index), as the Whiterun guards' Stormcloak meshes use.
#[test]
fn arma_alternate_textures() {
    let alt = |list: &[(&str, u32, u32)]| {
        let mut d = (list.len() as u32).to_le_bytes().to_vec();
        for (name, set, index) in list {
            d.extend((name.len() as u32).to_le_bytes());
            d.extend(name.as_bytes());
            d.extend(set.to_le_bytes());
            d.extend(index.to_le_bytes());
        }
        d
    };
    let a = rec(
        b"ARMA",
        1,
        &[
            sub(b"MOD2", &zs("Armor/StormCloaks/CuirassM_1.nif")),
            sub(
                b"MO2S",
                &alt(&[("StormCloak", 0x215A3, 1), ("Belt", 0x9, 0)]),
            ),
            sub(b"MO3S", &alt(&[("StormcloakF", 0x2150E, 0)])),
        ],
    );
    let a = Arma::decode(body(&a), false).unwrap();
    let names = |i: usize| {
        a.alternate_textures[i]
            .iter()
            .map(|t| (t.name.to_string(), t.texture_set, t.index))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(0),
        [
            ("StormCloak".to_owned(), FormRef(0x215A3), 1),
            ("Belt".to_owned(), FormRef(0x9), 0)
        ]
    );
    assert_eq!(names(1), [("StormcloakF".to_owned(), FormRef(0x2150E), 0)]);
    let short = rec(b"ARMA", 2, &[sub(b"MO2S", &alt(&[("x", 1, 0)])[..10])]);
    assert!(Arma::decode(body(&short), false).is_err());
}

#[test]
fn armo_addons_and_template() {
    let a = rec(
        b"ARMO",
        1,
        &[
            sub(b"INDX", &0u16.to_le_bytes()),
            sub(b"MODL", &id(0x100)),
            sub(b"INDX", &1u16.to_le_bytes()),
            sub(b"MODL", &id(0x101)),
            sub(b"TNAM", &id(0x55)),
        ],
    );
    let b = body(&a);
    let a = Armo::decode(b, false).unwrap();
    assert_eq!(a.addons, [FormRef(0x100), FormRef(0x101)]);
    assert_eq!(a.template, Some(FormRef(0x55)));
    assert_eq!(a.subrecords_raw(), b.data());
}

#[test]
fn otft_items() {
    let inam = [id(0x10), id(0x20), id(0x30)].concat();
    let o = rec(
        b"OTFT",
        1,
        &[sub(b"EDID", &zs("Outfit")), sub(b"INAM", &inam)],
    );
    let b = body(&o);
    let o = Otft::decode(b, false).unwrap();
    assert_eq!(o.items, [FormRef(0x10), FormRef(0x20), FormRef(0x30)]);
    assert_eq!(o.subrecords_raw(), b.data());
    let bad = rec(b"OTFT", 1, &[sub(b"INAM", &[0; 6])]);
    assert!(Otft::decode(body(&bad), false).is_err());
}

#[test]
fn lvln_entries_keep_their_padding() {
    let lvlo = |level: u16, form: u32| {
        [
            level.to_le_bytes().to_vec(),
            vec![0xAA, 0xBB],
            id(form).to_vec(),
            1u16.to_le_bytes().to_vec(),
            vec![0xCC, 0xDD],
        ]
        .concat()
    };
    let l = rec(
        b"LVLN",
        2,
        &[
            sub(b"LVLD", &[25]),
            sub(b"LVLF", &[1]),
            sub(b"LLCT", &[2]),
            sub(b"LVLO", &lvlo(1, 0x100)),
            sub(b"LVLO", &lvlo(10, 0x200)),
            sub(b"MODL", &zs("x.nif")),
        ],
    );
    let b = body(&l);
    let l = Lvln::decode(b, false).unwrap();
    assert_eq!((l.chance_none, l.flags), (Some(25), Some(1)));
    assert_eq!(l.entries.len(), 2);
    assert_eq!(l.entries[1].level, 10);
    assert_eq!(l.entries[1].form, FormRef(0x200));
    assert_eq!(l.subrecords_raw(), b.data(), "LVLO padding preserved");
    let bad = rec(b"LVLN", 3, &[sub(b"LVLO", &[0; 8])]);
    assert!(Lvln::decode(body(&bad), false).is_err());
}

#[test]
fn lvsp_entries_decode_like_the_other_leveled_lists() {
    let lvlo = |level: u16, form: u32| {
        [
            level.to_le_bytes().to_vec(),
            vec![0, 0],
            id(form).to_vec(),
            1u16.to_le_bytes().to_vec(),
            vec![0, 0],
        ]
        .concat()
    };
    let l = rec(
        b"LVSP",
        2,
        &[
            sub(b"LVLD", &[10]),
            sub(b"LVLF", &[1]),
            sub(b"LVLO", &lvlo(1, 0x100)),
            sub(b"LVLO", &lvlo(20, 0x200)),
        ],
    );
    let l = Lvsp::decode(body(&l), false).unwrap();
    assert_eq!((l.chance_none, l.flags), (Some(10), Some(1)));
    assert_eq!(
        l.entries
            .iter()
            .map(|e| (e.level, e.form))
            .collect::<Vec<_>>(),
        [(1, FormRef(0x100)), (20, FormRef(0x200))]
    );
    // A short entry is refused, and an LVLN is not an LVSP.
    let bad = rec(b"LVSP", 3, &[sub(b"LVLO", &[0; 8])]);
    assert!(Lvsp::decode(body(&bad), false).is_err());
    let other = rec(b"LVLN", 4, &[]);
    assert!(Lvsp::decode(body(&other), false).is_err());
}

/// Truncated, oversized and out-of-order fields of the actor views fail
/// or are kept raw instead of panicking or being misread.
#[test]
fn hostile_actor_fields() {
    let bad = |r: &[u8]| Npc::decode(body(r), false).is_err();
    assert!(
        bad(&rec(b"NPC_", 1, &[sub(b"ACBS", &[0; 23])])),
        "short ACBS"
    );
    assert!(
        bad(&rec(b"NPC_", 1, &[sub(b"CNTO", &[0; 7])])),
        "short CNTO"
    );
    assert!(bad(&rec(b"NPC_", 1, &[sub(b"ACBS", &[])])), "empty ACBS");

    // A skeleton before any sex marker belongs to no one.
    let r = rec(
        b"RACE",
        1,
        &[
            sub(b"ANAM", &zs("stray.nif")),
            sub(b"FNAM", &[]),
            sub(b"ANAM", &zs("female.nif")),
        ],
    );
    let r = Race::decode(body(&r), false).unwrap();
    assert_eq!(r.skeleton(false), None, "the stray one is dropped");
    assert_eq!(r.skeleton(true), Some("female.nif"));
    // A non-empty FNAM is not a sex marker.
    let r = rec(
        b"RACE",
        2,
        &[sub(b"FNAM", &[1, 2]), sub(b"ANAM", &zs("x.nif"))],
    );
    let r = Race::decode(body(&r), false).unwrap();
    assert_eq!((r.skeleton(false), r.skeleton(true)), (None, None));

    let dnam = |n: usize| rec(b"ARMA", 1, &[sub(b"DNAM", &vec![0; n])]);
    assert!(Arma::decode(body(&dnam(5)), false).is_err(), "short DNAM");
    assert!(Arma::decode(body(&dnam(0)), false).is_err(), "empty DNAM");

    let armo = |s: &[u8; 4], n: usize| rec(b"ARMO", 1, &[sub(s, &vec![0; n])]);
    assert!(Armo::decode(body(&armo(b"DNAM", 3)), false).is_err());
    assert!(Armo::decode(body(&armo(b"DATA", 4)), false).is_err());
    assert!(Armo::decode(body(&armo(b"BOD2", 7)), false).is_err());

    for n in [1, 5, 7] {
        let o = rec(b"OTFT", 1, &[sub(b"INAM", &vec![0; n])]);
        assert!(Otft::decode(body(&o), false).is_err(), "INAM of {n}");
    }
    let o = rec(b"OTFT", 1, &[sub(b"INAM", &[])]);
    assert!(Otft::decode(body(&o), false).unwrap().items.is_empty());

    for n in [0, 4, 11, 13] {
        let l = rec(b"LVLN", 1, &[sub(b"LVLO", &vec![0; n])]);
        assert!(Lvln::decode(body(&l), false).is_err(), "LVLO of {n}");
    }
    let l = rec(b"LVLN", 1, &[sub(b"LVLD", &[])]);
    assert!(Lvln::decode(body(&l), false).is_err(), "empty LVLD");
}

#[test]
fn npc_stats_ai_data_and_combat_style() {
    let mut dnam: Vec<u8> = (0..18).map(|i| 15 + i).collect();
    dnam.extend((0..18).map(|i| i % 3));
    for v in [50u16, 25, 75] {
        dnam.extend(v.to_le_bytes());
    }
    dnam.extend([0, 0]);
    dnam.extend(f(4096.0));
    dnam.extend([1, 0, 0, 0]);
    let mut aidt = vec![1u8, 3, 50, 0, 2, 1, 1, 0];
    for v in [100u32, 200, 300] {
        aidt.extend(v.to_le_bytes());
    }
    let n = rec(
        b"NPC_",
        0x1000,
        &[
            sub(b"DNAM", &dnam),
            sub(b"AIDT", &aidt),
            sub(b"ZNAM", &id(0x55)),
            sub(b"VTCK", &id(0x66)),
        ],
    );
    let n = Npc::decode(body(&n), false).unwrap();
    let s = n.stats.unwrap();
    assert_eq!(s.skill_values[0], 15);
    assert_eq!(s.skill_values[17], 32);
    assert_eq!(s.skill_offsets[4], 1);
    assert_eq!((s.health, s.magicka, s.stamina), (50, 25, 75));
    assert_eq!(s.far_away_distance, 4096.0);
    assert_eq!(s.geared_up_weapons, 1);
    let a = n.ai_data.unwrap();
    assert_eq!((a.aggression, a.confidence, a.energy), (1, 3, 50));
    assert_eq!((a.mood, a.assistance), (2, 1));
    assert!(a.aggro_radius_behavior);
    assert_eq!((a.warn, a.warn_attack, a.attack), (100, 200, 300));
    assert_eq!(n.combat_style, Some(FormRef(0x55)));
    assert_eq!(n.voice, Some(FormRef(0x66)));
    // Wrong sizes are errors.
    let short = rec(b"NPC_", 1, &[sub(b"DNAM", &[0; 51])]);
    assert!(Npc::decode(body(&short), false).is_err());
    let short = rec(b"NPC_", 1, &[sub(b"AIDT", &[0; 19])]);
    assert!(Npc::decode(body(&short), false).is_err());
    for wrong in [&[0; 3][..], &[0; 5]] {
        let n = rec(b"NPC_", 1, &[sub(b"VTCK", wrong)]);
        assert!(Npc::decode(body(&n), false).is_err());
    }
}

#[test]
fn class_weights() {
    let mut data = vec![0u8; 4];
    data.push(0xFF); // teaches nothing
    data.push(50);
    data.extend((0..18).map(|i| i as u8));
    data.extend(f(0.1));
    data.extend(3u32.to_le_bytes());
    data.extend([2, 1, 3, 0]);
    let c = rec(
        b"CLAS",
        0x77,
        &[sub(b"EDID", &zs("CombatWarrior1H")), sub(b"DATA", &data)],
    );
    let c = Clas::decode(body(&c), false).unwrap();
    assert_eq!(c.edid, "CombatWarrior1H");
    let d = c.data.unwrap();
    assert_eq!((d.teaches, d.max_training_level), (-1, 50));
    assert_eq!(d.skill_weights[3], 3);
    assert_eq!(d.bleedout_default, 0.1);
    assert_eq!(d.voice_points, 3);
    assert_eq!(d.attribute_weights, [2, 1, 3]);
    let bad = rec(b"CLAS", 1, &[sub(b"DATA", &[0; 35])]);
    assert!(Clas::decode(body(&bad), false).is_err());
}

#[test]
fn race_regeneration_and_unarmed_fields() {
    let mut data = vec![0u8; 16];
    for v in [1.0f32, 1.0, 50.0, 50.0] {
        data.extend(f(v));
    }
    data.extend(0u32.to_le_bytes());
    for v in [50.0f32, 50.0, 50.0, 300.0, 1.0, 1.0, 1.0] {
        data.extend(f(v));
    }
    data.extend(1u32.to_le_bytes()); // size
    data.extend((-1i32).to_le_bytes());
    data.extend((-1i32).to_le_bytes());
    data.extend(f(0.25)); // injured
    data.extend((-1i32).to_le_bytes());
    for v in [0.7f32, 3.0, 5.0, 4.0, 96.0] {
        data.extend(f(v));
    }
    data.resize(128, 0);
    let r = rec(b"RACE", 1, &[sub(b"DATA", &data)]);
    let d = Race::decode(body(&r), false).unwrap().data.unwrap();
    assert_eq!(d.starting_health, 50.0);
    assert_eq!(d.size, 1);
    assert_eq!(d.injured_health_pct, 0.25);
    assert_eq!(
        (d.health_regen, d.magicka_regen, d.stamina_regen),
        (0.7, 3.0, 5.0)
    );
    assert_eq!((d.unarmed_damage, d.unarmed_reach), (4.0, 96.0));
}

#[test]
fn race_attacks_pair_their_data_with_the_event_after() {
    let atkd = |mult: f32, flags: u32, kind: u32| {
        let mut d = Vec::new();
        d.extend(f(mult));
        d.extend(f(1.0)); // chance
        d.extend(id(0)); // spell
        d.extend(flags.to_le_bytes());
        d.extend(f(35.0));
        d.extend(f(35.0));
        d.extend(f(0.0));
        d.extend(id(kind));
        d.extend(f(0.0));
        d.extend(f(0.0));
        d.extend(f(0.5));
        d
    };
    let r = rec(
        b"RACE",
        1,
        &[
            sub(b"ATKD", &atkd(1.0, 0, 0)),
            sub(b"ATKE", &zs("attackStart")),
            sub(
                b"ATKD",
                &atkd(1.5, crate::actors::attack_flags::POWER, 0x914e5),
            ),
            sub(b"ATKE", &zs("attackPowerStartDualWield")),
        ],
    );
    let r = Race::decode(body(&r), false).unwrap();
    assert_eq!(r.attacks.len(), 2);
    assert_eq!(r.attacks[0].event, "attackStart");
    assert_eq!(r.attacks[0].attack_type, None);
    let dual = &r.attacks[1];
    assert_eq!(dual.event, "attackPowerStartDualWield");
    assert_eq!((dual.damage_mult, dual.stamina_mult), (1.5, 0.5));
    assert_eq!(dual.flags, crate::actors::attack_flags::POWER);
    assert_eq!(dual.attack_type, Some(FormRef(0x914e5)));
}
