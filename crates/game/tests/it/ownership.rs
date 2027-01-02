//! Owned things in the player's hands: someone else's bed is refused (not
//! one the player rents or owns, nor a chair). Over
//! `sky_world::item_fixture` (an NPC owns the room's sword, which stands
//! for a bed here) and the crime faction of `perk_fixture`.

use std::sync::Arc;

use glam::Vec3;
use sky_ai::furniture::{Furniture, Marker, MarkerUse, Side};
use sky_game::boot::GameLog;
use sky_game::names::Names;
use sky_game::player_furniture::{PlayerSeat, bed_refused, owned_bed_text};
use sky_loadorder::GlobalFormId;
use sky_papyrus::MemorySource;
use sky_runtime::Runtime;
use sky_world::World;
use sky_world::item_fixture::*;
use sky_world::perk_fixture as px;
use sky_world::testutil::world_of;

fn world() -> Arc<World<'static>> {
    world_of(vec![
        ("Items.esm", items_plugin()),
        ("Perks.esp", px::perk_plugin()),
    ])
    .expect("world")
}

fn booted() -> Runtime {
    let mut rt = Runtime::new(
        world(),
        MemorySource::default(),
        GameLog::new(None).expect("log"),
    );
    rt.start_new_game().expect("startup");
    for r in [ROOM_SWORD, ROOM_POTION, ROOM_NPC] {
        rt.reference_loaded(iid(r));
    }
    rt.set_crime_faction(iid(ROOM_NPC), Some(GlobalFormId::new(1, px::CRIME_FACTION)));
    rt
}

/// The seat of a one-marker furniture, `kind`, at the reference `r`.
fn seat(r: u32, kind: MarkerUse) -> PlayerSeat {
    let f = Furniture {
        reference: iid(r),
        markers: vec![Marker::new(Vec3::ZERO, 0.0, kind, Side::Front)],
        bedroll: false,
        perch: false,
        keywords: Vec::new(),
        wait: 0.0,
        list: None,
    };
    PlayerSeat::of(&f, 0).expect("seat")
}

#[test]
fn someone_elses_bed_is_refused_but_their_chair_is_not() {
    let mut rt = booted();
    let bed = seat(ROOM_SWORD, MarkerUse::Sleep);
    assert!(bed_refused(&mut rt, iid(ROOM_SWORD), &bed));
    // No bounty: the game only tells the player off.
    assert_eq!(
        rt.crime_gold(GlobalFormId::new(1, px::CRIME_FACTION))
            .total(),
        0
    );
    // A free bed, or sitting on the owner's chair: no refusal.
    let free = seat(ROOM_POTION, MarkerUse::Sleep);
    assert!(!bed_refused(&mut rt, iid(ROOM_POTION), &free));
    let chair = seat(ROOM_SWORD, MarkerUse::Sit);
    assert!(!bed_refused(&mut rt, iid(ROOM_SWORD), &chair));
}

#[test]
fn a_rented_bed_is_the_players() {
    let mut rt = booted();
    let bed = seat(ROOM_SWORD, MarkerUse::Sleep);
    // The rental script gives the bed to the player's base.
    let base = sky_runtime::player_base(rt.world().load_order());
    rt.give_reference(iid(ROOM_SWORD), Some(base));
    assert!(!bed_refused(&mut rt, iid(ROOM_SWORD), &bed));
}

#[test]
fn the_refusal_reads_the_games_setting_else_the_vanilla_text() {
    let w = world();
    // The fixture sets no `sNoSleepInOwnedBed`.
    assert_eq!(
        owned_bed_text(&w, None),
        "You cannot sleep in an owned bed."
    );
    let names = Names::default();
    assert_eq!(
        owned_bed_text(&w, Some(&names)),
        "You cannot sleep in an owned bed."
    );
}

#[test]
fn taking_what_is_owned_is_stealing_in_the_prompt() {
    let w = world();
    let names = Names::default();
    let text = |owned| names.activate_text_for(&w, iid(SWORD), None, false, None, owned);
    assert_eq!(text(false).as_deref(), Some("Take Iron Sword"));
    // `sSteal` is read from the load order; the fixture has none, so the fallback.
    assert_eq!(text(true).as_deref(), Some("Steal Iron Sword"));
    assert!(names.is_ownable(&w, iid(SWORD)));
    assert!(names.is_ownable(&w, iid(CHEST)));
    assert!(!names.is_ownable(&w, iid(NPC)), "a person is not owned");
}
