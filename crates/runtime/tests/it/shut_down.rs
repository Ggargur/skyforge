//! A quest's shut-down stage runs whenever the quest stops, and its
//! registered updates end with it (CK wiki "Quest Stages Tab" and
//! "RegisterForUpdate - Form", #516).

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_papyrus::testutil::Script;
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_records::quest::STAGE_SHUT_DOWN;
use sky_runtime::{Message, Runtime, alias_handle, form_handle};
use std::time::Duration;

use crate::common::*;

const QUEST: u32 = 0xD10;

fn booted() -> Runtime {
    let vmad = quest_vmad(
        &[("QF_Shut", vec![])],
        "QF_Shut",
        &[(200, 0, "Shut")],
        QUEST,
        &[],
    );
    let quest = [
        sub(b"EDID", &zstr("Shut")),
        sub(b"VMAD", &vmad),
        sub(b"DNAM", &dnam(0)),
        sub(b"INDX", &indx(10, 0)),
        sub(b"QSDT", &[0]),
        sub(b"INDX", &indx(200, STAGE_SHUT_DOWN)),
        sub(b"QSDT", &[0]),
        alias(0, "Who", b"ALFR", 0x7),
    ]
    .concat();
    let mut file = tes4(1, 0, &[], None);
    file.extend(group(*b"QUST", 0, &record(b"QUST", 0, QUEST, &quest)));
    // A second Stop() in the fragment, then a latent wait with the aliases
    // still to be read after it.
    let shut = [
        "CallMethod Stop self ::NoneVar 0".to_owned(),
        trace("shut"),
        "CallStatic Utility Wait ::NoneVar 5.0".to_owned(),
        trace("shut over"),
    ]
    .join("\n");
    let script = Script::new("QF_Shut")
        .extends("Quest")
        .func("", "Shut", event(&shut));
    let mut src = MemorySource::default();
    for s in library().iter().chain([&script]) {
        src.insert(s.name(), s.build());
    }
    let world = world_of(vec![("Test.esm", file)]);
    Runtime::new(world, src, MemoryLog::default())
}

fn started() -> Runtime {
    let mut rt = booted();
    assert!(rt.start_quest(gid(QUEST)));
    run(&mut rt);
    rt
}

fn run(rt: &mut Runtime) -> Vec<String> {
    rt.run_ops(100_000);
    rt.take_messages()
        .into_iter()
        .filter_map(|m| match m {
            Message::Trace { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

fn wait(rt: &mut Runtime) -> Vec<String> {
    rt.advance_time(Duration::from_secs(6), false, 0.0);
    run(rt)
}

fn ask(rt: &mut Runtime, name: &str) -> bool {
    let q = ObjRef::new(form_handle(gid(QUEST)), "Quest");
    matches!(call(rt, q, name, vec![]), Value::Bool(true))
}

fn running(rt: &Runtime) -> bool {
    rt.quest(gid(QUEST)).expect("quest").running
}

fn held(rt: &mut Runtime) -> bool {
    rt.alias_ref(gid(QUEST), 0).is_some()
}

#[test]
fn a_stop_runs_the_shut_down_stage_while_the_aliases_hold() {
    let mut rt = started();
    rt.stop_quest(gid(QUEST));
    assert_eq!(run(&mut rt), ["shut"], "once, the Stop() in it included");
    assert!(held(&mut rt), "the fragment still waits");
    assert!(ask(&mut rt, "IsStopping") && !ask(&mut rt, "IsStopped"));
    assert!(!ask(&mut rt, "IsRunning") && !ask(&mut rt, "Start"));
    // Nor is it reset: the stage would run a second time.
    ask(&mut rt, "Reset");
    assert_eq!(rt.quest(gid(QUEST)).expect("quest").stages_done, [200]);
    assert!(
        rt.set_stage(gid(QUEST), 10),
        "it takes the run's stages still"
    );
    assert_eq!(wait(&mut rt), ["shut over"]);
    assert!(!running(&rt) && !held(&mut rt));
    assert!(ask(&mut rt, "IsStopped") && !ask(&mut rt, "IsStopping"));
    assert_eq!(rt.quest(gid(QUEST)).expect("quest").stages_done, [10, 200]);
    // Stopped already: nothing runs again.
    rt.stop_quest(gid(QUEST));
    assert!(run(&mut rt).is_empty());
    // Started again, it gets the stage the next time.
    assert!(rt.start_quest(gid(QUEST)));
    run(&mut rt);
    rt.stop_quest(gid(QUEST));
    assert_eq!(run(&mut rt), ["shut"]);
}

#[test]
fn a_shut_down_stage_set_by_a_script_runs_once() {
    let mut rt = started();
    assert!(rt.set_stage(gid(QUEST), 200));
    // A stop before the fragment has begun, as one right after `SetStage`.
    rt.stop_quest(gid(QUEST));
    assert!(held(&mut rt));
    assert_eq!(run(&mut rt), ["shut"]);
    assert!(held(&mut rt) && running(&rt));
    assert_eq!(wait(&mut rt), ["shut over"]);
    assert!(!running(&rt) && !held(&mut rt));
}

#[test]
fn a_save_while_a_quest_stops_still_stops_it_once() {
    // Before the fragment began, and while it waits.
    for begun in [false, true] {
        let mut rt = started();
        rt.stop_quest(gid(QUEST));
        if begun {
            run(&mut rt);
        }
        let saved = rt.snapshot();
        let mut loaded = booted();
        loaded.restore(&saved);
        assert!(ask(&mut loaded, "IsStopping"), "begun: {begun}");
        loaded.stop_quest(gid(QUEST));
        assert!(held(&mut loaded));
        wait(&mut loaded);
        assert!(!running(&loaded) && !held(&mut loaded));
    }
    // Loaded over a quest that was stopping: nothing of that stays.
    let fresh = started().snapshot();
    let mut rt = started();
    rt.stop_quest(gid(QUEST));
    rt.restore(&fresh);
    assert!(ask(&mut rt, "IsRunning") && !ask(&mut rt, "IsStopping"));
}

#[test]
fn the_updates_of_a_quest_and_its_aliases_end_with_it() {
    let mut rt = started();
    let other = ObjRef::new(form_handle(gid(0xD99)), "Quest");
    let quest = ObjRef::new(form_handle(gid(QUEST)), "Quest");
    let alias = ObjRef::new(alias_handle(0), "Alias");
    for obj in [other, quest] {
        call(&mut rt, obj.clone(), "RegisterForUpdate", vec![9.0.into()]);
        call(
            &mut rt,
            obj,
            "RegisterForSingleUpdateGameTime",
            vec![9.0.into()],
        );
    }
    call(&mut rt, alias, "RegisterForSingleUpdate", vec![9.0.into()]);
    assert_eq!(rt.snapshot().timers.len(), 5);
    rt.stop_quest(gid(QUEST));
    run(&mut rt);
    wait(&mut rt);
    let left = rt.snapshot().timers;
    assert_eq!(left.len(), 2, "another object keeps its own");
    assert!(left.iter().all(|t| t.handle == form_handle(gid(0xD99))));
}
