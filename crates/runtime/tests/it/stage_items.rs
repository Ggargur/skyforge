//! A stage set runs every stage item whose conditions pass (CK wiki "Quest
//! Stages Tab", #514).

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_papyrus::testutil::Script;
use sky_papyrus::{MemoryLog, MemorySource};
use sky_records::quest::{LOG_COMPLETE_QUEST, LOG_FAIL_QUEST, STAGE_SHUT_DOWN};
use sky_runtime::{Message, Runtime};
use std::time::Duration;

use crate::common::*;

const QUEST: u32 = 0xD10;

/// `GetStageDone` of a stage that is never done, so: never passes.
fn never() -> Vec<u8> {
    ctda(0, 1.0, 59, QUEST, 999)
}

fn item(flags: u8, conditions: &[Vec<u8>], text: Option<&str>) -> Vec<u8> {
    let mut b = sub(b"QSDT", &[flags]);
    b.extend(conditions.concat());
    if let Some(t) = text {
        b.extend(sub(b"CNAM", &zstr(t)));
    }
    b
}

fn booted() -> (Runtime, MemoryLog) {
    let vmad = quest_vmad(
        &[("QF_Items", vec![])],
        "QF_Items",
        &[
            (10, 0, "A"),
            (10, 1, "B"),
            (10, 2, "C"),
            (10, 3, "D"),
            (20, 0, "Slow"),
            (20, 1, "B"),
            (30, 0, "B"),
            (30, 1, "C"),
            (40, 0, "D"),
        ],
        QUEST,
        &[],
    );
    let quest = [
        sub(b"EDID", &zstr("Items")),
        sub(b"VMAD", &vmad),
        sub(b"DNAM", &dnam(0)),
        sub(b"INDX", &indx(10, 0)),
        item(0, &[never()], Some("Never.")),
        item(0, &[], Some("First.")),
        item(LOG_COMPLETE_QUEST, &[], Some("Second.")),
        item(LOG_FAIL_QUEST, &[], None),
        sub(b"INDX", &indx(20, STAGE_SHUT_DOWN)),
        item(0, &[], None),
        item(0, &[], None),
        // Item 1 passes only while stage 31 is not done, which item 0's
        // fragment sets: judged before either runs, both do.
        sub(b"INDX", &indx(30, 0)),
        item(0, &[], None),
        item(0, &[ctda(0, 0.0, 59, QUEST, 31)], None),
        sub(b"INDX", &indx(31, 0)),
        // No items: fragment 0.
        sub(b"INDX", &indx(40, 0)),
    ]
    .concat();
    let mut file = tes4(1, 0, &[], None);
    file.extend(group(*b"QUST", 0, &record(b"QUST", 0, QUEST, &quest)));
    let mut script = Script::new("QF_Items").extends("Quest");
    for name in ["A", "B", "C", "D"] {
        script = script.func("", name, event(&trace(name)));
    }
    let slow = format!("CallStatic Utility Wait ::NoneVar 5.0\n{}", trace("slow"));
    script = script.func("", "Slow", event(&slow));
    let mut src = MemorySource::default();
    for s in library().iter().chain([&script]) {
        src.insert(s.name(), s.build());
    }
    let log = MemoryLog::default();
    let world = world_of(vec![("Test.esm", file)]);
    let mut rt = Runtime::new(world, src, log.clone());
    assert!(rt.start_quest(gid(QUEST)));
    rt.run_ops(100_000);
    rt.take_messages();
    (rt, log)
}

fn set(rt: &mut Runtime, stage: i32) -> Vec<String> {
    assert!(rt.set_stage(gid(QUEST), stage));
    rt.run_ops(100_000);
    traces(rt)
}

fn traces(rt: &mut Runtime) -> Vec<String> {
    rt.take_messages()
        .into_iter()
        .filter_map(|m| match m {
            Message::Trace { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

#[test]
fn every_passing_item_runs_in_order_with_its_flags() {
    let (mut rt, _) = booted();
    assert_eq!(set(&mut rt, 10), ["B", "C", "D"]);
    let q = rt.quest(gid(QUEST)).expect("quest");
    assert!(q.completed && q.failed, "the flags of every passing item");
    // The last item with a text is the latest entry: the one shown.
    assert_eq!(q.log, [(10, 1), (10, 2)]);
}

#[test]
fn conditions_are_judged_before_the_first_fragment() {
    let (mut rt, _) = booted();
    assert_eq!(set(&mut rt, 30), ["B", "C"]);
}

#[test]
fn a_stage_without_items_runs_fragment_0() {
    let (mut rt, _) = booted();
    assert_eq!(set(&mut rt, 40), ["D"]);
}

#[test]
fn a_shut_down_stage_stops_the_quest_after_its_last_fragment() {
    let (mut rt, log) = booted();
    assert_eq!(set(&mut rt, 20), ["B"]);
    let running = |rt: &Runtime| rt.quest(gid(QUEST)).expect("quest").running;
    assert!(running(&rt), "the first item's fragment still waits");
    rt.advance_time(Duration::from_secs(6), false, 0.0);
    rt.run_ops(100_000);
    assert_eq!(traces(&mut rt), ["slow"], "{}", log.text());
    assert!(!running(&rt));
}

#[test]
fn a_save_between_the_fragments_still_stops_the_quest_after_the_last() {
    let (mut rt, _) = booted();
    assert_eq!(set(&mut rt, 20), ["B"]);
    let saved = rt.snapshot();
    let (mut loaded, _) = booted();
    loaded.restore(&saved);
    let running = |rt: &Runtime| rt.quest(gid(QUEST)).expect("quest").running;
    assert!(running(&loaded));
    loaded.advance_time(Duration::from_secs(6), false, 0.0);
    loaded.run_ops(100_000);
    assert_eq!(traces(&mut loaded), ["slow"]);
    assert!(!running(&loaded));
}
