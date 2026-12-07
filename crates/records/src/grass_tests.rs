//! Synthetic `GRAS` records laid out like the vanilla ones.

use sky_esp::Record;

use super::*;
use crate::grass::*;

fn sub(sig: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut v = sig.to_vec();
    v.extend((data.len() as u16).to_le_bytes());
    v.extend(data);
    v
}

fn rec(subs: &[Vec<u8>]) -> &'static RecordBody<'static> {
    let body = subs.concat();
    let mut v = b"GRAS".to_vec();
    v.extend((body.len() as u32).to_le_bytes());
    v.extend(0u32.to_le_bytes());
    v.extend(0x1234u32.to_le_bytes());
    v.extend([0u8; 8]);
    v.extend(body);
    let bytes: &'static [u8] = Vec::leak(v);
    let rec = Record::parse(bytes).expect("record");
    Box::leak(Box::new(RecordBody::new(&rec).expect("body")))
}

fn data() -> Vec<u8> {
    let mut d = vec![60u8, 0, 40, 0];
    d.extend(32u16.to_le_bytes());
    d.extend(0u16.to_le_bytes());
    d.extend(4u32.to_le_bytes());
    for f in [16.0f32, 0.3, 0.2, 7.5] {
        d.extend(f.to_le_bytes());
    }
    d.extend([GRASS_FIT_TO_SLOPE | GRASS_VERTEX_LIGHTING, 0, 0, 0]);
    d
}

#[test]
fn grass_decodes_its_data_and_round_trips() {
    let body = rec(&[
        sub(b"EDID", b"FieldGrass01\0"),
        sub(b"OBND", &[0u8; 12]),
        sub(b"MODL", b"Landscape\\Grass\\FieldGrass01.nif\0"),
        sub(b"MODT", &[1, 2, 3]),
        sub(b"DATA", &data()),
    ]);
    let g = Gras::decode(body, false).expect("GRAS");
    assert_eq!(g.edid, "FieldGrass01");
    assert_eq!(
        g.model.as_deref(),
        Some("Landscape\\Grass\\FieldGrass01.nif")
    );
    let d = g.data.expect("DATA");
    assert_eq!((d.density, d.min_slope, d.max_slope), (60, 0, 40));
    assert_eq!((d.units_from_water, d.water_type), (32, 4));
    assert_eq!(d.position_range, 16.0);
    assert_eq!(d.height_range, 0.3);
    assert_eq!(d.color_range, 0.2);
    assert_eq!(d.wave_period, 7.5);
    assert!(d.fit_to_slope() && d.vertex_lighting() && !d.uniform_scaling());
    assert_eq!(g.subrecords_raw(), body.data());
}

#[test]
fn short_grass_data_is_an_error() {
    let body = rec(&[sub(b"DATA", &[0u8; 12])]);
    assert!(Gras::decode(body, false).is_err());
}

#[test]
fn typed_decodes_grass() {
    let body = rec(&[sub(b"EDID", b"G\0"), sub(b"DATA", &data())]);
    assert!(matches!(
        crate::decode(body, false).expect("decode"),
        Some(Typed::Gras(_))
    ));
}
