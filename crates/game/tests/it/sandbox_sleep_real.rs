//! A sandbox's night in the game (CK wiki "Sandbox (Procedure)"): Fralia
//! Gray-Mane, at home on a sandbox "in cell" that lets her sleep.

use sky_ai::Activity;
use sky_ai::furniture::{MarkerUse, Seat};
use sky_loadorder::GlobalFormId;

use crate::common::Headless;
use crate::common::real::{Place, start};

const FRALIA: GlobalFormId = GlobalFormId(0x1_A684);

fn activity(s: &Headless) -> (Option<Activity>, Option<Seat>) {
    let actor = s.session.ai().and_then(|ai| ai.driver.ai.actor(FRALIA));
    (
        actor.and_then(|a| a.activity()),
        actor.and_then(|a| a.using()),
    )
}

fn run(r: &mut Headless, seconds: usize) {
    for _ in 0..seconds * 60 {
        r.step(&Default::default());
    }
}

/// Runs until Fralia lies in a bed, and gives it.
fn until_abed(r: &mut Headless) -> Option<Seat> {
    r.until("Fralia in bed", 180, |s, _| {
        let actor = s.ai().and_then(|ai| ai.driver.ai.actor(FRALIA));
        actor.is_some_and(|a| a.activity() == Some(Activity::Using(MarkerUse::Sleep)))
    });
    activity(r).1
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_sandbox_sleeps_at_night_through_a_talk_and_a_save_and_gets_up() {
    let Some(mut r) = start(Place::Cell("WhiterunHouseGrayMane"), |c| {
        // The clock all but stands: the night lasts as long as the test.
        c.clock = sky_game::sky::SkyClock::new(1.5, 1.0);
    }) else {
        return;
    };
    let bed = until_abed(&mut r);
    assert!(bed.is_some(), "a bed");
    run(&mut r, 90);
    assert_eq!(activity(&r).1, bed, "longer than a timed use");

    // Spoken to, she stays where she is.
    r.session
        .ai_mut()
        .expect("ai")
        .driver
        .ai
        .talk(FRALIA, Some(0.0));
    run(&mut r, 5);
    assert_eq!(activity(&r).1, bed);
    r.session.ai_mut().expect("ai").driver.ai.talk(FRALIA, None);
    run(&mut r, 5);
    assert_eq!(activity(&r).1, bed);

    let (_, saved) = activity(&r);
    r.quicksave();
    r.quickload();
    run(&mut r, 2);
    assert_eq!(activity(&r).1, saved, "the load woke nobody");

    // Past 11:00, the latest a night ends: out of bed, or out of the
    // house on her morning's business.
    r.session.rest(false, 10).expect("waits");
    r.until("the wait", 120, |s, _| {
        s.ai().is_some_and(|ai| {
            let her = ai.driver.ai.actor(FRALIA);
            her.is_none_or(|a| a.using().is_none_or(|seat| Some(seat) != bed))
        })
    });
}
