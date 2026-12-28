//! Leaving an arrest without an answer has its consequence: the walk-away
//! topic of the guard's line (`DGCrimeResistArrest`) is said, its fragment
//! has the player resist, and the guard attacks. Needs a GPU and
//! SKYRIM_DATA.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it walk_away_real:: -- --ignored --nocapture
//! ```

use sky_game::audio::fake::FakeAudio;
use sky_game::session::SessionConfig;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{Place, start};

/// `CommanderCaiusRef`, the captain of Whiterun's guard.
const CAIUS: GlobalFormId = GlobalFormId(0x0003_8258);

/// The menus, and lines that last as long as their files: an untimed one
/// ends only at the 60 s give-up.
fn talking(c: &mut SessionConfig<FakeAudio>) {
    c.ui.on = true;
    c.audio = Some(Box::new(FakeAudio::timed));
}

/// Until the player is at rest. Where Dragonsreach puts him he slides
/// down a step for some 700 frames.
fn at_rest(r: &mut Headless) {
    for _ in 0..100 {
        let was = r.feet();
        r.wait(30);
        if r.feet().distance(was) < 0.05 {
            return;
        }
    }
    panic!("still sliding at {}", r.feet());
}

/// Wanted in Dragonsreach, until a guard comes and its menu is up. The
/// guard is Caius, put some 400 units behind the player: his own way there
/// from the guard house is some 30 000 frames.
fn arrested(bounty: i32) -> Option<(Headless, GlobalFormId, GlobalFormId)> {
    let cell = Place::Cell("WhiterunDragonsreach");
    let mut r = start(cell, talking)?;
    at_rest(&mut r);
    let rt = r.session.runtime_mut().expect("runtime");
    let object = |id| ObjRef::new(sky_runtime::form_handle(id), "ObjectReference");
    let at = Value::Object(object(rt.player()));
    let off = [324.0, -235.0, 0.0].map(Value::Float);
    let args = [at].into_iter().chain(off).collect();
    rt.vm_mut().call_method(object(CAIUS), "MoveTo", args);
    let faction = rt.find_faction("CrimeFactionWhiterun").expect("faction");
    assert!(rt.mod_crime_gold(faction, bounty, true));
    r.until("the arrest", 120, |s, _| s.menu_open());
    let guard = r.session.runtime().and_then(|r| r.arresting());
    assert_eq!(guard, Some(CAIUS), "the guard who asks");
    Some((r, CAIUS, faction))
}

fn resisting(r: &Headless, faction: GlobalFormId) -> bool {
    let rt = r.session.runtime().expect("runtime");
    rt.resists_arrest(faction)
}

/// The guard's walk-away line is said to its end, then it fights.
fn resisted(r: &mut Headless, guard: GlobalFormId, faction: GlobalFormId) {
    r.until("resisting", 120, |s, _| {
        s.runtime().is_some_and(|rt| rt.resists_arrest(faction))
    });
    r.until("the menu closed", 1800, |s, _| !s.menu_open());
    r.until("the guard attacks", 1800, |s, _| {
        let rt = s.runtime().expect("runtime");
        rt.combat_target(guard) == Some(rt.player())
    });
}

/// The topics are listed.
fn listed(r: &mut Headless) {
    r.until("the list", 1800, |s, _| {
        s.ui_mut()
            .and_then(|u| u.dialogue())
            .is_some_and(|m| m.topic_count() > 0)
    });
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn tab_at_the_choices_of_an_arrest_resists_it() {
    let Some((mut r, guard, faction)) = arrested(40) else {
        return;
    };
    listed(&mut r);
    assert!(!resisting(&r, faction));
    r.tap(KeyCode::Tab);
    resisted(&mut r, guard, faction);
    // The refusal is in the save, and holds after a load.
    r.quicksave();
    r.wait(30);
    r.quickload();
    r.wait(30);
    assert!(resisting(&r, faction));
    r.until("the guard attacks again", 1800, |s, _| {
        let rt = s.runtime().expect("runtime");
        rt.combat_target(guard) == Some(rt.player())
    });
}

/// The player cannot walk, save or load under the menu: backing out is
/// the one way to leave.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn tab_under_the_guards_greeting_resists_it() {
    let Some((mut r, guard, faction)) = arrested(1000) else {
        return;
    };
    r.wait(5);
    let at = r.session.camera().position;
    r.hold(KeyCode::KeyS, 30);
    assert!(r.session.camera().position.distance(at) < 1.0, "held");
    r.tap(KeyCode::Tab);
    resisted(&mut r, guard, faction);
}

/// Paying is an answer: nothing is resisted.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn paying_the_bounty_is_not_resisting() {
    let Some((mut r, _, faction)) = arrested(40) else {
        return;
    };
    let rt = r.session.runtime_mut().expect("runtime");
    let me = rt.player();
    rt.add_item(me, GlobalFormId::new(0, 0xF), 100);
    listed(&mut r);
    assert!(r.session.choose_topic(0));
    r.until("the menu closed", 1800, |s, _| !s.menu_open());
    r.wait(120);
    let rt = r.session.runtime().expect("runtime");
    assert!(!rt.resists_arrest(faction));
    assert_eq!(rt.crime_gold(faction).total(), 0, "paid");
}

/// Delphine's answer goes on to a second line without a choice, and only
/// the first names a walk-away topic: Tab during it is taken for an answer.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn tab_during_the_first_of_two_lines_says_its_walk_away() {
    let inn = Place::Cell("RiverwoodSleepingGiantInn");
    let Some(mut r) = start(inn, talking) else {
        return;
    };
    let (quest, delphine) = (GlobalFormId(0x0003_2926), GlobalFormId(0x0001_3485));
    let rt = r.session.runtime_mut().expect("runtime");
    rt.start_quest(quest);
    assert!(rt.set_stage(quest, 35));
    r.until("the menu", 60, |s, _| s.talk_to(delphine));
    // Down to "Why are you looking for a Dragonborn?".
    for topic in [0, 0, 0, 0, 2] {
        listed(&mut r);
        assert!(r.session.choose_topic(topic));
        r.wait(5);
    }
    r.tap(KeyCode::Tab);
    r.until("the menu closed", 1800, |s, _| !s.menu_open());
    r.wait(30);
    let rt = r.session.runtime().expect("runtime");
    let stages = &rt.quest(quest).expect("quest").stages_done;
    assert!(stages.contains(&40), "{stages:?}");
}
