//! `Actor.SetRestrained` on an actor who is not the player: one walking in
//! the Bannered Mare stops where he is, through a save and load, and walks
//! on once let go.

use glam::Vec3;
use sky_game::audio::fake::FakeAudio;
use sky_game::session::Session;
use sky_loadorder::GlobalFormId;

use crate::common::Headless;
use crate::common::real::{self, Place};

fn feet(s: &Session<FakeAudio>, who: GlobalFormId) -> Option<Vec3> {
    let actors = s.ai()?.driver.ai.actors();
    actors.iter().find(|a| a.reference == who).map(|a| a.feet())
}

/// Someone on a walk, with its speed.
fn walker(s: &Session<FakeAudio>) -> Option<GlobalFormId> {
    let actors = s.ai()?.driver.ai.actors();
    actors
        .iter()
        .find(|a| a.speed() > 40.0)
        .map(|a| a.reference)
}

fn restrain(r: &mut Headless, who: GlobalFormId, on: bool) {
    let rt = r.session.runtime_mut().expect("scripts");
    rt.edit_controls(|c| {
        if on {
            c.restrained.insert(who);
        } else {
            c.restrained.remove(&who);
        }
    });
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_restrained_walker_stands_through_a_load_and_walks_on_when_let_go() {
    let Some(mut r) = real::start(Place::Cell("WhiterunBanneredMare"), |_| {}) else {
        return;
    };
    let mut who = None;
    r.until("someone walking", 180, |s, _| {
        who = walker(s);
        who.is_some()
    });
    let who = who.expect("a walker");
    restrain(&mut r, who, true);
    r.wait(2);
    let at = feet(&r.session, who).expect("there");
    r.wait(300);
    let now = feet(&r.session, who).expect("there");
    assert!(at.distance(now) < 1.0, "walked while restrained: {now}");

    r.quicksave();
    r.quickload();
    r.wait(10);
    let loaded = feet(&r.session, who).expect("there after the load");
    r.wait(300);
    let still = feet(&r.session, who).expect("there");
    assert!(
        loaded.distance(still) < 1.0,
        "walked after the load: {still}"
    );

    restrain(&mut r, who, false);
    r.until("walking on", 60, |s, _| {
        feet(s, who).is_some_and(|f| f.distance(still) > 30.0)
    });
}

/// The graphs of those within `radius` of the player that stagger.
fn staggering(s: &Session<FakeAudio>) -> usize {
    let Some(ai) = s.ai() else { return 0 };
    let actors = ai.driver.ai.actors().iter();
    actors
        .filter_map(|a| ai.driver.animator(a.reference))
        .filter(|g| {
            g.states()
                .iter()
                .any(|n| n.to_ascii_lowercase().contains("stagger"))
        })
        .count()
}

/// `ObjectReference.KnockAreaEffect`, as `HelgenHallCollapseScript` calls
/// it: the people about the source stagger.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_knock_around_the_player_staggers_the_people_of_an_inn() {
    let Some(mut r) = real::start(Place::Cell("WhiterunBanneredMare"), |_| {}) else {
        return;
    };
    r.wait(300);
    assert_eq!(staggering(&r.session), 0);
    let rt = r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.knock_area(me, 1.0, 4096.0);
    r.until("a stagger", 30, |s, _| staggering(s) > 0);
    eprintln!("{} stagger", staggering(&r.session));
    r.until("all over it", 30, |s, _| staggering(s) == 0);
}
