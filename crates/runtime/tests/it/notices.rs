//! What the player is told of quests, and which quest is followed.

use crate::common;

use common::*;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::{Message, ObjectiveChange, QuestNotice, Runtime, form_handle};

fn notices(rt: &mut Runtime) -> Vec<QuestNotice> {
    rt.take_messages()
        .into_iter()
        .filter_map(|m| match m {
            Message::Quest(n) => Some(n),
            _ => None,
        })
        .collect()
}

/// The start quest, running, with nothing announced or followed.
fn booted() -> Runtime {
    let (mut rt, _) = runtime();
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    // Its start-up stage shows the objective: a new run has not.
    native(&mut rt, "Reset", Vec::new());
    rt.set_quest_active(gid(START_QUEST), false);
    notices(&mut rt);
    rt
}

fn native(rt: &mut Runtime, name: &str, args: Vec<Value>) {
    let quest = ObjRef::new(form_handle(gid(START_QUEST)), "Quest");
    call(rt, quest, name, args);
}

fn objective(rt: &mut Runtime, name: &str, on: bool) {
    native(rt, name, vec![Value::Int(10), on.into()]);
}

fn about(change: ObjectiveChange) -> QuestNotice {
    QuestNotice::Objective {
        quest: gid(START_QUEST),
        index: 10,
        change,
    }
}

fn followed(rt: &Runtime) -> bool {
    rt.quest(gid(START_QUEST)).expect("quest").active
}

#[test]
fn the_first_objective_starts_the_quest_and_the_end_is_told_once() {
    let mut rt = booted();
    let q = gid(START_QUEST);
    // Never displayed: nothing to say of it.
    objective(&mut rt, "SetObjectiveCompleted", true);
    objective(&mut rt, "SetObjectiveCompleted", false);
    assert_eq!(notices(&mut rt), []);
    assert!(!followed(&rt));

    // Nor does one the record lacks start the quest.
    native(&mut rt, "SetObjectiveDisplayed", vec![Value::Int(99)]);
    assert_eq!(notices(&mut rt), []);

    objective(&mut rt, "SetObjectiveDisplayed", true);
    assert_eq!(
        notices(&mut rt),
        [QuestNotice::Started(q), about(ObjectiveChange::Displayed)]
    );
    assert!(followed(&rt), "the first quest is followed");

    // Hidden and shown again: the quest does not start twice, and one the
    // player let go stays let go.
    rt.set_quest_active(q, false);
    objective(&mut rt, "SetObjectiveDisplayed", false);
    objective(&mut rt, "SetObjectiveDisplayed", true);
    assert_eq!(notices(&mut rt), [about(ObjectiveChange::Displayed)]);
    assert!(!followed(&rt));
    objective(&mut rt, "SetObjectiveDisplayed", true);
    assert_eq!(notices(&mut rt), [], "already displayed");
    native(
        &mut rt,
        "SetObjectiveDisplayed",
        vec![Value::Int(10), true.into(), true.into()],
    );
    assert_eq!(notices(&mut rt), [about(ObjectiveChange::Displayed)]);

    objective(&mut rt, "SetObjectiveCompleted", true);
    objective(&mut rt, "SetObjectiveCompleted", true);
    assert_eq!(notices(&mut rt), [about(ObjectiveChange::Completed)]);
    // Failed after it was completed: said nowhere.
    native(&mut rt, "FailAllObjectives", Vec::new());
    assert_eq!(notices(&mut rt), []);

    native(&mut rt, "CompleteQuest", Vec::new());
    native(&mut rt, "CompleteQuest", Vec::new());
    assert_eq!(notices(&mut rt), [QuestNotice::Completed(q)]);
}

#[test]
fn a_failed_objective_is_told_and_a_stage_completes_the_quest() {
    let mut rt = booted();
    let q = gid(START_QUEST);
    // A quest nothing was displayed of ends in silence.
    assert!(rt.set_stage(q, 10));
    rt.run_ops(1_000_000);
    assert_eq!(notices(&mut rt), []);

    let mut rt = booted();
    objective(&mut rt, "SetObjectiveDisplayed", true);
    notices(&mut rt);
    objective(&mut rt, "SetObjectiveFailed", true);
    assert_eq!(notices(&mut rt), [about(ObjectiveChange::Failed)]);
    // Complete before the stage's work has run: a caller's next quest
    // finds this one over (`MQ102` after `MQ101`).
    assert!(rt.set_stage(q, 10));
    assert!(rt.quest(q).expect("quest").completed);
    assert_eq!(notices(&mut rt), [QuestNotice::Completed(q)]);
    rt.run_ops(1_000_000);
    assert!(!notices(&mut rt).contains(&QuestNotice::Completed(q)));
}

#[test]
fn a_load_keeps_what_was_shown_and_says_nothing_again() {
    let mut rt = booted();
    objective(&mut rt, "SetObjectiveDisplayed", true);
    objective(&mut rt, "SetObjectiveDisplayed", false);
    let saved = rt.snapshot();
    objective(&mut rt, "SetObjectiveDisplayed", true);
    // Still queued as the game is left.
    rt.restore(&saved);
    assert_eq!(notices(&mut rt), []);
    objective(&mut rt, "SetObjectiveDisplayed", true);
    assert_eq!(notices(&mut rt), [about(ObjectiveChange::Displayed)]);
}
