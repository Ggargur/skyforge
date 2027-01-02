//! The road from Helgen's cave to Riverwood with Hadvar (`MQ102A`), on the
//! real data: out of the cave, down the road by the Guardian Stones, into the
//! village and up to Alvor, with no stage set, and into his house
//! (`opening_alvor_real.rs`). It goes on from where the
//! keep test (`opening_keep_real.rs`) comes out, in a game whose lines last
//! as long as their voice files, with a load on the way.

use sky_game::audio::fake::FakeAudio;
use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{self, Place};
use crate::opening_alvor_real;
use crate::opening_unbroken_real::{Follower, position, save_as};

/// `MQ102A`.
const QUEST: GlobalFormId = GlobalFormId(0x0002_BF9C);
/// `HadvarRef`.
const HADVAR: GlobalFormId = GlobalFormId(0x0002_BFA2);

fn set(r: &Headless, stage: u16) -> bool {
    let quest = r.session.runtime().and_then(|rt| rt.quest(QUEST));
    quest.is_some_and(|q| q.stages_done.contains(&stage))
}

fn apart(r: &Headless) -> f32 {
    let me = r.session.runtime().expect("scripts").player();
    position(r, me).distance(position(r, HADVAR))
}

/// Out in the wild the game asks about Survival Mode, in a box that stops
/// the world: it is answered.
fn answer(r: &mut Headless) {
    if r.session.ui_mut().is_some_and(|u| u.message_open()) {
        r.wait(30);
        r.tap(KeyCode::Enter);
        r.wait(30);
    }
}

fn follow(r: &mut Headless, follower: &mut Follower) {
    answer(r);
    follower.frame(r);
}

/// Follows him until `stage` of `MQ102A` is set.
fn follow_to(r: &mut Headless, follower: &mut Follower, stage: u16) {
    let mut frames = 0;
    while !set(r, stage) {
        let me = r.session.runtime().expect("scripts").player();
        assert!(
            frames < 8000,
            "no {stage}: him {} me {}",
            position(r, HADVAR),
            position(r, me)
        );
        follow(r, follower);
        frames += 1;
    }
}

/// From a game standing outside the cave's mouth.
pub(crate) fn to_riverwood(out: &mut Headless) {
    save_as(out, "road");
    let start = Place::Grid("Tamriel", (0, 0));
    let timed = |c: &mut sky_game::session::SessionConfig<FakeAudio>| {
        c.ui.on = true;
        c.audio = Some(Box::new(FakeAudio::timed));
    };
    let Some(mut r) = real::start(start, timed) else {
        return;
    };
    std::fs::copy(out.dir.path().join("road"), r.save_path()).expect("copied");
    r.quickload();
    let mut follower = Follower::turning(0.0);
    follower.guide = Some(HADVAR);
    // On the road he leads at his escort's pace.
    follow_to(&mut r, &mut follower, 30);
    // The player stays behind for a minute: he stops and waits for him
    // ("Distance to Wait for Player", 600).
    for _ in 0..200 {
        follow(&mut r, &mut follower);
    }
    follower.stop(&mut r);
    follower.stand(&mut r, 900);
    let waits = apart(&r);
    let me = r.session.runtime().expect("scripts").player();
    let package = r.session.ai().and_then(|ai| ai.driver.ai.actor(HADVAR));
    assert!(
        waits < 1200.0,
        "he went on: {waits}: him {} me {} in {:?}",
        position(&r, HADVAR),
        position(&r, me),
        package.and_then(|a| a.package()).map(|p| &p.edid)
    );
    // By the standing stones, with a load: the walk goes on.
    follow_to(&mut r, &mut follower, 22);
    answer(&mut r);
    follower.stop(&mut r);
    save_as(&mut r, "stones");
    let was = position(&r, HADVAR);
    follower.stand(&mut r, 150);
    std::fs::copy(r.dir.path().join("stones"), r.save_path()).expect("copied");
    r.quickload();
    let put = position(&r, HADVAR);
    assert!(put.distance(was) < 300.0, "{was} {put}");
    follower.moved();
    // Into the village, and Alvor's house.
    follow_to(&mut r, &mut follower, 35);
    let at = position(&r, HADVAR);
    assert!(at.truncate().x > 12_000.0, "not at Riverwood: {at}");
    follow_to(&mut r, &mut follower, 40);
    let quest = r.session.runtime().and_then(|rt| rt.quest(QUEST));
    let stages = quest.expect("MQ102A").stages_done;
    for stage in [20, 22, 30, 35, 40] {
        assert!(stages.contains(&stage), "no {stage}: {stages:?}");
    }
    opening_alvor_real::in_the_house(&mut r);
}
