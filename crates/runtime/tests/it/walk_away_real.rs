//! Three quests' walk-away topics over the real data: backing out of the
//! choices says the topic and runs its fragment, which sets a stage. Run
//! with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it walk_away_real:: -- --ignored --nocapture`.
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_loadorder::GlobalFormId;
use sky_papyrus::MemoryLog;
use sky_runtime::Runtime;
use sky_world::World;

use crate::natives_census::{ARCHIVES, Archives, MASTERS};

fn frames(rt: &mut Runtime) {
    for _ in 0..30 {
        rt.advance_time(Duration::from_millis(16), false, 0.0);
        rt.run_ops(200_000);
    }
}

fn game() -> Option<Runtime> {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return None;
    };
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    let vfs = sky_vfs::Vfs::builder()
        .archives(ARCHIVES.iter().map(|n| dir.join(n)).filter(|p| p.exists()))
        .build()
        .expect("vfs");
    let mut rt = Runtime::new(world, Archives(vfs), MemoryLog::default());
    rt.start_new_game().expect("startup");
    frames(&mut rt);
    Some(rt)
}

/// `speaker` answers `opening`, the player backs out of the choices: the
/// walk-away `topic` is said and `quest` gets to `stage`. An answer of
/// several lines is backed out of during its first.
fn backed_out(quest: u64, speaker: u64, opening: u64, topic: u64, stage: u16) {
    let Some(mut rt) = game() else {
        return;
    };
    let (quest, speaker) = (GlobalFormId(quest), GlobalFormId(speaker));
    rt.start_quest(quest);
    frames(&mut rt);
    let done = |rt: &Runtime| {
        rt.quest(quest)
            .is_some_and(|q| q.stages_done.contains(&stage))
    };
    assert!(!done(&rt));
    rt.dialogue_start(speaker);
    let mut lines = rt.dialogue_choose(speaker, GlobalFormId(opening));
    assert!(!lines.is_empty(), "the question");
    let topics = rt.dialogue_topics(speaker);
    assert!(!topics.is_empty(), "the choices");
    if lines.len() > 1 {
        lines = rt.dialogue_back_out(speaker, &lines);
    } else {
        rt.dialogue_line_ended(&lines[0]);
        lines = rt.dialogue_end(speaker);
    }
    assert_eq!(lines[0].topic, GlobalFormId(topic));
    for l in &lines {
        rt.dialogue_line_ended(l);
    }
    frames(&mut rt);
    assert!(done(&rt), "{:?}", rt.quest(quest));
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn delphine_takes_backing_out_for_an_answer() {
    backed_out(0x0003_2926, 0x0001_3485, 0x0002_0058, 0x000C_A628, 40);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn delphine_is_left_before_she_gets_to_the_choices() {
    // Two lines, and the walk-away topic is the first one's.
    backed_out(0x0003_2926, 0x0001_3485, 0x0003_28EB, 0x000C_A628, 40);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn thonar_takes_backing_out_for_an_answer() {
    backed_out(0x0006_A9A0, 0x0001_98E6, 0x0002_4CDE, 0x000B_EADB, 10);
}

/// Its fragment runs at the end of the line.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn louis_letrush_takes_backing_out_for_an_answer() {
    backed_out(0x0001_DA3C, 0x0001_9DCA, 0x0001_DA2E, 0x0001_DA2C, 5);
}
