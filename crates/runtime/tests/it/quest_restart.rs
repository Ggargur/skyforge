//! A quest without Run Once is reset when it starts again (CK wiki "Quest
//! Data Tab", #486).

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::testutil::Script;
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_records::quest::{
    LOG_COMPLETE_QUEST, QUEST_ALLOW_REPEATED_STAGES, QUEST_RUN_ONCE, STAGE_START_UP,
};
use sky_runtime::quest::MAX_LOG;
use sky_runtime::{EarlierRun, Runtime, form_handle};

use crate::common::*;
use crate::natives_census::{ARCHIVES, Archives, MASTERS};

const JOB: u32 = 0xD10;
const ONCE: u32 = 0xD11;
/// The job's alias is filled from this one's, so it starts only while
/// this one runs.
const GIVER: u32 = 0xD12;

fn quest(local: u32) -> ObjRef {
    ObjRef::new(form_handle(gid(local)), "Quest")
}

fn job(flags: u16, extra: &[u8]) -> Vec<u8> {
    let vmad = quest_vmad(
        &[("QF_Job", vec![])],
        "QF_Job",
        &[(10, 0, "Fragment_10")],
        JOB,
        &[],
    );
    [
        sub(b"EDID", &zstr("Job")),
        sub(b"VMAD", &vmad),
        // A main quest, so that the stats count it.
        sub(b"DNAM", &[&dnam(flags)[..8], &1u32.to_le_bytes()].concat()),
        sub(b"INDX", &indx(1, STAGE_START_UP)),
        sub(b"QSDT", &[0]),
        sub(b"INDX", &indx(10, 0)),
        sub(b"QSDT", &[0]),
        sub(b"CNAM", b"Halfway.\0"),
        sub(b"INDX", &indx(200, 0)),
        sub(b"QSDT", &[LOG_COMPLETE_QUEST]),
        sub(b"CNAM", b"Done.\0"),
        sub(b"QOBJ", &10u16.to_le_bytes()),
        sub(b"FNAM", &u32s(0)),
        extra.to_vec(),
    ]
    .concat()
}

fn runtime_with(job: Vec<u8>) -> (Runtime, MemoryLog) {
    let giver = [
        sub(b"EDID", &zstr("Giver")),
        sub(b"DNAM", &dnam(0)),
        alias(0, "Who", b"ALFR", 0x7),
    ]
    .concat();
    let once = [
        sub(b"EDID", &zstr("Once")),
        sub(b"DNAM", &dnam(QUEST_RUN_ONCE)),
        sub(b"INDX", &indx(10, 0)),
        sub(b"QSDT", &[0]),
    ]
    .concat();
    let mut quests = record(b"QUST", 0, JOB, &job);
    quests.extend(record(b"QUST", 0, ONCE, &once));
    quests.extend(record(b"QUST", 0, GIVER, &giver));
    let mut file = tes4(1, 0, &[], None);
    file.extend(group(*b"QUST", 0, &quests));
    let mut src = MemorySource::default();
    let frag =
        Script::new("QF_Job")
            .extends("Quest")
            .func("", "Fragment_10", event(&trace("halfway")));
    for s in library().iter().chain([&frag]) {
        src.insert(s.name(), s.build());
    }
    let log = MemoryLog::default();
    let world = world_of(vec![("Test.esm", file)]);
    (Runtime::new(world, src, log.clone()), log)
}

fn run(flags: u16) -> (Runtime, MemoryLog) {
    runtime_with(job(flags, &[]))
}

/// Takes the job to its end and stops it.
fn play(rt: &mut Runtime) {
    let q = gid(JOB);
    assert!(rt.start_quest(q));
    assert!(rt.set_stage(q, 10), "the stage sets");
    call(
        rt,
        quest(JOB),
        "SetObjectiveDisplayed",
        vec![Value::Int(10), true.into()],
    );
    assert!(rt.set_stage(q, 200));
    rt.run_ops(1_000_000);
    rt.stop_quest(q);
}

#[test]
fn a_quest_started_again_has_a_fresh_run() {
    for flags in [0, QUEST_ALLOW_REPEATED_STAGES] {
        let q = gid(JOB);
        let (mut rt, _) = run(flags);
        play(&mut rt);
        assert_eq!(rt.stats().fragments_run, 1);
        // Stopped, it still answers for its last run.
        let last = rt.quest(q).expect("state");
        assert!(last.completed && !last.running);
        assert_eq!(last.stages_done, [1, 10, 200]);
        assert!(last.objectives[&10].displayed);

        assert!(rt.start_quest(q));
        rt.run_ops(1_000_000);
        let new = rt.quest(q).expect("state");
        assert!(new.running && !new.completed && !new.failed);
        assert_eq!((new.stage, &new.stages_done[..]), (1, &[1][..]));
        assert!(new.objectives.is_empty());
        assert_eq!(new.log, [(1, 0)]);
        assert!(rt.set_stage(q, 10));
        rt.run_ops(1_000_000);
        assert_eq!(
            rt.stats().fragments_run,
            2,
            "the fragment runs in both runs"
        );
        // Start on a running quest resets nothing.
        assert!(rt.start_quest(q));
        assert_eq!(rt.quest(q).expect("state").stages_done, [1, 10]);
    }
}

#[test]
fn set_stage_on_a_stopped_quest_starts_it_fresh() {
    let (mut rt, _) = run(0);
    play(&mut rt);
    assert!(rt.set_stage(gid(JOB), 10));
    rt.run_ops(1_000_000);
    assert_eq!(rt.stats().fragments_run, 2);
    assert_eq!(rt.quest(gid(JOB)).expect("state").stages_done, [1, 10]);
}

#[test]
fn a_run_once_quest_is_neither_started_again_nor_reset() {
    let (mut rt, _) = run(0);
    let q = gid(ONCE);
    assert!(rt.start_quest(q) && rt.set_stage(q, 10));
    call(&mut rt, quest(ONCE), "Reset", vec![]);
    assert_eq!(rt.quest(q).expect("state").stages_done, [10]);
    rt.stop_quest(q);
    assert!(!rt.start_quest(q));
    assert_eq!(rt.quest(q).expect("state").stages_done, [10]);
}

#[test]
fn reset_does_nothing_to_a_stopped_quest() {
    let (mut rt, _) = run(0);
    play(&mut rt);
    call(&mut rt, quest(JOB), "Reset", vec![]);
    let s = rt.quest(gid(JOB)).expect("state");
    assert_eq!(s.stages_done, [1, 10, 200]);
    assert!(s.completed);
}

#[test]
fn a_start_that_cannot_fill_its_aliases_resets_nothing() {
    // External: the giver's alias, empty while the giver does not run.
    let from_giver = [
        sub(b"ALST", &u32s(0)),
        sub(b"ALID", &zstr("Giver")),
        sub(b"FNAM", &u32s(0)),
        sub(b"ALEQ", &u32s(GIVER)),
        sub(b"ALEA", &u32s(0)),
        sub(b"ALED", &[]),
    ]
    .concat();
    let (mut rt, _) = runtime_with(job(0, &from_giver));
    let q = gid(JOB);
    assert!(rt.start_quest(gid(GIVER)));
    play(&mut rt);
    rt.stop_quest(gid(GIVER));
    let before = rt.quest(q);
    assert!(!rt.start_quest(q));
    assert_eq!(rt.quest(q), before);
    assert_eq!(rt.journal_quests().iter().filter(|e| e.0 == q).count(), 1);
}

/// Running, completed and the log of a journal row.
type Row = (bool, bool, Vec<(u16, u16)>);

/// The journal keeps the finished run beside the new one, until the new
/// one is over; the stats count the quest once. A save between the runs
/// keeps both.
#[test]
fn the_finished_run_stays_in_the_journal_and_is_counted_once() {
    let q = gid(JOB);
    let rows = |rt: &Runtime| -> Vec<Row> {
        let all = rt.journal_quests();
        all.into_iter()
            .filter(|e| e.0 == q)
            .map(|e| (e.1.running, e.1.completed, e.1.log))
            .collect()
    };
    let done = (false, true, vec![(1, 0), (10, 0), (200, 0)]);
    let count = |rt: &mut Runtime| {
        let name = Value::from("Quests Completed");
        call_static(rt, "Game", "QueryStat", vec![name])
    };
    let (mut rt, _) = run(0);
    play(&mut rt);
    assert_eq!(rows(&rt), std::slice::from_ref(&done));
    assert!(matches!(count(&mut rt), Value::Int(1)));

    let (mut loaded, _) = run(0);
    loaded.restore(&rt.snapshot());
    assert!(loaded.start_quest(q));
    loaded.run_ops(1_000_000);
    assert_eq!(rows(&loaded), [(true, false, vec![(1, 0)]), done.clone()]);
    // Saved with the run under way, over a game that has its own runs.
    let (mut again, _) = run(0);
    play(&mut again);
    again.restore(&loaded.snapshot());
    assert_eq!(rows(&again), rows(&loaded));
    // A save without them forgets what the game before kept.
    let (mut fresh, _) = run(0);
    again.restore(&fresh.snapshot());
    assert_eq!(rows(&again), []);

    assert!(loaded.set_stage(q, 200));
    loaded.run_ops(1_000_000);
    assert_eq!(rows(&loaded), [(true, true, vec![(1, 0), (200, 0)])]);
    assert!(matches!(count(&mut loaded), Value::Int(1)));
}

/// The stage is set, and the quest stopped and started, before the stage's
/// work comes up: its flags do not mark the new run.
#[test]
fn a_stage_of_the_last_run_does_not_complete_the_new_one() {
    let (mut rt, _) = run(0);
    let q = gid(JOB);
    assert!(rt.start_quest(q));
    rt.run_ops(1_000_000);
    assert!(rt.set_stage(q, 200));
    rt.stop_quest(q);
    assert!(rt.start_quest(q));
    rt.run_ops(1_000_000);
    let s = rt.quest(q).expect("state");
    assert!(!s.completed && s.log == [(1, 0)], "{s:?}");
}

/// A real radiant quest through two runs, started as the game starts it:
/// the Companions' scripts send Aela's story event (`CRAela`) and the
/// story manager picks `CR02`. When its last stage stops it, the same
/// scripts send the event again.
#[test]
#[ignore]
fn a_companions_radiant_quest_runs_twice() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(std::path::PathBuf::from) else {
        return;
    };
    let world = std::sync::Arc::new(sky_world::World::open(&dir, &MASTERS).expect("world"));
    let game = || {
        let vfs = sky_vfs::Vfs::builder()
            .archives(
                ARCHIVES
                    .map(|n| dir.join(n))
                    .into_iter()
                    .filter(|p| p.exists()),
            )
            .build()
            .expect("vfs");
        Runtime::new(world.clone(), Archives(vfs), MemoryLog::default())
    };
    let run = |rt: &mut Runtime| {
        for _ in 0..600 {
            rt.advance_time(std::time::Duration::from_millis(33), false, 0.0);
            rt.run_ops(100_000);
        }
    };
    let (cr, aela) = (GlobalFormId::new(0, 0x25185), GlobalFormId::new(0, 0x1CF17));
    let state = |rt: &Runtime| rt.quest(cr).expect("CR02");
    let rows = |rt: &Runtime| {
        let all = rt.journal_quests();
        all.into_iter()
            .filter(|e| e.0 == cr)
            .map(|e| (e.1.running, e.1.completed))
            .collect::<Vec<_>>()
    };
    let counted = |rt: &mut Runtime| {
        let name = vec![Value::from("The Companions Quests Completed")];
        match call_static(rt, "Game", "QueryStat", name) {
            Value::Int(n) => n,
            other => panic!("{other:?}"),
        }
    };
    let finish = |rt: &mut Runtime| {
        for stage in [20, 100] {
            assert!(rt.set_stage(cr, stage), "stage {stage} sets");
            run(rt);
        }
    };
    let mut rt = game();
    rt.start_new_game().expect("startup");
    for _ in 0..6 {
        run(&mut rt);
    }
    let first = state(&rt);
    assert!(first.running && !first.completed, "{first:?}");
    assert_eq!(rt.quest_story_event(cr).and_then(|e| e.keyword), Some(aela));
    finish(&mut rt);
    // Stopped by its last stage, and started again by the game.
    let again = state(&rt);
    assert!(again.running && !again.completed, "{again:?}");
    assert_eq!(again.stages_done, first.stages_done);
    assert_eq!(again.objectives, first.objectives);
    assert_eq!(rows(&rt), [(true, false), (false, true)]);
    assert_eq!(counted(&mut rt), 1);

    let saved = rt.snapshot();
    let mut rt = game();
    rt.restore(&saved);
    assert_eq!(state(&rt), again);
    assert_eq!(rows(&rt), [(true, false), (false, true)]);
    finish(&mut rt);
    assert_eq!(counted(&mut rt), 1, "a radiant quest counts once");
}

#[test]
fn a_saves_earlier_runs_are_checked() {
    let run = EarlierRun::default();
    let at = |id| (gid(id), run.clone());
    assert!(EarlierRun::check(&[at(JOB), at(ONCE)]).is_ok());
    assert!(EarlierRun::check(&[at(JOB), at(JOB)]).is_err(), "twice");
    let long = EarlierRun {
        log: vec![(10, 0); MAX_LOG + 1],
        ..EarlierRun::default()
    };
    assert!(EarlierRun::check(&[(gid(JOB), long)]).is_err());
}
