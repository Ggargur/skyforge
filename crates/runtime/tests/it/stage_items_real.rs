//! Stages of the main quest with more than one passing item (#514). Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it stage_items_real:: -- --ignored --nocapture`.
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, Value};
use sky_runtime::{Runtime, form_handle};
use sky_world::World;

use crate::natives_census::{ARCHIVES, Archives, MASTERS};

pub(crate) const MQ101: GlobalFormId = GlobalFormId(0x0003_372B);
const MQ102: GlobalFormId = GlobalFormId(0x0004_E50D);
pub(crate) const MQ104: GlobalFormId = GlobalFormId(0x0002_610C);
/// `MQ101KeepIntroSceneA` (Ralof's way is B) and `B`.
const KEEP_A: GlobalFormId = GlobalFormId(0x0002_0167);
const KEEP_B: GlobalFormId = GlobalFormId(0x0004_E1E2);

pub(crate) fn frames(rt: &mut Runtime) {
    for _ in 0..30 {
        rt.advance_time(Duration::from_millis(16), false, 0.0);
        rt.run_ops(200_000);
    }
}

pub(crate) fn game() -> Option<(Runtime, MemoryLog)> {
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
    frames(&mut rt);
    Some((rt, log))
}

fn set(rt: &mut Runtime, quest: GlobalFormId, stage: i32) {
    assert!(rt.set_stage(quest, stage), "{quest:?} {stage}");
    frames(rt);
}

fn done(rt: &Runtime, quest: GlobalFormId, stage: u16) -> bool {
    rt.quest(quest)
        .is_some_and(|q| q.stages_done.contains(&stage))
}

#[test]
#[ignore]
fn stage_250_starts_the_keep_scene_of_the_chosen_side() {
    for (path, scene, other) in [(1, KEEP_A, KEEP_B), (2, KEEP_B, KEEP_A)] {
        let Some((mut rt, _)) = game() else {
            return;
        };
        assert!(rt.start_quest(MQ101));
        frames(&mut rt);
        assert!(rt.vm_mut().set_variable(
            form_handle(MQ101),
            "MQ101QuestScript",
            "::FactionPath_var",
            Value::Int(path),
        ));
        set(&mut rt, MQ101, 250);
        assert!(rt.scene_playing(scene), "side {path}");
        assert!(!rt.scene_playing(other), "side {path}");
        // Stage 800 ends the keep and starts the next quest of the side.
        set(&mut rt, MQ101, 800);
        assert!(
            rt.quest(MQ102).is_some_and(|q| q.running),
            "side {path}: MQ102"
        );
    }
}

#[test]
#[ignore]
fn mq104_ends_whichever_of_160_and_170_comes_last() {
    for order in [[160, 170], [170, 160]] {
        let Some((mut rt, _)) = game() else {
            return;
        };
        set(&mut rt, MQ104, order[0]);
        assert!(!done(&rt, MQ104, 200), "{order:?}");
        set(&mut rt, MQ104, order[1]);
        assert!(done(&rt, MQ104, 200), "{order:?}");
    }
}
