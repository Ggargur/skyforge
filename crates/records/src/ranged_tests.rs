//! `AMMO` and `PROJ` over synthetic records.

use sky_esp::Record;

use crate::field::{FormRef, RecordBody};
use crate::items::RecordView;
use crate::ranged::{AMMO_NON_BOLT, Ammo, PROJ_ARROW, Proj};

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

fn ammo_data(projectile: u32, flags: u32, damage: f32, value: u32) -> Vec<u8> {
    let mut d = projectile.to_le_bytes().to_vec();
    d.extend(flags.to_le_bytes());
    d.extend(damage.to_le_bytes());
    d.extend(value.to_le_bytes());
    d
}

#[test]
fn ammo_reads_its_projectile_damage_and_kind() {
    let bytes = rec(
        b"AMMO",
        0x1397D,
        &[
            sub(b"EDID", b"IronArrow\0"),
            sub(b"MODL", b"Weapons\\Iron\\IronArrow.nif\0"),
            sub(b"ZZZZ", &[9]),
            sub(b"DATA", &ammo_data(0x3BE11, AMMO_NON_BOLT, 8.0, 1)),
        ],
    );
    let b = body(&bytes);
    let a = Ammo::decode(b, false).unwrap();
    assert_eq!(a.edid, "IronArrow");
    assert_eq!(a.model.as_deref(), Some("Weapons\\Iron\\IronArrow.nif"));
    let d = a.data.unwrap();
    assert_eq!(d.projectile, FormRef(0x3BE11));
    assert_eq!((d.damage, d.value, d.weight), (8.0, 1, None));
    assert!(!d.is_bolt());
    assert_eq!(a.unknown.len(), 1);
    assert_eq!(a.subrecords_raw(), b.data());
}

#[test]
fn ammo_takes_the_newer_weight_and_refuses_other_sizes() {
    let mut data = ammo_data(1, 0, 10.0, 3);
    data.extend(0.1f32.to_le_bytes());
    let a = Ammo::decode(body(&rec(b"AMMO", 1, &[sub(b"DATA", &data)])), false).unwrap();
    let d = a.data.unwrap();
    assert_eq!(d.weight, Some(0.1));
    assert!(d.is_bolt());
    for n in [0, 15, 17, 24] {
        let bad = rec(b"AMMO", 1, &[sub(b"DATA", &vec![0u8; n])]);
        assert!(Ammo::decode(body(&bad), false).is_err(), "{n} bytes");
    }
}

fn proj_data(len: usize) -> Vec<u8> {
    let mut d = vec![0u8; 92];
    d[2..4].copy_from_slice(&PROJ_ARROW.to_le_bytes());
    d[4..8].copy_from_slice(&0.35f32.to_le_bytes());
    d[8..12].copy_from_slice(&3600.0f32.to_le_bytes());
    d[12..16].copy_from_slice(&120000.0f32.to_le_bytes());
    d[48..52].copy_from_slice(&0.5f32.to_le_bytes());
    d[52..56].copy_from_slice(&0.44f32.to_le_bytes());
    d[72..76].copy_from_slice(&2.0f32.to_le_bytes());
    d[76..80].copy_from_slice(&8.0f32.to_le_bytes());
    d.truncate(len);
    d
}

#[test]
fn proj_reads_how_it_flies() {
    let bytes = rec(
        b"PROJ",
        0x3BE11,
        &[
            sub(b"EDID", b"ArrowIronProjectile\0"),
            sub(b"MODL", b"Weapons\\Iron\\IronArrowFlight.nif\0"),
            sub(b"DATA", &proj_data(92)),
            sub(b"NAM1", b"flash.nif\0"),
        ],
    );
    let b = body(&bytes);
    let p = Proj::decode(b, false).unwrap();
    assert_eq!(
        p.model.as_deref(),
        Some("Weapons\\Iron\\IronArrowFlight.nif")
    );
    let d = p.data.unwrap();
    assert_eq!(d.kind, PROJ_ARROW);
    assert_eq!((d.gravity, d.speed, d.range), (0.35, 3600.0, 120000.0));
    assert_eq!((d.fade_duration, d.impact_force), (0.5, 0.44));
    assert_eq!((d.collision_radius, d.lifetime), (2.0, 8.0));
    assert_eq!(p.subrecords_raw(), b.data());
}

#[test]
fn a_short_proj_keeps_its_head_and_a_tiny_one_is_refused() {
    let p = Proj::decode(
        body(&rec(b"PROJ", 1, &[sub(b"DATA", &proj_data(16))])),
        false,
    )
    .unwrap();
    let d = p.data.unwrap();
    assert_eq!(
        (d.speed, d.lifetime, d.collision_radius),
        (3600.0, 0.0, 0.0)
    );
    let bad = rec(b"PROJ", 1, &[sub(b"DATA", &proj_data(15))]);
    assert!(Proj::decode(body(&bad), false).is_err());
}
