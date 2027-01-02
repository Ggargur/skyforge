//! Water breathing as the vanilla data gives it: `SKYRIM_DATA=... cargo
//! test -p sky-runtime --test it breath_real:: -- --ignored`.

use std::path::PathBuf;
use std::sync::Arc;

use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::Runtime;
use sky_runtime::magic::Cast;
use sky_world::World;

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_potion_an_enchantment_and_the_argonians_breathe_water() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    for (edid, seconds) in [
        ("Waterbreathing01", Some(15.0)),
        ("Waterbreathing", Some(60.0)),
        ("RaceArgonianWaterbreathing", None),
        ("EnchArmorWaterbreathing", None),
    ] {
        let mut rt = Runtime::new(
            Arc::clone(&world),
            MemorySource::default(),
            MemoryLog::default(),
        );
        let player = rt.player();
        rt.breathe(30.0, true);
        let item = rt.find_magic_item(edid).unwrap_or_else(|| panic!("{edid}"));
        rt.apply_magic(Cast {
            item: &item,
            target: player,
            caster: Some(player),
            seconds: None,
            splash: false,
        });
        for _ in 0..10 {
            assert!(!rt.breathe(1.0, true), "{edid}");
        }
        assert_eq!(rt.breath_held(), 0.0, "{edid}");
        // It ends with the effect.
        if let Some(s) = seconds {
            rt.tick_magic(s + 1.0);
            rt.breathe(1.0, true);
            assert_eq!(rt.breath_held(), 1.0, "{edid} after {s}");
        }
    }
    // Without any, the 22 seconds and then the health goes.
    let mut rt = Runtime::new(world, MemorySource::default(), MemoryLog::default());
    let player = rt.player();
    let full = rt.actor_value(player, "Health").expect("health");
    for _ in 0..23 {
        rt.breathe(1.0, true);
    }
    let now = rt.actor_value(player, "Health").expect("health");
    assert!((now - full * 0.92).abs() < 0.01, "{full} {now}");
}
