//! What the port counts itself in the misc stats, each once per event.
use crate::common;

use common::{gid, world_of};
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource, ObjRef};
use sky_runtime::stats::PAGE;
use sky_runtime::{Runtime, form_handle};

/// Quests of each sort: a side quest with an objective, one without (a
/// helper), a miscellaneous one and a Daedric one with an objective.
fn quests() -> (Runtime, [GlobalFormId; 4]) {
    let quest = |id: u32, kind: u32, objective: bool| {
        let mut dnam = common::dnam(0);
        dnam[8..12].copy_from_slice(&kind.to_le_bytes());
        let mut b = sub(b"EDID", &zstr(&format!("Q{id:x}")));
        b.extend(sub(b"DNAM", &dnam));
        if objective {
            b.extend(sub(b"QOBJ", &10u16.to_le_bytes()));
            b.extend(sub(b"FNAM", &common::u32s(0)));
        }
        // Stage 10 completes it, as a log entry's flag does.
        b.extend(sub(b"INDX", &common::indx(10, 0)));
        b.extend(sub(b"QSDT", &[sky_records::quest::LOG_COMPLETE_QUEST]));
        record(b"QUST", 0, id, &b)
    };
    let mut all = quest(0x801, 8, true);
    all.extend(quest(0x802, 8, false));
    all.extend(quest(0x803, 6, true));
    all.extend(quest(0x804, 7, true));
    let mut f = tes4(1, 0, &[], None);
    f.extend(group(*b"QUST", 0, &all));
    let world = world_of(vec![("Stats.esm", f)]);
    let ids = [gid(0x801), gid(0x802), gid(0x803), gid(0x804)];
    let mut src = MemorySource::default();
    for script in common::library() {
        src.insert(script.name(), script.build());
    }
    let rt = Runtime::new(world, src, MemoryLog::default());
    (rt, ids)
}

fn complete(rt: &mut Runtime, quest: GlobalFormId) {
    let obj = ObjRef::new(form_handle(quest), "Quest");
    common::call(rt, obj, "CompleteQuest", vec![]);
}

#[test]
fn a_quest_counts_once_and_helpers_not_at_all() {
    let (mut rt, [side, helper, misc, daedric]) = quests();
    for _ in 0..2 {
        complete(&mut rt, side);
        complete(&mut rt, helper);
        complete(&mut rt, misc);
        complete(&mut rt, daedric);
    }
    assert_eq!(rt.query_stat("Quests Completed"), 2);
    assert_eq!(rt.query_stat("Daedric Quests Completed"), 1);
    // The game's scripts count this line, not the port.
    assert_eq!(rt.query_stat("Side Quests Completed"), 0);
    // And after a load, which brings the completed quest back as it was.
    let snap = rt.snapshot();
    let (mut again, _) = quests();
    again.restore(&snap);
    complete(&mut again, side);
    assert_eq!(again.query_stat("Quests Completed"), 2);
}

#[test]
fn a_stage_that_completes_a_quest_counts_it() {
    let (mut rt, [side, ..]) = quests();
    rt.start_quest(side);
    assert!(rt.set_stage(side, 10));
    rt.run_ops(1_000_000);
    complete(&mut rt, side);
    assert_eq!(rt.query_stat("Quests Completed"), 1);
}

#[test]
fn days_passed_is_the_clock() {
    let (mut rt, _) = quests();
    assert_eq!(rt.query_stat("days passed"), 0);
    rt.increment_stat("Days Passed", 5);
    rt.advance_time(std::time::Duration::ZERO, false, 3.5 * 24.0);
    assert_eq!(rt.query_stat("Days Passed"), 3);
}

#[test]
fn the_page_names_each_stat_once() {
    let mut names: Vec<&str> = PAGE.iter().flat_map(|c| c.iter().copied()).collect();
    assert_eq!(names.len(), 104);
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), 104);
}
