//! Real-data round trip for water records. Run with:
//! `SKYRIM_DATA=/path/to/Data cargo test --release -p sky-records --test water_data -- --ignored --nocapture`

use std::path::PathBuf;

use sky_esp::Plugin;
use sky_records::{Cell, Imgs, RecordBody, RecordView, Watr, Wrld};

#[test]
#[ignore]
fn water_records_decode_and_round_trip() {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("set SKYRIM_DATA"));
    let (mut waters, mut cells_with_water, mut worlds, mut images) = (0, 0, 0, 0);
    let mut tally = std::collections::BTreeMap::new();
    let mut heights = std::collections::BTreeMap::new();
    for name in [
        "Skyrim.esm",
        "Update.esm",
        "Dawnguard.esm",
        "HearthFires.esm",
        "Dragonborn.esm",
    ] {
        let plugin = Plugin::open(dir.join(name)).expect("plugin");
        for rec in plugin.records().filter_map(Result::ok) {
            let body = RecordBody::new(&rec).expect("body");
            match rec.signature().to_string().as_str() {
                "WATR" => {
                    let w = Watr::decode(&body, false).expect("WATR");
                    assert_eq!(w.subrecords_raw(), body.data(), "{}", w.edid);
                    let v = w.visual.as_ref().expect("DNAM");
                    assert_eq!(w.noise_textures.len(), 3, "{}", w.edid);
                    assert_eq!(v.tail.len(), 26, "{}", w.edid);
                    println!(
                        "{name} {:<32} a{:>3} sunspec {:>6} refl {:.2} fres {:.2} fog {}..{} x{:.2} under {:?} refr {} spec {} uv {:?} amp {:?} depth {:?} flow {:?}",
                        w.edid,
                        w.opacity.unwrap_or(0),
                        v.sun_specular_power,
                        v.reflectivity,
                        v.fresnel_amount,
                        v.fog_near,
                        v.fog_far,
                        v.fog_amount(),
                        v.under_fog(),
                        v.refraction_magnitude(),
                        v.specular_power(),
                        [0, 1, 2].map(|i| v.uv_scale(i)),
                        [0, 1, 2].map(|i| v.amplitude_scale(i)),
                        v.depth_properties(),
                        v.flowmap_scale,
                    );
                    println!(
                        "    INAM {:?} GNAM {:?}",
                        w.image_space.map(|f| f.0),
                        w.related.map(|r| r.map(|f| f.0))
                    );
                    assert_eq!(v.unused, [0.1, 90.0, 0.5, 1.0], "{}", w.edid);
                    if w.edid == "DefaultWater" && name == "Update.esm" {
                        assert_eq!(v.shallow_color, [0x26, 0x27, 0x18, 0]);
                        assert_eq!(v.deep_color[..3], [5, 0x0e, 0x12]);
                        assert!(v.fog_far > v.fog_near);
                    }
                    waters += 1;
                }
                "CELL" => {
                    let c = Cell::decode(&body, false).expect("CELL");
                    assert_eq!(c.subrecords_raw(), body.data());
                    if c.water_height.is_some() {
                        cells_with_water += 1;
                    }
                    let flags = c.flags.unwrap_or(0);
                    if flags & 1 != 0 && c.water_height.is_some_and(|h| h.abs() < 1e9) {
                        *heights
                            .entry((flags & 2 != 0, c.water_height.map(|h| h as i64)))
                            .or_insert(0usize) += 1;
                    }
                    let valid = c.water_height.is_some_and(|h| h.abs() < 1e30);
                    *tally
                        .entry((
                            flags & 1 != 0,
                            flags & 2 != 0,
                            c.water_height.is_some(),
                            valid,
                        ))
                        .or_insert(0usize) += 1;
                }
                "IMGS" => {
                    let i = Imgs::decode(&body, false).expect("IMGS");
                    assert_eq!(i.subrecords_raw(), body.data(), "{}", i.edid);
                    images += 1;
                }
                "WRLD" => {
                    let w = Wrld::decode(&body, false).expect("WRLD");
                    assert_eq!(w.subrecords_raw(), body.data());
                    worlds += 1;
                }
                _ => {}
            }
        }
    }
    println!("(interior, has_water flag, has XCLW, XCLW finite) -> cells: {tally:?}");
    println!("interior finite XCLW by (flag, height): {heights:?}");
    println!("{waters} WATR, {cells_with_water} cells with XCLW, {worlds} WRLD, {images} IMGS");
    assert!(images > 100, "IMGS records decode ({images})");
    assert!(waters >= 60 && cells_with_water > 1000);
}
