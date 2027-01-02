//! A package that force-greets is over when its greeting is, and not
//! before.

use std::sync::Arc;

use glam::Vec3;
use sky_ai::package::PackageLocation;
use sky_ai::{
    Activity, Ai, AiConfig, AiEvent, Greet, GreetTopic, GreetWay, Location, Package, ProcedureKind,
};

use crate::actors::{BAR, chair_ai, floor_nav, gid, spec, tick_noon, travel_to};

fn greeting() -> (Ai, sky_ai::ActorSpec) {
    let ai = Ai::new(AiConfig::default());
    let mut s = spec(Vec3::new(200.0, 200.0, 0.0));
    let mut package: Package = travel_to(BAR).remove(0);
    package.procedure = ProcedureKind::Travel;
    package.greet = Some(Arc::new(Greet {
        topic: GreetTopic::Topic(gid(0x999)),
        ways: vec![GreetWay {
            trigger: PackageLocation {
                place: Location::NearReference(gid(BAR)),
                radius: 500.0,
            },
            distance: Some(200.0),
            detect: false,
            conditions: Vec::new(),
        }],
    }));
    s.packages = vec![package];
    (ai, s)
}

fn ends(events: &[AiEvent]) -> usize {
    events
        .iter()
        .filter(|e| matches!(e, AiEvent::End { .. }))
        .count()
}

#[test]
fn a_greeting_package_ends_when_the_greeting_is_done_not_when_it_reaches_its_wait_place() {
    let nav = floor_nav();
    let wait = Vec3::new(1200.0, 200.0, 0.0);
    let (mut ai, s) = greeting();
    ai.add(s);
    let actor = gid(0x50);
    let events = tick_noon(&mut ai, &nav, wait, 60 * 30);
    assert!(
        ai.actors()[0].feet().distance(wait) < 80.0,
        "at its wait place"
    );
    assert_eq!(ends(&events), 0, "{events:?}");
    assert!(ai.greet_pending(actor).is_some());

    ai.greeted(actor);
    assert!(ai.greet_pending(actor).is_none());
    let events = tick_noon(&mut ai, &nav, wait, 60 * 3);
    assert_eq!(ends(&events), 1, "{events:?}");

    // A save keeps it: the greeting does not come again.
    let (mut loaded, mut s) = greeting();
    s.feet = ai.actors()[0].feet();
    loaded.restore(ai.memories());
    loaded.add(s);
    let events = tick_noon(&mut loaded, &nav, wait, 60 * 3);
    assert_eq!(ends(&events), 0, "{events:?}");
    assert!(loaded.greet_pending(actor).is_none());
}

/// What the scene that gave the package waits for.
#[test]
fn a_scene_package_that_greets_has_not_arrived_before_its_greeting() {
    let nav = floor_nav();
    let wait = Vec3::new(1200.0, 200.0, 0.0);
    let (mut ai, mut s) = greeting();
    let package = s.packages.remove(0);
    ai.add(s);
    let actor = gid(0x50);
    assert!(ai.set_scene_package(actor, Some(package)));
    tick_noon(&mut ai, &nav, wait, 60 * 30);
    assert_eq!(ai.scene_package_activity(actor), Some(Activity::Going));
    ai.greeted(actor);
    tick_noon(&mut ai, &nav, wait, 60);
    assert_eq!(ai.scene_package_activity(actor), Some(Activity::Standing));
}

/// Taken away before it greeted, it has not ended; a package given after
/// it greets anew.
#[test]
fn a_greeting_package_taken_away_tells_no_end() {
    let nav = floor_nav();
    let wait = Vec3::new(1200.0, 200.0, 0.0);
    let (mut ai, mut s) = greeting();
    let package = s.packages.remove(0);
    ai.add(s);
    let actor = gid(0x50);
    assert!(ai.set_scene_package(actor, Some(package.clone())));
    tick_noon(&mut ai, &nav, wait, 60);
    assert!(ai.set_scene_package(actor, None));
    let events = tick_noon(&mut ai, &nav, wait, 60 * 3);
    assert_eq!(ends(&events), 0, "{events:?}");
    assert!(ai.set_scene_package(actor, Some(package)));
    tick_noon(&mut ai, &nav, wait, 60);
    assert!(ai.greet_pending(actor).is_some());
}

/// A line's fragment may take the package away while the talk goes on: it
/// stays until the talk is over, and ends greeted.
#[test]
fn a_greeting_package_is_not_taken_from_an_actor_mid_talk() {
    let nav = floor_nav();
    let wait = Vec3::new(1200.0, 200.0, 0.0);
    let (mut ai, mut s) = greeting();
    let package = s.packages.remove(0);
    ai.add(s);
    let actor = gid(0x50);
    assert!(ai.set_scene_package(actor, Some(package.clone())));
    tick_noon(&mut ai, &nav, wait, 60);
    ai.talk(actor, Some(0.0));
    assert!(ai.set_scene_package(actor, None));
    let events = tick_noon(&mut ai, &nav, wait, 60 * 3);
    assert!(events.is_empty(), "{events:?}");
    ai.talk(actor, None);
    ai.greeted(actor);
    let events = tick_noon(&mut ai, &nav, wait, 60);
    assert_eq!(ends(&events), 1, "{events:?}");
}

/// Walked off to the player, it goes back to its wait place once it has
/// greeted: a travel that had arrived would else leave it where it spoke.
#[test]
fn a_greeter_goes_back_to_its_wait_place() {
    let nav = floor_nav();
    let wait = Vec3::new(1200.0, 200.0, 0.0);
    let (mut ai, s) = greeting();
    ai.add(s);
    let actor = gid(0x50);
    tick_noon(&mut ai, &nav, wait, 60 * 30);
    ai.detour(actor, Some(Vec3::new(2000.0, 200.0, 0.0)));
    tick_noon(&mut ai, &nav, wait, 60 * 30);
    assert!(ai.actors()[0].feet().distance(wait) > 400.0, "walked off");
    ai.greeted(actor);
    tick_noon(&mut ai, &nav, wait, 60 * 30);
    let at = ai.actors()[0].feet();
    assert!(at.distance(wait) < 80.0, "{at}");
}

/// One that greeted from its seat never left it, and does not get up when
/// the talk is over.
#[test]
fn a_seated_greeter_keeps_its_seat() {
    let nav = floor_nav();
    let (mut ai, mut s, chair) = chair_ai();
    s.packages.truncate(1);
    s.packages[0].greet = greeting().1.packages[0].greet.clone();
    ai.add(s);
    let actor = gid(0x50);
    tick_noon(&mut ai, &nav, chair, 60 * 30);
    let seat = ai.actors()[0].using();
    assert!(seat.is_some(), "sits");
    ai.talk(actor, Some(0.0));
    tick_noon(&mut ai, &nav, chair, 60);
    ai.talk(actor, None);
    ai.greeted(actor);
    for _ in 0..120 {
        tick_noon(&mut ai, &nav, chair, 1);
        assert_eq!(ai.actors()[0].using(), seat);
    }
    assert!(ai.greet_pending(actor).is_none());
}

/// The longest step of the next `ticks`, from `at` on.
fn longest_step(
    ai: &mut Ai,
    nav: &sky_ai::NavWorld,
    chair: Vec3,
    ticks: usize,
    at: &mut Vec3,
) -> f32 {
    (0..ticks).fold(0.0, |longest, _| {
        tick_noon(ai, nav, chair, 1);
        let feet = ai.actors()[0].feet();
        let step = feet.distance(*at);
        *at = feet;
        step.max(longest)
    })
}

/// A seated actor walked off by the game gets up, and however that walk
/// stops (the game's word, its goal reached, no way there) it goes on from
/// where it is: nothing puts it back on its seat at once.
#[test]
fn a_detour_from_a_seat_ends_where_the_actor_is() {
    let nav = floor_nav();
    for (goal, stopped_after) in [
        (Vec3::new(1500.0, 1500.0, 0.0), Some(60 * 4)),
        (Vec3::new(1500.0, 1500.0, 0.0), None),
        // Off the navmesh and far: no way there.
        (Vec3::new(90_000.0, 1500.0, 0.0), None),
    ] {
        let (mut ai, mut s, chair) = chair_ai();
        s.packages.truncate(1);
        ai.add(s);
        let actor = gid(0x50);
        tick_noon(&mut ai, &nav, chair, 60 * 30);
        assert!(ai.actors()[0].using().is_some(), "sits");
        ai.detour(actor, Some(goal));
        // Getting up puts it at the marker's entry.
        tick_noon(&mut ai, &nav, chair, 1);
        assert!(ai.actors()[0].using().is_none());
        let mut at = ai.actors()[0].feet();
        let longest = match stopped_after {
            Some(ticks) => {
                let out = longest_step(&mut ai, &nav, chair, ticks, &mut at);
                ai.detour(actor, None);
                out.max(longest_step(&mut ai, &nav, chair, 60 * 30, &mut at))
            }
            None => longest_step(&mut ai, &nav, chair, 60 * 30, &mut at),
        };
        assert!(
            longest < 100.0,
            "{goal} {stopped_after:?}: a step of {longest}"
        );
        // Time to walk back.
        tick_noon(&mut ai, &nav, chair, 60 * 30);
        assert!(!ai.on_detour(actor));
        let a = &ai.actors()[0];
        assert!(
            a.using().is_some(),
            "{goal} {stopped_after:?}: at {} {:?}",
            a.feet(),
            a.activity()
        );
    }
}
