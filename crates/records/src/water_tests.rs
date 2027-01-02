//! Synthetic `WATR` records and the water subrecords of `CELL`/`WRLD`.

use sky_esp::Record;

use super::*;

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

fn put(d: &mut [u8], off: usize, x: f32) {
    d[off..off + 4].copy_from_slice(&x.to_le_bytes());
}

fn dnam(len: usize) -> Vec<u8> {
    let mut d = vec![0u8; len];
    put(&mut d, 4, 90.0);
    put(&mut d, 16, 1021.0);
    put(&mut d, 20, 0.8);
    put(&mut d, 24, 0.1);
    put(&mut d, 36, 1500.0);
    put(&mut d, 132, 0.6);
    put(&mut d, 172, 500.0);
    d[40..44].copy_from_slice(&[0x25, 0x34, 0x25, 0]);
    d[44..48].copy_from_slice(&[5, 0x10, 5, 0]);
    d[48..52].copy_from_slice(&[0x67, 0x7a, 0x75, 0]);
    put(&mut d, 100, 270.0);
    put(&mut d, 112, 0.019);
    put(&mut d, 184, 0.7);
    if len == 232 {
        d[228..].copy_from_slice(&2.0f32.to_le_bytes());
    }
    d
}

#[test]
fn watr_decodes_both_sizes_and_round_trips() {
    for (len, nam) in [(228usize, b"NNAM"), (232, b"NAM2")] {
        let bytes = rec(
            b"WATR",
            0x18,
            &[
                sub(b"EDID", &zs("DefaultWater")),
                sub(nam, &zs("Data\\Textures\\Water\\DefaultWater.dds")),
                sub(b"ANAM", &[100]),
                sub(b"FNAM", &[1]),
                sub(b"SNAM", &7u32.to_le_bytes()),
                sub(b"DNAM", &dnam(len)),
                sub(b"GNAM", &[0u8; 12]),
                sub(b"NAM0", &[0u8; 12]),
            ],
        );
        let w = Watr::decode(body(&bytes), false).unwrap();
        assert_eq!(w.edid, "DefaultWater");
        assert_eq!(w.noise_textures.len(), 1);
        assert_eq!(w.opacity, Some(100));
        let v = w.visual.as_ref().unwrap();
        assert_eq!(v.shallow_color, [0x25, 0x34, 0x25, 0]);
        assert_eq!(v.deep_color, [5, 0x10, 5, 0]);
        assert_eq!(v.reflection_color, [0x67, 0x7a, 0x75, 0]);
        assert_eq!(v.unused[1], 90.0);
        assert_eq!((v.sun_specular_power, v.reflectivity), (1021.0, 0.8));
        assert_eq!((v.fresnel_amount, v.fog_far), (0.1, 1500.0));
        assert_eq!((v.fog_amount(), v.uv_scale(0)), (0.6, 500.0));
        assert_eq!((v.wind_direction[0], v.wind_speed[0]), (270.0, 0.019));
        assert_eq!(v.amplitude_scale(0), 0.7);
        assert_eq!(v.flowmap_scale, (len == 232).then_some(2.0));
        assert_eq!(w.subrecords_raw(), body(&bytes).data());
        assert!(matches!(
            decode(body(&bytes), false).unwrap(),
            Some(Typed::Watr(_))
        ));
    }
}

#[test]
fn missing_tail_fields_take_xedit_defaults() {
    let v = crate::water::WaterVisual::default();
    assert_eq!(v.under_fog(), [1.0, 0.0, 1000.0]);
    assert_eq!((v.fog_amount(), v.uv_scale(0)), (1.0, 100.0));
}

#[test]
fn watr_rejects_wrong_dnam_size() {
    let bytes = rec(b"WATR", 1, &[sub(b"DNAM", &[0u8; 100])]);
    assert!(Watr::decode(body(&bytes), false).is_err());
}

#[test]
fn cell_water_and_wrld_water_subrecords() {
    let bytes = rec(
        b"CELL",
        5,
        &[
            sub(b"DATA", &[3, 0]),
            sub(b"XCLW", &(-120.5f32).to_le_bytes()),
            sub(b"XCWT", &0x18u32.to_le_bytes()),
        ],
    );
    let c = Cell::decode(body(&bytes), false).unwrap();
    assert_eq!(c.water_height, Some(-120.5));
    assert_eq!(c.water_type, Some(FormRef(0x18)));
    assert!(c.flags.unwrap() & world::CELL_HAS_WATER != 0);
    assert!(c.unknown.is_empty());
    assert_eq!(c.subrecords_raw(), body(&bytes).data());

    let bytes = rec(
        b"WRLD",
        6,
        &[
            sub(b"NAM2", &0x18u32.to_le_bytes()),
            sub(b"NAM3", &0x19u32.to_le_bytes()),
            sub(b"NAM4", &(-14000f32).to_le_bytes()),
            sub(b"DNAM", &[0, 0, 0, 0, 0, 0, 0x80, 0xBF]),
        ],
    );
    let w = Wrld::decode(body(&bytes), false).unwrap();
    assert_eq!(w.water, Some(FormRef(0x18)));
    assert_eq!(w.lod_water, Some(FormRef(0x19)));
    assert_eq!(w.lod_water_height, Some(-14000.0));
    assert_eq!(w.land_data, Some([0.0, -1.0]));
    assert!(w.unknown.is_empty());
}
