//! Falling as the vanilla data gives it: `SKYRIM_DATA=... cargo test -p
//! sky-runtime --test it fall_real:: -- --ignored`.

use std::path::PathBuf;
use std::sync::Arc;

use sky_papyrus::{MemoryLog, MemorySource};
use sky_runtime::Runtime;
use sky_runtime::actor_values::AvSettings;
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
fn the_settings_cushioned_ethereal_and_paralysed() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    let s = AvSettings::from_world(&world);
    assert_eq!(
        (s.fall.min, s.fall.mult, s.fall.exponent),
        (600.0, 0.1, 1.45)
    );
    let npc = s.fall_npc;
    assert_eq!((npc.min, npc.mult, npc.exponent), (450.0, 0.1, 1.65));
    let mut rt = Runtime::new(world, MemorySource::default(), MemoryLog::default());
    let player = rt.player();
    let lost = |rt: &mut Runtime| {
        let before = rt.actor_value(player, "Health").expect("health");
        rt.fall(player, 700.0, 1.0);
        before - rt.actor_value(player, "Health").expect("health")
    };
    let plain = lost(&mut rt);
    assert!((plain - 10.0f32.powf(1.45)).abs() < 0.1, "{plain}");
    // Cushioned (`000BCD2B`), in a full set of iron armour.
    rt.add_perk(player, sky_loadorder::GlobalFormId(0x000B_CD2B));
    assert!(
        (lost(&mut rt) - plain).abs() < 0.01,
        "no armour, no cushion"
    );
    for item in [0x0001_2E49u64, 0x0001_2E4B, 0x0001_2E46, 0x0001_2E4D] {
        let item = sky_loadorder::GlobalFormId(item);
        rt.add_item(player, item, 1);
        rt.set_equipped(player, item, true);
    }
    let cushioned = lost(&mut rt);
    assert!((cushioned - plain / 2.0).abs() < 0.1, "{cushioned} {plain}");
    let apply = |rt: &mut Runtime, name: &str| {
        let item = rt.find_magic_item(name).expect(name);
        rt.apply_magic(Cast {
            item: &item,
            target: player,
            caster: Some(player),
            seconds: None,
            splash: false,
        });
    };
    apply(&mut rt, "VoiceBecomeEthereal1");
    assert!(rt.magic_flags(player).ethereal);
    assert_eq!(rt.fall(player, 5000.0, 1.0), None);
    rt.tick_magic(1000.0);
    apply(&mut rt, "Paralyze");
    assert!(rt.magic_flags(player).paralyzed);
    assert_eq!(rt.fall(player, 5000.0, 1.0), None);
}
