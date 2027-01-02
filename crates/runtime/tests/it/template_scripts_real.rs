//! The dragons of the game burn and give their soul through their
//! template's scripts. Run with `SKYRIM_DATA="<Skyrim>/Data" cargo test -p
//! sky-runtime --test it template_scripts_real:: -- --ignored --nocapture`.
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_loadorder::GlobalFormId;
use sky_papyrus::MemoryLog;
use sky_runtime::{Runtime, form_handle};
use sky_world::World;

use crate::natives_census::{ARCHIVES, Archives, MASTERS};

const MQ104: GlobalFormId = GlobalFormId(0x0002_610C);
const MQ106: GlobalFormId = GlobalFormId(0x0003_2926);
const MIRMULNIR: GlobalFormId = GlobalFormId(0x0005_A6CA);
const SAHLOKNIR: GlobalFormId = GlobalFormId(0x0003_2D9F);

fn seconds(rt: &mut Runtime, n: u32) {
    for _ in 0..n * 10 {
        rt.advance_time(Duration::from_millis(100), false, 0.0);
        rt.run_ops(200_000);
    }
}

fn game() -> Option<(Runtime, MemoryLog)> {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return None;
    };
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    let vfs = sky_vfs::Vfs::builder()
        .archives(ARCHIVES.iter().map(|n| dir.join(n)).filter(|p| p.exists()))
        .build()
        .expect("vfs");
    let log = MemoryLog::default();
    let mut rt = Runtime::new(world, Archives(vfs), log.clone());
    rt.start_new_game().expect("startup");
    seconds(&mut rt, 3);
    Some((rt, log))
}

/// Loads `dragon` beside the player and kills it, then waits for the death
/// sequence.
fn kill(rt: &mut Runtime, dragon: GlobalFormId) {
    rt.set_disabled(dragon, false);
    rt.reference_loaded(dragon);
    let at = rt.placement(dragon).expect("placed");
    rt.set_player_placement(at.position, at.angle);
    seconds(rt, 2);
    let player = rt.player();
    assert!(rt.kill_outright(dragon, Some(player)));
    seconds(rt, 60);
}

fn burns(rt: &Runtime, dragon: GlobalFormId) -> bool {
    rt.vm()
        .get_variable(form_handle(dragon), "dragonActorSCRIPT", "MiraakAppeared")
        .is_some()
}

fn souls(rt: &Runtime) -> f32 {
    rt.actor_value(rt.player(), "dragonsouls").unwrap_or(0.0)
}

fn done(rt: &Runtime, quest: GlobalFormId, stage: u16) -> bool {
    rt.quest(quest)
        .is_some_and(|q| q.stages_done.contains(&stage))
}

#[test]
#[ignore]
fn mirmulnir_gives_his_soul_at_the_watchtower() {
    let Some((mut rt, log)) = game() else {
        return;
    };
    assert!(rt.set_stage(MQ104, 10));
    seconds(&mut rt, 3);
    assert_eq!(souls(&rt), 0.0);
    kill(&mut rt, MIRMULNIR);
    for line in log.text().lines().filter(|l| l.contains("native")) {
        eprintln!("{line}");
    }
    assert!(burns(&rt, MIRMULNIR), "no dragonActorSCRIPT");
    for stage in [85, 90] {
        assert!(done(&rt, MQ104, stage), "MQ104 {stage}");
    }
    // `DragonsAbsorbed` counts the soul; stage 90 then spends it on Fus.
    assert_eq!(rt.global(GlobalFormId(0x0001_C0F2)), Some(1.0));
    assert_eq!(souls(&rt), 0.0);
    assert!(rt.is_word_unlocked(GlobalFormId(0x0001_3E22)), "Fus");
}

#[test]
#[ignore]
fn sahloknir_gives_his_soul_at_kynesgrove() {
    let Some((mut rt, _)) = game() else {
        return;
    };
    assert!(rt.set_stage(MQ106, 10));
    seconds(&mut rt, 3);
    kill(&mut rt, SAHLOKNIR);
    assert!(burns(&rt, SAHLOKNIR), "no dragonActorSCRIPT");
    assert!(done(&rt, MQ106, 155), "MQ106 155");
    assert_eq!(souls(&rt), 1.0);
}

/// A dragon of the wild: `LvlDragon` over its leveled list, made at play.
#[test]
#[ignore]
fn a_leveled_dragon_of_the_wild_gives_its_soul() {
    let Some((mut rt, _)) = game() else {
        return;
    };
    let player = rt.player();
    let dragon = rt
        .place_at(GlobalFormId(0x0005_EACE), player, 1)
        .expect("placed");
    kill(&mut rt, dragon);
    assert!(burns(&rt, dragon), "no dragonActorSCRIPT");
    assert_eq!(souls(&rt), 1.0);
}
