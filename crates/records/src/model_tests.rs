use sky_esp::Record;

use crate::field::RecordBody;
use crate::model::{world_model, world_model_alternates};

fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend((data.len() as u16).to_le_bytes());
    v.extend(data);
    v
}

fn zs(s: &str) -> Vec<u8> {
    let mut v = s.as_bytes().to_vec();
    v.push(0);
    v
}

fn model_of(sig: &[u8; 4], subs: &[Vec<u8>]) -> Option<String> {
    let body = subs.concat();
    let mut data = sig.to_vec();
    data.extend((body.len() as u32).to_le_bytes());
    data.extend([0u8; 16]);
    data.extend(body);
    let r = Record::parse(&data).unwrap();
    let body = RecordBody::new(&r).unwrap();
    world_model(&body).unwrap().map(|c| c.into_owned())
}

#[test]
fn modl_for_plain_bases() {
    for sig in [
        b"STAT", b"MSTT", b"FURN", b"DOOR", b"CONT", b"ACTI", b"FLOR", b"TREE", b"MISC", b"WEAP",
        b"LIGH",
    ] {
        let got = model_of(
            sig,
            &[sub(b"EDID", &zs("x")), sub(b"MODL", &zs("a\\b.nif"))],
        );
        assert_eq!(got.as_deref(), Some("a\\b.nif"), "{sig:?}");
    }
}

#[test]
fn armo_uses_mod2_then_mod4_and_ignores_armature_modl() {
    let arma = sub(b"MODL", &0x1234u32.to_le_bytes());
    let both = [
        arma.clone(),
        sub(b"MOD2", &zs("m.nif")),
        sub(b"MOD4", &zs("f.nif")),
    ];
    assert_eq!(model_of(b"ARMO", &both).as_deref(), Some("m.nif"));
    let female = [arma.clone(), sub(b"MOD4", &zs("f.nif"))];
    assert_eq!(model_of(b"ARMO", &female).as_deref(), Some("f.nif"));
    assert_eq!(model_of(b"ARMO", &[arma]), None);
}

#[test]
fn none_when_absent_empty_or_unsupported() {
    assert_eq!(model_of(b"STAT", &[sub(b"EDID", &zs("x"))]), None);
    assert_eq!(model_of(b"STAT", &[sub(b"MODL", &zs(""))]), None);
    assert_eq!(model_of(b"NPC_", &[sub(b"MODL", &zs("a.nif"))]), None);
}

/// A `MODS`-style field: count, then per entry the name's length and bytes,
/// the `TXST` and the 3D index.
fn alt(list: &[(&str, u32, u32)]) -> Vec<u8> {
    let mut d = (list.len() as u32).to_le_bytes().to_vec();
    for (name, set, index) in list {
        d.extend((name.len() as u32).to_le_bytes());
        d.extend(name.as_bytes());
        d.extend(set.to_le_bytes());
        d.extend(index.to_le_bytes());
    }
    d
}

fn alternates_of(sig: &[u8; 4], subs: &[Vec<u8>]) -> Result<Vec<(String, u32, u32)>, String> {
    let body = subs.concat();
    let mut data = sig.to_vec();
    data.extend((body.len() as u32).to_le_bytes());
    data.extend([0u8; 16]);
    data.extend(body);
    let r = Record::parse(&data).unwrap();
    let body = RecordBody::new(&r).unwrap();
    world_model_alternates(&body)
        .map(|v| {
            v.into_iter()
                .map(|t| (t.name.into_owned(), t.texture_set.0, t.index))
                .collect()
        })
        .map_err(|e| e.to_string())
}

/// `MountainTrim01RiverbedEdge01` (Skyrim.esm 0005D0DF): two entries, a
/// bare shape name and one with the exporter's `:n` suffix, whose 3D
/// indices are their places among the model's shapes.
#[test]
fn mods_lists_each_shape_with_its_texture_set_and_3d_index() {
    let got = alternates_of(
        b"STAT",
        &[
            sub(b"EDID", &zs("MountainTrim01RiverbedEdge01")),
            sub(b"MODL", &zs("Landscape\\Mountains\\MountainTrim01.nif")),
            sub(
                b"MODS",
                &alt(&[("RockSkirt", 0xAE1, 1), ("MountainTrim01:4", 0x1301E, 2)]),
            ),
        ],
    )
    .unwrap();
    assert_eq!(
        got,
        [
            ("RockSkirt".to_owned(), 0xAE1, 1),
            ("MountainTrim01:4".to_owned(), 0x1301E, 2)
        ]
    );
}

/// Names are sized, not terminated: a name with spaces and dashes, an
/// empty one, and the counts of 0 and 1 all read exactly.
#[test]
fn mods_names_are_sized_and_counts_exact() {
    let long = "StockadeScaffoldBridgeNarrow:1 - L1_Inside:1";
    let modl = sub(b"MODL", &zs("a.nif"));
    let got = alternates_of(
        b"ACTI",
        &[
            modl.clone(),
            sub(b"MODS", &alt(&[(long, 7, 3), ("", 8, 0)])),
        ],
    )
    .unwrap();
    assert_eq!(got, [(long.to_owned(), 7, 3), (String::new(), 8, 0)]);
    assert_eq!(
        alternates_of(b"STAT", &[modl.clone(), sub(b"MODS", &alt(&[]))]),
        Ok(vec![])
    );
    assert_eq!(
        alternates_of(b"STAT", std::slice::from_ref(&modl)),
        Ok(vec![])
    );
    // A count beyond the entries, a name longer than the field, trailing
    // bytes: errors, not guesses.
    let mut over = alt(&[("x", 1, 0)]);
    over[0] = 2;
    assert!(alternates_of(b"STAT", &[modl.clone(), sub(b"MODS", &over)]).is_err());
    let mut long_name = alt(&[("x", 1, 0)]);
    long_name[4] = 40;
    assert!(alternates_of(b"STAT", &[modl.clone(), sub(b"MODS", &long_name)]).is_err());
    let mut tail = alt(&[("x", 1, 0)]);
    tail.push(0);
    assert!(alternates_of(b"STAT", &[modl, sub(b"MODS", &tail)]).is_err());
}

/// The alternates go with the model subrecord that won: `MO2S` with an
/// armor's `MOD2`, `MO4S` with its `MOD4` when it has no `MOD2`; a `MODS`
/// with no model before it is not the world model's.
#[test]
fn mods_follow_the_model_subrecord_that_won() {
    let arma = sub(b"MODL", &0x1234u32.to_le_bytes());
    let both = [
        arma.clone(),
        sub(b"MOD2", &zs("m.nif")),
        sub(b"MO2S", &alt(&[("Male", 1, 0)])),
        sub(b"MOD4", &zs("f.nif")),
        sub(b"MO4S", &alt(&[("Female", 2, 0)])),
    ];
    assert_eq!(alternates_of(b"ARMO", &both).unwrap()[0].0, "Male");
    let female = [
        arma,
        sub(b"MOD4", &zs("f.nif")),
        sub(b"MO4S", &alt(&[("Female", 2, 0)])),
    ];
    assert_eq!(alternates_of(b"ARMO", &female).unwrap()[0].0, "Female");
    let orphan = [sub(b"MODS", &alt(&[("x", 1, 0)]))];
    assert_eq!(alternates_of(b"STAT", &orphan), Ok(vec![]));
    assert_eq!(
        alternates_of(
            b"NPC_",
            &[
                sub(b"MODL", &zs("a.nif")),
                sub(b"MODS", &alt(&[("x", 1, 0)]))
            ]
        ),
        Ok(vec![])
    );
}
