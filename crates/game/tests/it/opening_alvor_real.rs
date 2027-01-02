//! In Alvor's house, on the real data: the rest of `HadvarAlvorScene`, the
//! talk with Alvor and his errand to the Jarl, with a load while the scene
//! runs and one after the talk. It goes on from where the road test
//! (`opening_road_real.rs`) ends, outside the house.

use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

use crate::common::Headless;

/// `MQ102A`, and `MQ102`, the main quest's stage of it.
const QUEST: GlobalFormId = GlobalFormId(0x0002_BF9C);
const MAIN_QUEST: GlobalFormId = GlobalFormId(0x0004_E50D);
/// `HadvarRef`, `AlvorREF` and `RiverwoodAlvorsHouse`.
const HADVAR: GlobalFormId = GlobalFormId(0x0002_BFA2);
const ALVOR: GlobalFormId = GlobalFormId(0x0001_3482);
const HOUSE: GlobalFormId = GlobalFormId(0x0001_33C8);
/// The house's door in Riverwood.
const DOOR: &str = "00013420";

fn done(r: &Headless, quest: GlobalFormId, stage: u16) -> bool {
    let quest = r.session.runtime().and_then(|rt| rt.quest(quest));
    quest.is_some_and(|q| q.stages_done.contains(&stage))
}

fn inside(r: &Headless, who: GlobalFormId) -> bool {
    let rt = r.session.runtime().expect("scripts");
    rt.parent_cell(who) == Some(HOUSE)
}

/// Frames until `ready`, the boxes that stop the world answered.
fn until(r: &mut Headless, what: &str, ready: impl Fn(&Headless) -> bool) {
    for _ in 0..9000 {
        if ready(r) {
            return;
        }
        if r.session.ui_mut().is_some_and(|u| u.message_open()) {
            r.wait(30);
            r.tap(KeyCode::Enter);
        }
        r.wait(1);
    }
    let rt = r.session.runtime().expect("scripts");
    let stages = rt.quest(QUEST).map(|q| q.stages_done);
    panic!("never {what}: {stages:?}");
}

/// From outside the house, Hadvar having greeted Alvor (stage 40).
pub(crate) fn in_the_house(r: &mut Headless) {
    // Hadvar and Alvor go in; the player follows.
    until(r, "both inside", |r| inside(r, HADVAR) && inside(r, ALVOR));
    r.console(&format!("{DOOR}.activate"));
    until(r, "in the house", |r| done(r, QUEST, 45));
    r.quicksave();
    r.quickload();
    assert!(inside(r, HADVAR), "Hadvar not inside");
    assert!(inside(r, ALVOR), "Alvor not inside");
    // Alvor comes to the player with his question.
    r.until_talked_to(ALVOR);
    assert!(done(r, QUEST, 47), "not a friend");
    // The first answer each time, until he has asked for the Jarl's help.
    for _ in 0..12 {
        r.wait(120);
        if done(r, QUEST, 50) {
            break;
        }
        r.tap(KeyCode::Enter);
    }
    assert!(done(r, QUEST, 50) && done(r, MAIN_QUEST, 30), "no errand");
    for _ in 0..10 {
        if !r.session.menu_open() {
            break;
        }
        r.tap(KeyCode::Tab);
        r.wait(120);
    }
    assert!(!r.session.menu_open(), "still talking");
    r.quicksave();
    r.quickload();
    // The scene ends.
    until(r, "at the end of the scene", |r| done(r, QUEST, 52));
    assert!(inside(r, HADVAR), "Hadvar left");
}
