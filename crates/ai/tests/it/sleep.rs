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
            list: None,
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

/// Told to use a bed, and its package changes before it sits down on it:
/// the activation is still behind it, also through a save.
#[test]
fn an_activation_is_not_heard_again_after_a_new_package_or_a_load() {
    let nav = floor_nav();
    let centre = Vec3::new(500.0, 500.0, 0.0);
    let (mut ai, mut s) = sleeper();
    let actor = s.reference;
    let mut other = s.packages[0].clone();
    other.id = gid(0x205);
    other.procedure = ProcedureKind::Travel;
    s.packages[0].schedule.hour = 13;
    s.packages[0].schedule.duration = 60;
    s.packages.push(other);
    ai.add(s);
    tick_at(&mut ai, &nav, centre, 12.0, 90);
    assert!(ai.use_furniture(actor, gid(BED)));
    tick_at(&mut ai, &nav, centre, 12.0, 30);
    // The new package is chosen on the way.
    tick_at(&mut ai, &nav, centre, 13.0, 90);
    let running = |ai: &Ai| ai.actors()[0].package().map(|p| p.id);
    assert_eq!(running(&ai), Some(gid(0x204)));
    assert!(ai.use_furniture(actor, gid(BED)), "told again");
    tick_at(&mut ai, &nav, centre, 13.0, 30);
    // And back, by a load: the save holds it.
    let memories = ai.memories();
    let told = memories[0].procedure.ordered;
    assert_eq!(told.map(|o| (o.furniture, o.sat)), Some((gid(BED), false)));
    let (mut loaded, mut s) = sleeper();
    s.feet = ai.actors()[0].feet();
    s.packages[0].id = gid(0x206);
    s.packages[0].procedure = ProcedureKind::Travel;
    loaded.restore(memories);
    loaded.add(s);
    tick_at(&mut loaded, &nav, centre, 13.0, 1);
    assert!(loaded.sat_as_ordered(actor, gid(BED)));
    assert!(!loaded.sat_as_ordered(actor, gid(BED)), "once");
}

/// The way to the bed is saved as one for the night, not for a while.
#[test]
fn a_save_on_the_way_to_bed_keeps_the_night() {
    let nav = floor_nav();
    let centre = Vec3::new(500.0, 500.0, 0.0);
    let (mut ai, s) = sleeper();
    ai.add(s);
    tick_at(&mut ai, &nav, centre, 2.0, 90);
    assert!(!abed(&ai), "still on the way");
    let (mut loaded, mut s) = sleeper();
    s.feet = ai.actors()[0].feet();
    loaded.restore(ai.memories());
    loaded.add(s);
    tick_at(&mut loaded, &nav, centre, 2.0, 60 * 120);
    assert!(abed(&loaded));
}

/// One saved on the furniture it activated sits there again after the
/// load: the same sitting, whose activation is behind it.
#[test]
fn a_load_of_one_seated_as_told_hears_no_second_activation() {
    let nav = floor_nav();
    let centre = Vec3::new(500.0, 500.0, 0.0);
    let (mut ai, s) = sleeper();
    let actor = s.reference;
    ai.add(s);
    tick_at(&mut ai, &nav, centre, 2.0, 90);
    assert!(ai.use_furniture(actor, gid(BED)));
    tick_at(&mut ai, &nav, centre, 2.0, 60 * 30);
    assert!(abed(&ai));
    assert!(ai.sat_as_ordered(actor, gid(BED)));
    let (mut loaded, mut s) = sleeper();
    s.feet = ai.actors()[0].feet();
    loaded.restore(ai.memories());
    loaded.add(s);
    tick_at(&mut loaded, &nav, centre, 2.0, 60);
    assert!(abed(&loaded));
    assert!(loaded.sat_as_ordered(actor, gid(BED)));
    assert!(!loaded.sat_as_ordered(actor, gid(BED)), "once");
}
