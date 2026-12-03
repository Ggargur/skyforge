use sky_esp::Record;

use crate::field::RecordBody;
use crate::model::world_model;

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
