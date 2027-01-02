//! Every `IMAD` of the game reads whole, by the layout of
//! `sky_records::imad`.

use std::path::PathBuf;

use sky_esp::Plugin;
use sky_records::{Imad, RecordBody, RecordView};

#[test]
#[ignore]
fn every_image_space_modifier_decodes() {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("set SKYRIM_DATA"));
    let mut seen = 0;
    for name in [
        "Skyrim.esm",
        "Update.esm",
        "Dawnguard.esm",
        "HearthFires.esm",
        "Dragonborn.esm",
    ] {
        let plugin = Plugin::open(dir.join(name)).expect("plugin");
        for rec in plugin.records().filter_map(Result::ok) {
            if rec.signature().to_string() != "IMAD" {
                continue;
            }
            let body = RecordBody::new(&rec).expect("body");
            let i = Imad::decode(&body, false).expect("IMAD");
            assert_eq!(i.subrecords_raw(), body.data(), "{}", i.edid);
            assert!(i.unknown.is_empty(), "{}: {:?}", i.edid, i.unknown);
            assert!(i.duration.is_finite() && i.duration >= 0.0, "{}", i.edid);
            println!(
                "{name} {} anim={} dur={} tint={:?} fade={:?} sat={:?} bri={:?} con={:?} blur={} dv={} rad={} dof={}",
                i.edid,
                i.animatable,
                i.duration,
                i.tint,
                i.fade,
                i.values[0x11],
                i.values[0x12],
                i.values[0x13],
                i.blur.len(),
                i.double_vision.len(),
                i.radial_blur[0].len(),
                i.depth_of_field[0].len(),
            );
            seen += 1;
        }
    }
    println!("{seen} modifiers");
    assert!(seen > 100, "{seen}");
}
