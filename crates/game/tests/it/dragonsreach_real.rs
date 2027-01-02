//! The errand at Dragonsreach (issue #288): Irileth comes with her sword
//! out, and the talk with her and with the Jarl takes `MQ102` to 110.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it dragonsreach_real:: -- --ignored --nocapture
//! ```

use glam::Vec3;
use sky_game::travel::SpaceKey;
use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{Place, start};

const MQ102: GlobalFormId = GlobalFormId(0x0004_E50D);
const DRAGONSREACH: GlobalFormId = GlobalFormId(0x0001_65A3);
const IRILETH: GlobalFormId = GlobalFormId(0x0001_A67F);
const JARL: GlobalFormId = GlobalFormId(0x0001_A677);
const HELLO: GlobalFormId = GlobalFormId(0x000D_39B2);
const A2: GlobalFormId = GlobalFormId(0x000D_398C);
const B2: GlobalFormId = GlobalFormId(0x000D_398A);
/// The Jarl's first line to one who told her of Riverwood and no more.
const JARL_RIVERWOOD: GlobalFormId = GlobalFormId(0x000D_50E9);

fn done(r: &Headless, stage: u16) -> bool {
    let quest = r.session.runtime().and_then(|rt| rt.quest(MQ102));
    quest.is_some_and(|q| q.stages_done.contains(&stage))
}

/// Irileth's weapon is in her hand.
fn sword_out(r: &Headless) -> bool {
    let ai = r.session.ai().expect("ai");
    ai.driver.combat.fighter(IRILETH).is_some_and(|f| f.drawn)
}

/// Steps until `stage` is done, answering each talk's first topic and each
/// message box.
fn answer_until(r: &mut Headless, stage: u16) {
    for _ in 0..900 {
        if done(r, stage) {
            return;
        }
        r.wait(30);
        if r.session.menu_open() {
            r.tap(KeyCode::Enter);
        }
    }
    panic!("no stage {stage}");
}

/// Chooses `topic` of the talk with Irileth, her line skipped.
fn choose(r: &mut Headless, topic: GlobalFormId) {
    r.wait(30);
    r.tap(KeyCode::Enter);
    r.wait(119);
    let rt = r.session.runtime_mut().expect("runtime");
    let topics = rt.dialogue_topics(IRILETH);
    let i = topics.iter().position(|t| t.topic == topic);
    for _ in 0..i.expect("the topic") {
        r.tap(KeyCode::ArrowDown);
        r.wait(9);
    }
    r.tap(KeyCode::Enter);
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn irileth_and_the_jarl_hear_of_riverwood() {
    let inn = Place::Cell("WhiterunBanneredMare");
    let Some(mut r) = start(inn, |c| c.ui.on = true) else {
        return;
    };
    // `MQ101`, which `MQ102B` ends, must not begin the opening as it starts.
    r.console("set MQQuickstart to 9");
    r.console("setstage MQ102B 50");
    r.console("coc WhiterunDragonsreach");
    r.until("Dragonsreach", 180, |s, _| {
        s.space() == SpaceKey::Interior(DRAGONSREACH) && s.stands()
    });
    r.until("its people", 120, |s, _| {
        s.ai().is_some_and(|ai| ai.pending() == 0)
    });
    r.wait(300);
    if r.session.menu_open() {
        r.tap(KeyCode::Enter);
        r.wait(30);
    }
    assert!(done(&r, 75), "the scene did not start");
    r.walk_to(Vec3::new(-420.0, 1100.0, 0.0), 60.0);
    r.until("Irileth's sword out", 60, |s, _| {
        let ai = s.ai().expect("ai");
        ai.driver.combat.fighter(IRILETH).is_some_and(|f| f.drawn)
    });
    // Loaded as she comes: she draws again and comes.
    r.quicksave();
    r.wait(30);
    r.quickload();
    r.until_talked_to(IRILETH);
    assert!(sword_out(&r), "no sword");
    let said = |r: &Headless, info| r.session.runtime().expect("runtime").dialogue_said(info);
    assert!(said(&r, HELLO), "a passer-by's hello, not the quest's");
    // The talk left: she has had her say, and hears the player again.
    r.wait(60);
    r.tap(KeyCode::Tab);
    for _ in 0..20 {
        r.wait(60);
        if !r.session.menu_open() {
            break;
        }
        r.tap(KeyCode::Enter);
    }
    assert!(!r.session.menu_open(), "still talking");
    assert!(r.session.talk_to(IRILETH), "no second talk");
    choose(&mut r, A2);
    choose(&mut r, B2);
    answer_until(&mut r, 82);
    assert!(done(&r, 85) && !done(&r, 90));
    // From her errand the scene comes to the Jarl's turn: her sword goes
    // away, and he speaks once the player stands before the throne.
    let phase = GlobalFormId(0x000D_39C2);
    for _ in 0..1800 {
        r.wait(30);
        if r.session.menu_open() {
            r.tap(KeyCode::Enter);
        } else if r.session.runtime().expect("runtime").scene_phase(phase) == Some(8) {
            break;
        }
    }
    r.until("the sword away", 60, |s, _| {
        let ai = s.ai().expect("ai");
        ai.driver.combat.fighter(IRILETH).is_some_and(|f| !f.drawn)
    });
    r.walk_to(Vec3::new(-383.0, 2650.0, 0.0), 60.0);
    r.until_talked_to(JARL);
    assert!(said(&r, JARL_RIVERWOOD));
    answer_until(&mut r, 110);
}
