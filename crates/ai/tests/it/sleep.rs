//! A sandbox that lets its actor sleep: to bed at night, up for a fight
//! and back, and up in the morning (CK wiki "Sandbox (Procedure)").

use glam::Vec3;
use sky_ai::furniture::{Furniture, Marker, MarkerUse, Side};
use sky_ai::package::{Location, PackageLocation};
use sky_ai::{Ai, AiConfig, Order, ProcedureKind};

use crate::actors::{BAR, floor_nav, gid, spec, tick_at, travel_to};

const BED: u32 = 0x60;

fn sleeper() -> (Ai, sky_ai::ActorSpec) {
    let mut ai = Ai::new(AiConfig::default());
    let at = Vec3::new(600.0, 600.0, 0.0);
    ai.furniture.set_cell(
        gid(0x100),
        vec![Furniture {
            reference: gid(BED),
            markers: vec![Marker::new(at, 0.0, MarkerUse::Sleep, Side::Front)],
            bedroll: false,
            perch: false,
            keywords: Vec::new(),
            wait: 0.0,
        }],
    );
    let mut s = spec(Vec3::new(400.0, 400.0, 0.0));
    let mut package = travel_to(BAR).remove(0);
    package.procedure = ProcedureKind::Sandbox;
    package.location = Some(PackageLocation {
        place: Location::NearReference(gid(BAR)),
        radius: 500.0,
    });
    package.allow.sleeping = true;
    s.packages = vec![package];
    (ai, s)
}

/// Whether it lies on the bed (a fight gets it up while its procedure
/// keeps the bed).
fn abed(ai: &Ai) -> bool {
    ai.actors()[0].using().is_some()
}

#[test]
fn a_sleeper_is_in_bed_at_night_up_for_a_fight_and_up_by_day() {
    let nav = floor_nav();
    let centre = Vec3::new(500.0, 500.0, 0.0);
    let (mut ai, s) = sleeper();
    let actor = s.reference;
    ai.add(s);
    tick_at(&mut ai, &nav, centre, 12.0, 60 * 30);
    assert!(!abed(&ai), "not by day");
    tick_at(&mut ai, &nav, centre, 2.0, 60 * 30);
    assert!(abed(&ai), "{:?}", ai.actors()[0].activity());

    // Spoken to, it stays where it is.
    ai.talk(actor, Some(1.0));
    tick_at(&mut ai, &nav, centre, 2.0, 120);
    assert!(abed(&ai));
    ai.talk(actor, None);

    ai.set_combat(actor, Some(Order::Stand));
    tick_at(&mut ai, &nav, centre, 2.0, 120);
    assert!(!abed(&ai), "up for the fight");
    ai.set_combat(actor, None);
    tick_at(&mut ai, &nav, centre, 2.0, 60 * 30);
    assert!(abed(&ai), "back to bed");

    // A save made in the night: the loaded game goes on in the same bed.
    let (mut loaded, mut s) = sleeper();
    s.feet = ai.actors()[0].feet();
    loaded.restore(ai.memories());
    loaded.add(s);
    tick_at(&mut loaded, &nav, centre, 2.0, 120);
    assert!(abed(&loaded), "{:?}", loaded.actors()[0].activity());

    tick_at(&mut loaded, &nav, centre, 12.0, 120);
    assert!(!abed(&loaded), "up by day");
}
