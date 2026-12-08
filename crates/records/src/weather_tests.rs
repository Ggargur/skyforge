//! Synthetic `CLMT`/`WTHR` records.

use sky_esp::Record;

use super::*;
use crate::weather::*;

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

fn zs(s: &str) -> Vec<u8> {
    let mut v = s.as_bytes().to_vec();
    v.push(0);
    v
}

fn body(bytes: &[u8]) -> &'static RecordBody<'static> {
    let bytes: &'static [u8] = Vec::leak(bytes.to_vec());
    let rec = Record::parse(bytes).expect("record");
    Box::leak(Box::new(RecordBody::new(&rec).expect("body")))
}

fn le32(v: &[u32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn lef(v: &[f32]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

#[test]
fn clmt_decodes_and_round_trips() {
    let mut wlst = le32(&[0x100, 70, 0]);
    wlst.extend(le32(&[0x101, 30, 0x5]));
    let bytes = rec(
        b"CLMT",
        0x15f,
        &[
            sub(b"EDID", &zs("TestClimate")),
            sub(b"WLST", &wlst),
            sub(b"FNAM", &zs("Sky\\Sun.dds")),
            sub(b"GNAM", &zs("Sky\\SunGlare.dds")),
            sub(b"MODL", &zs("Sky\\Stars.nif")),
            sub(b"MODT", &[0u8; 12]),
            sub(b"TNAM", &[33, 60, 96, 123, 50, 0xC3]),
        ],
    );
    let b = body(&bytes);
    let c = Clmt::decode(b, false).unwrap();
    assert_eq!(c.edid, "TestClimate");
    assert_eq!(c.weathers.len(), 2);
    assert_eq!(c.weathers[0].weather, FormRef(0x100));
    assert_eq!(c.weathers[0].chance, 70);
    assert_eq!(c.weathers[1].global, FormRef(5));
    assert_eq!(c.sun_texture.as_deref(), Some("Sky\\Sun.dds"));
    assert_eq!(c.glare_texture.as_deref(), Some("Sky\\SunGlare.dds"));
    assert_eq!(c.model.as_deref(), Some("Sky\\Stars.nif"));
    let t = c.timing.unwrap();
    assert_eq!(
        (t.sunrise_begin, t.sunrise_end, t.sunset_begin, t.sunset_end),
        (33, 60, 96, 123)
    );
    assert_eq!(t.volatility, 50);
    assert_eq!(t.phase_length(), 3);
    assert!(t.has_masser() && t.has_secunda());
    assert_eq!(ClimateTiming::hours(33), 5.5);
    assert_eq!(c.subrecords_raw(), b.data());
    assert_eq!(c.unknown.len(), 1); // MODT
    assert!(matches!(decode(b, false), Ok(Some(Typed::Clmt(_)))));
}

#[test]
fn clmt_rejects_ragged_weather_list_and_bad_timing() {
    let bytes = rec(b"CLMT", 1, &[sub(b"WLST", &[0u8; 13])]);
    assert!(Clmt::decode(body(&bytes), false).is_err());
    let bytes = rec(b"CLMT", 1, &[sub(b"TNAM", &[0u8; 5])]);
    assert!(Clmt::decode(body(&bytes), false).is_err());
}

fn nam0(entries: usize) -> Vec<u8> {
    let mut d = Vec::new();
    for e in 0..entries {
        for t in 0..4u8 {
            d.extend([e as u8, t, 0xAA, 0]);
        }
    }
    d
}

#[test]
fn wthr_decodes_every_field() {
    let mut dalc32 = Vec::new();
    for i in 0..6u8 {
        dalc32.extend([i, i + 1, i + 2, 0]);
    }
    dalc32.extend([9, 8, 7, 0]);
    dalc32.extend(1.5f32.to_le_bytes());
    let mut pnam = vec![0u8; 512];
    pnam[16..20].copy_from_slice(&[1, 2, 3, 0]); // layer 1, sunrise
    let mut jnam = lef(&[1.0; 128]);
    jnam[16..20].copy_from_slice(&0.5f32.to_le_bytes());
    let mut qnam = vec![127u8; 32];
    qnam[2] = 168;
    let bytes = rec(
        b"WTHR",
        0x10a234,
        &[
            sub(b"EDID", &zs("TestClear")),
            sub(b"00TX", &zs("Sky\\A.dds")),
            sub(b"10TX", &zs("Sky\\B.dds")),
            sub(b"L0TX", &zs("Sky\\Fill.dds")),
            sub(b"LNAM", &le32(&[29])),
            sub(b"MNAM", &le32(&[0x77])),
            sub(b"NNAM", &le32(&[0x78])),
            sub(b"RNAM", &[127u8; 32]),
            sub(b"QNAM", &qnam),
            sub(b"PNAM", &pnam),
            sub(b"JNAM", &jnam),
            sub(b"NAM0", &nam0(17)),
            sub(b"FNAM", &lef(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 0.5, 0.25])),
            sub(
                b"DATA",
                &[
                    10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 0x05, 1, 2, 3, 30, 40, 50, 60,
                ],
            ),
            sub(b"NAM1", &le32(&[0xFF])),
            sub(b"SNAM", &[1, 0, 0, 0, 2, 0, 0, 0]),
            sub(b"TNAM", &le32(&[0x200])),
            sub(b"TNAM", &le32(&[0x201])),
            sub(b"IMSP", &le32(&[1, 2, 3, 4])),
            sub(b"HNAM", &le32(&[5, 6, 7, 8])),
            sub(b"DALC", &dalc32),
            sub(b"DALC", &dalc32[..24]),
            sub(b"MODL", &zs("Sky\\Extra.nif")),
            sub(b"NAM2", &[0u8; 16]),
        ],
    );
    let b = body(&bytes);
    let w = Wthr::decode(b, false).unwrap();
    assert_eq!(w.edid, "TestClear");
    assert_eq!(
        w.cloud_textures
            .iter()
            .map(|(l, p)| (*l, p.as_ref()))
            .collect::<Vec<_>>(),
        vec![(0, "Sky\\A.dds"), (1, "Sky\\B.dds"), (28, "Sky\\Fill.dds")]
    );
    assert_eq!(w.max_cloud_layers, Some(29));
    assert_eq!(w.precipitation, Some(FormRef(0x77)));
    assert_eq!(w.visual_effect, Some(FormRef(0x78)));
    assert_eq!(w.cloud_speed_x[2], 168);
    assert_eq!(w.cloud_colors.len(), 32);
    assert_eq!(w.cloud_colors[1][0], [1, 2, 3, 0]);
    assert_eq!(w.cloud_alphas.len(), 32);
    assert_eq!(w.cloud_alphas[1][0], 0.5);
    assert_eq!(w.colors.len(), 17);
    assert_eq!(
        w.color(WeatherColor::FogFar, TimeOfDay::Sunset),
        Some([12, 2, 0xAA, 0])
    );
    assert_eq!(
        w.color(WeatherColor::MoonGlare, TimeOfDay::Night),
        Some([16, 3, 0xAA, 0])
    );
    let fog = w.fog.unwrap();
    assert_eq!(
        (fog.day_near, fog.night_far, fog.night_max),
        (1.0, 4.0, 0.25)
    );
    assert_eq!(
        (fog.day_power, fog.night_power, fog.day_max),
        (5.0, 6.0, 0.5)
    );
    let d = w.data.unwrap();
    assert_eq!((d.wind_speed, d.sun_glare, d.flags), (10, 14, 5));
    assert_eq!(d.lightning_color, [1, 2, 3]);
    assert_eq!((d.wind_direction, d.wind_direction_range), (50, 60));
    assert_eq!(w.disabled_cloud_layers, Some(0xFF));
    assert_eq!(w.sounds, vec![(FormRef(1), 2)]);
    assert_eq!(w.sky_statics, vec![FormRef(0x200), FormRef(0x201)]);
    assert_eq!(
        w.image_spaces,
        Some([FormRef(1), FormRef(2), FormRef(3), FormRef(4)])
    );
    assert_eq!(w.volumetric_lighting.unwrap()[3], FormRef(8));
    assert_eq!(w.directional_ambient.len(), 2);
    assert_eq!(w.directional_ambient[0].cube[5], [5, 6, 7, 0]);
    assert_eq!(w.directional_ambient[0].specular, Some([9, 8, 7, 0]));
    assert_eq!(w.directional_ambient[0].fresnel_power, Some(1.5));
    assert_eq!(w.directional_ambient[1].specular, None);
    assert_eq!(w.model.as_deref(), Some("Sky\\Extra.nif"));
    assert_eq!(w.subrecords_raw(), b.data());
    assert!(matches!(decode(b, false), Ok(Some(Typed::Wthr(_)))));
}

#[test]
fn wthr_accepts_older_colour_tables_and_rejects_bad_sizes() {
    for n in [13usize, 14] {
        let bytes = rec(b"WTHR", 1, &[sub(b"NAM0", &nam0(n))]);
        let w = Wthr::decode(body(&bytes), false).unwrap();
        assert_eq!(w.colors.len(), n);
        assert_eq!(w.color(WeatherColor::SunGlare, TimeOfDay::Day), None);
    }
    for (sig, len) in [
        (b"NAM0", 100usize),
        (b"DATA", 18),
        (b"DALC", 30),
        (b"FNAM", 16),
        (b"IMSP", 12),
    ] {
        let bytes = rec(b"WTHR", 1, &[sub(sig, &vec![0u8; len])]);
        assert!(Wthr::decode(body(&bytes), false).is_err(), "{sig:?}");
    }
}

fn spgd_data(with_box: bool) -> Vec<u8> {
    let mut d: Vec<u8> = [675.0f32, 0.0, 0.35, 2.0, 0.0, 0.0, 0.0]
        .iter()
        .flat_map(|f| f.to_le_bytes())
        .collect();
    d.extend(le32(&[4, 2, PRECIPITATION_RAIN]));
    if with_box {
        d.extend(le32(&[1300]));
        d.extend(1.5f32.to_le_bytes());
    }
    d
}

#[test]
fn precipitation_decodes_both_data_sizes_and_round_trips() {
    let bytes = rec(
        b"SPGD",
        0x23C48,
        &[
            sub(b"EDID", &zs("RainParticles")),
            sub(b"DATA", &spgd_data(true)),
            sub(b"ICON", &zs("Effects\\FXRaindrops.dds")),
        ],
    );
    let b = body(&bytes);
    let p = Spgd::decode(b, false).expect("SPGD");
    assert_eq!(p.edid, "RainParticles");
    assert_eq!(p.texture.as_deref(), Some("Effects\\FXRaindrops.dds"));
    let d = p.data.expect("DATA");
    assert_eq!(d.gravity_velocity, 675.0);
    assert_eq!(d.particle_size, [0.35, 2.0]);
    assert_eq!((d.subtextures, d.kind), ([4, 2], PRECIPITATION_RAIN));
    assert_eq!((d.box_size, d.particle_density), (Some(1300), Some(1.5)));
    assert_eq!(p.subrecords_raw(), b.data());
    assert!(matches!(
        crate::decode(b, false).expect("decode"),
        Some(Typed::Spgd(_))
    ));

    let old = rec(b"SPGD", 1, &[sub(b"DATA", &spgd_data(false))]);
    let d = Spgd::decode(body(&old), false)
        .expect("SPGD")
        .data
        .expect("DATA");
    assert_eq!((d.box_size, d.particle_density), (None, None));
    assert_eq!(d.kind, PRECIPITATION_RAIN);

    let bad = rec(b"SPGD", 1, &[sub(b"DATA", &[0u8; 44])]);
    assert!(Spgd::decode(body(&bad), false).is_err());
}
