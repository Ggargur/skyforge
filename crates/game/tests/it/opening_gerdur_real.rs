//! The road from Helgen's cave to Riverwood with Ralof (`MQ102B`), on the
//! real data: out of the cave, down the road, to Gerdur, her greeting and
//! the errand to the Jarl, and on to her house, with no stage set and a load
//! on the way and one after the talk. It goes on from where the keep test
//! (`opening_keep_real.rs`) comes out, in a game whose lines last as long as
//! their voice files.

use sky_game::audio::fake::FakeAudio;
use sky_game::session::SessionConfig;
use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{self, Place};
use crate::opening_unbroken_real::{Follower, position, save_as};

/// `MQ102B`, and `MQ102`, the main quest's stage of it.
const QUEST: GlobalFormId = GlobalFormId(0x0002_610A);
const MAIN_QUEST: GlobalFormId = GlobalFormId(0x0004_E50D);
/// `RalofRef`, `GerdurREF` and `RiverwoodGerdursHouse`.
const RALOF: GlobalFormId = GlobalFormId(0x0002_BF9E);
const GERDUR: GlobalFormId = GlobalFormId(0x0001_3489);
const HOUSE: GlobalFormId = GlobalFormId(0x0001_33C7);
/// The house's door in Riverwood.
const DOOR: &str = "00013423";
/// Two wolves of the hills that come after the player as far as Riverwood.
const WOLVES: [GlobalFormId; 2] = [GlobalFormId(0x0009_B0DB), GlobalFormId(0x0009_B0DC)];

fn done(r: &Headless, quest: GlobalFormId, stage: u16) -> bool {
    let quest = r.session.runtime().and_then(|rt| rt.quest(quest));
    quest.is_some_and(|q| q.stages_done.contains(&stage))
}

fn inside(r: &Headless, who: GlobalFormId) -> bool {
    let rt = r.session.runtime().expect("scripts");
    rt.parent_cell(who) == Some(HOUSE)
}

/// A frame after him. The game's boxes (Survival Mode) are answered. A wolf
/// at the player's heels holds Gerdur's greeting off until it is dead
/// (`docs/ai.md`): the player's fight is not what this plays, so it dies by
/// the console.
fn follow(r: &mut Headless, follower: &mut Follower) {
    if r.session.ui_mut().is_some_and(|u| u.message_open()) {
        r.wait(30);
        r.tap(KeyCode::Enter);
        r.wait(30);
    }
    let me = r.session.runtime().expect("scripts").player();
    for wolf in WOLVES {
        let rt = r.session.runtime().expect("scripts");
        let after_him = !rt.is_dead(wolf) && rt.combat_target(wolf) == Some(me);
        if after_him && position(r, wolf).distance(position(r, me)) < 500.0 {
            r.console(&format!("{:08x}.kill", wolf.0));
        }
    }
    follower.frame(r);
}

/// Follows him until `ready`.
fn follow_until(
    r: &mut Headless,
    follower: &mut Follower,
    what: &str,
    ready: impl Fn(&Headless) -> bool,
) {
    for _ in 0..12_000 {
        if ready(r) {
            return;
        }
        follow(r, follower);
    }
    let me = r.session.runtime().expect("scripts").player();
    let quest = r.session.runtime().and_then(|rt| rt.quest(QUEST));
    panic!(
        "never {what}: him {} me {} stages {:?}",
        position(r, RALOF),
        position(r, me),
        quest.map(|q| q.stages_done)
    );
}

/// From a game standing outside the cave's mouth.
pub(crate) fn to_gerdur(out: &mut Headless) {
    save_as(out, "road");
    let timed = |c: &mut SessionConfig<FakeAudio>| {
        c.ui.on = true;
        c.audio = Some(Box::new(FakeAudio::timed));
    };
    let Some(mut r) = real::start(Place::Grid("Tamriel", (0, 0)), timed) else {
        return;
    };
    std::fs::copy(out.dir.path().join("road"), r.save_path()).expect("copied");
    r.quickload();
    let mut follower = Follower::turning(0.0);
    follower.guide = Some(RALOF);
    // By the standing stones, with a load: the walk goes on.
    follow_until(&mut r, &mut follower, "at the stones", |r| {
        done(r, QUEST, 22)
    });
    follower.stop(&mut r);
    save_as(&mut r, "stones");
    let was = position(&r, RALOF);
    follower.stand(&mut r, 150);
    std::fs::copy(r.dir.path().join("stones"), r.save_path()).expect("copied");
    r.quickload();
    let put = position(&r, RALOF);
    assert!(put.distance(was) < 300.0, "{was} {put}");
    follower.moved();
    // Into the village, to Gerdur at the clearing, who comes to talk.
    follow_until(&mut r, &mut follower, "greeted by Gerdur", |r| {
        let rt = r.session.runtime();
        rt.and_then(|rt| rt.dialogue_with()) == Some(GERDUR)
    });
    follower.stop(&mut r);
    // The first answer each time, until she has sent the player on.
    for _ in 0..12 {
        r.wait(120);
        if done(&r, QUEST, 50) {
            break;
        }
        r.tap(KeyCode::Enter);
    }
    for stage in [10, 20, 30, 35, 40, 42, 47, 50] {
        assert!(done(&r, QUEST, stage), "no {stage}");
    }
    assert!(done(&r, MAIN_QUEST, 30), "no errand to the Jarl");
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
    follower.moved();
    // The scene ends, and Ralof goes home.
    follow_until(&mut r, &mut follower, "the scene over", |r| {
        done(r, QUEST, 52)
    });
    // He walks there at a sandbox's pace; the player does not get in his
    // way.
    follower.stop(&mut r);
    for _ in 0..9000 {
        if inside(&r, RALOF) {
            break;
        }
        r.wait(1);
    }
    assert!(inside(&r, RALOF), "not home: {}", position(&r, RALOF));
    r.console(&format!("{DOOR}.activate"));
    let me = r.session.runtime().expect("scripts").player();
    r.until("in the house", 60, |s, _| {
        s.runtime().and_then(|rt| rt.parent_cell(me)) == Some(HOUSE)
    });
    assert!(inside(&r, RALOF), "Ralof not at home");
}
