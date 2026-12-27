//! Shut-down stages over the game's quests (#516). Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-runtime --test it shut_down_real:: -- --ignored --nocapture`.

use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::story::StoryEvent;
use sky_runtime::{Runtime, form_handle};

use crate::stage_items_real::{MQ104, frames, game};

/// Random encounter triggers of Whiterun hold.
const WE_TRIGGERS: [u32; 10] = [
    0x0007_8BAB,
    0x0007_8BB1,
    0x0007_8BB7,
    0x0007_8BBD,
    0x0007_8C59,
    0x0007_8C63,
    0x0007_8E2E,
    0x0008_F4A2,
    0x0008_FB8B,
    0x0008_FBAF,
];
const WI_COURIER: GlobalFormId = GlobalFormId(0x0003_9F82);
const DG_INTIMIDATE: GlobalFormId = GlobalFormId(0x0004_7AE6);
const MG02_MONKS: GlobalFormId = GlobalFormId(0x000F_BFDD);
const WHITERUN: GlobalFormId = GlobalFormId(0x0001_8A56);
const UTHGERD: GlobalFormId = GlobalFormId(0x0009_1918);

fn running(rt: &Runtime, q: GlobalFormId) -> bool {
    rt.quest(q).is_some_and(|q| q.running)
}

/// Frames until `q` has stopped, with the game's time going by.
fn stopped(rt: &mut Runtime, q: GlobalFormId) -> bool {
    for _ in 0..40 {
        frames(rt);
        if !running(rt, q) {
            return true;
        }
    }
    false
}

/// Stage 200 takes the fort back into the war, which waits for the flag
/// that only `CWResetGarrison1`'s shut-down stage clears.
#[test]
#[ignore]
fn mq104_stage_200_is_not_left_waiting_for_the_garrison_reset() {
    let Some((mut rt, _)) = game() else {
        return;
    };
    assert!(rt.set_stage(MQ104, 200));
    assert!(stopped(&mut rt, MQ104), "its fragment ends with Stop()");
}

#[test]
#[ignore]
fn quests_stopped_by_a_script_run_their_shut_down_stage() {
    let Some((mut rt, log)) = game() else {
        return;
    };
    for (q, stage) in [(WI_COURIER, 200), (DG_INTIMIDATE, 250), (MG02_MONKS, 200)] {
        if !rt.start_quest(q) {
            assert!(rt.start_quest_with_event(q, &event(q)), "{q:?}");
        }
        frames(&mut rt);
        assert!(running(&rt, q), "{q:?}");
        let before = log.entries().len();
        rt.stop_quest(q);
        assert!(stopped(&mut rt, q), "{q:?}");
        let done = rt.quest(q).expect("quest").stages_done;
        eprintln!("{q:?}: done {done:?}");
        for e in &log.entries()[before..] {
            eprintln!("  {e:?}");
        }
        assert!(done.contains(&stage), "{q:?}");
    }
}

/// What the story manager would send: the courier's change of location
/// (to Whiterun), or the brawl with Uthgerd.
fn event(quest: GlobalFormId) -> StoryEvent {
    if quest == WI_COURIER {
        let mut e = StoryEvent::new(*b"CLOC");
        e.locations = [None, Some(WHITERUN)];
        e
    } else {
        let mut e = StoryEvent::new(*b"SCPT");
        e.refs = [Some(UTHGERD), None];
        e
    }
}

fn method(rt: &mut Runtime, form: GlobalFormId, class: &str, name: &str) -> Value {
    let obj = ObjRef::new(form_handle(form), class);
    let id = rt.vm_mut().call_method(obj, name, vec![]);
    frames(rt);
    rt.vm_mut().take_result(id).unwrap_or(Value::None)
}

fn running_quests(rt: &mut Runtime) -> Vec<GlobalFormId> {
    let quests = rt.snapshot().quests;
    quests.iter().filter(|q| q.1.running).map(|q| q.0).collect()
}

/// A random encounter's trigger is armed again by its quest's shut-down
/// stage.
#[test]
#[ignore]
fn a_random_encounter_trigger_works_a_second_time() {
    let Some((mut rt, log)) = game() else {
        return;
    };
    for trigger in WE_TRIGGERS.map(|id| GlobalFormId(u64::from(id))) {
        rt.reference_loaded(trigger);
        frames(&mut rt);
        let before = running_quests(&mut rt);
        method(&mut rt, trigger, "WETriggerScript", "StartEncounter");
        let new: Vec<_> = running_quests(&mut rt)
            .into_iter()
            .filter(|q| !before.contains(q))
            .collect();
        let Some(&quest) = new.first() else {
            continue;
        };
        eprintln!("{trigger:?} started {quest:?}");
        method(&mut rt, quest, "Quest", "Stop");
        assert!(stopped(&mut rt, quest), "{quest:?}");
        let state = method(&mut rt, trigger, "WETriggerScript", "GetState");
        assert!(
            matches!(&state, Value::String(s) if s.is_empty()),
            "{state:?}"
        );
        method(&mut rt, trigger, "WETriggerScript", "StartEncounter");
        let again = running_quests(&mut rt)
            .into_iter()
            .any(|q| !before.contains(&q));
        assert!(again, "the trigger starts another");
        return;
    }
    panic!("no trigger started a quest: {}", log.text());
}
