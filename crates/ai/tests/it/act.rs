//! A package with an act (a shout) is over when the game has done it: the
//! actor walks to its place and turns to the target first.

use glam::Vec3;
use sky_ai::package::Target;
use sky_ai::{Act, Activity, Ai, AiConfig, AiEvent, Deed, Order, ProcedureKind};

use crate::actors::{BAR, floor_nav, gid, spec, tick_noon, travel_to};

fn shouting(feet: Vec3) -> (Ai, sky_ai::ActorSpec) {
    let ai = Ai::new(AiConfig::default());
    let mut s = spec(feet);
    let mut package = travel_to(BAR).remove(0);
    package.procedure = ProcedureKind::Other("Shout".into());
    package.act = Some(Act {
        deed: Deed::Shout(gid(0x999)),
        target: Target::Reference(gid(BAR)),
        hold_when_blocked: false,
    });
    s.packages = vec![package];
    (ai, s)
}

fn ends(events: &[AiEvent]) -> usize {
    let end = |e: &&AiEvent| matches!(e, AiEvent::End { .. });
    events.iter().filter(end).count()
}

#[test]
fn an_act_is_ready_at_its_place_and_ends_its_package_when_done() {
    let nav = floor_nav();
    let (mut ai, mut s) = shouting(Vec3::new(200.0, 200.0, 0.0));
    let package = s.packages.remove(0);
    ai.add(s);
    let actor = gid(0x50);
    assert!(ai.set_scene_package(actor, Some(package)));
    let player = Vec3::new(1200.0, 1200.0, 0.0);
    tick_noon(&mut ai, &nav, player, 1);
    assert_eq!(ai.ready_acts().count(), 0, "not there yet");
    let events = tick_noon(&mut ai, &nav, player, 60 * 30);
    assert_eq!(ends(&events), 0, "{events:?}");
    assert_eq!(ai.scene_package_activity(actor), Some(Activity::Going));
    let ready: Vec<_> = ai.ready_acts().collect();
    assert_eq!(ready.len(), 1, "at its place, facing: {ready:?}");
    assert_eq!(ready[0].0, actor);

    let stood = ai.actors()[0].feet();
    ai.acted(actor);
    assert_eq!(ai.ready_acts().count(), 0);
    let events = tick_noon(&mut ai, &nav, player, 60 * 3);
    assert_eq!(ends(&events), 1, "{events:?}");
    assert_eq!(ai.scene_package_activity(actor), Some(Activity::Standing));
    assert!(ai.actors()[0].feet().distance(stood) < 1.0, "it stays");

    // A save keeps that it was done.
    let (mut loaded, mut s) = shouting(stood);
    s.packages[0].id = ai.actors()[0].package().expect("running").id;
    loaded.restore(ai.memories());
    loaded.add(s);
    let events = tick_noon(&mut loaded, &nav, player, 60 * 3);
    assert_eq!(ends(&events), 0, "{events:?}");
    assert!(loaded.act_pending(actor).is_none());
}

/// A fight keeps the act from being done: a scene does not wait for it.
#[test]
fn a_fighter_s_act_is_not_waited_for() {
    let nav = floor_nav();
    let (mut ai, mut s) = shouting(Vec3::new(200.0, 200.0, 0.0));
    let package = s.packages.remove(0);
    ai.add(s);
    let actor = gid(0x50);
    assert!(ai.set_scene_package(actor, Some(package)));
    let player = Vec3::new(1200.0, 1200.0, 0.0);
    tick_noon(&mut ai, &nav, player, 60 * 30);
    ai.set_combat(actor, Some(Order::Stand));
    tick_noon(&mut ai, &nav, player, 60);
    assert_eq!(ai.ready_acts().count(), 0);
    assert_ne!(ai.scene_package_activity(actor), Some(Activity::Going));
    ai.set_combat(actor, None);
    tick_noon(&mut ai, &nav, player, 1);
    assert_eq!(ai.scene_package_activity(actor), Some(Activity::Going));
}

/// A dragon's hover with a shout: it is there once the game says it hangs
/// over its place, not by standing, and done once the game has shouted.
#[test]
fn a_hover_s_shout_is_ready_in_the_air_and_ends_its_package() {
    let nav = floor_nav();
    let (mut ai, mut s) = shouting(Vec3::new(2000.0, 2000.0, 0.0));
    let mut package = s.packages.remove(0);
    package.procedure = ProcedureKind::Other("Hover".into());
    package.allow.hover_height = Some(1200);
    s.modes.flight = Some(sky_ai::FlightSpeeds::default());
    ai.add(s);
    let actor = gid(0x50);
    assert!(ai.set_scene_package(actor, Some(package)));
    let player = Vec3::new(1200.0, 1200.0, 0.0);
    tick_noon(&mut ai, &nav, player, 1);
    ai.set_flying(actor, true);
    let wish = ai.actor(actor).expect("there").flight_wish();
    assert!(
        matches!(
            wish,
            Some(sky_ai::Wish::Hover {
                height: Some(1200),
                ..
            })
        ),
        "{wish:?}"
    );
    tick_noon(&mut ai, &nav, player, 60);
    assert_eq!(ai.ready_acts().count(), 0, "still on its way");
    assert_eq!(ai.scene_package_activity(actor), Some(Activity::Going));

    ai.set_hovering(actor, true);
    // In the air over its place, whichever way it looks: it only turns
    // its head (`JustHeadtrack`).
    tick_noon(&mut ai, &nav, player, 1);
    ai.fly(actor, Vec3::new(2000.0, 2000.0, 1200.0), 1.0);
    tick_noon(&mut ai, &nav, player, 1);
    let ready: Vec<_> = ai.ready_acts().collect();
    assert_eq!(ready.len(), 1, "{ready:?}");
    assert_eq!(
        ai.scene_package_activity(actor),
        Some(Activity::Going),
        "the shout is still to come"
    );
    ai.acted(actor);
    let events = tick_noon(&mut ai, &nav, player, 60);
    assert_eq!(ends(&events), 1, "{events:?}");
    assert_eq!(ai.scene_package_activity(actor), Some(Activity::Standing));

    // Not hovering once handed back.
    ai.set_flying(actor, false);
    ai.set_hovering(actor, true);
    assert_eq!(ai.ready_acts().count(), 0);
}
