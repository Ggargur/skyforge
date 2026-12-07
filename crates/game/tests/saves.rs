//! The viewer's rules for overlapping saves, loads and door trips
//! (`sky_game::saves::Flow`).

use sky_game::saves::{Flow, MAX_QUEUED_SAVES, SaveCheck};

type F = Flow<&'static str, u32>;

#[test]
fn a_load_that_arrives_at_once_does_not_turn_off_the_next_autosave() {
    let mut f = F::default();
    assert!(f.start_load());
    assert_eq!(f.load_done(Some(1), false), Some(1));
    // Same space: the player is placed and arrives in the same frame.
    f.load_trip_started();
    assert!(!f.arrived(), "the load's own arrival does not autosave");
    // A later door does.
    assert!(f.arrived());
    assert!(f.arrived());
}

#[test]
fn a_load_trip_that_never_arrives_does_not_leak_into_the_next_door() {
    let mut f = F::default();
    assert!(f.start_load());
    assert_eq!(f.load_done(Some(1), false), Some(1));
    // Nowhere or busy: no trip started, nothing to suppress.
    assert!(f.arrived());
}

#[test]
fn a_load_finishing_during_a_door_trip_waits_for_the_arrival() {
    let mut f = F::default();
    assert!(f.start_load());
    // The player went through a door meanwhile.
    assert_eq!(f.load_done(Some(7), true), None, "not half-applied");
    assert!(f.is_loading());
    assert_eq!(f.ready(true), None);
    // The door's arrival: no autosave of a state the load replaces.
    assert!(!f.arrived());
    assert_eq!(f.ready(false), Some(7));
    assert!(!f.is_loading());
    assert_eq!(f.check_save(), SaveCheck::Go);
}

#[test]
fn nothing_saves_while_a_load_is_in_flight() {
    let mut f = F::default();
    assert!(f.start_load());
    assert!(!f.start_load(), "one load at a time");
    assert!(matches!(f.check_save(), SaveCheck::Refuse(_)));
    assert!(!f.arrived());
    // A failed load frees the flow.
    assert_eq!(f.load_done(None, false), None);
    assert_eq!(f.check_save(), SaveCheck::Go);
}

#[test]
fn saves_asked_for_while_writing_are_written_in_order() {
    let mut f = F::default();
    assert_eq!(f.check_save(), SaveCheck::Go);
    f.writing_started();
    assert_eq!(f.check_save(), SaveCheck::Queue);
    f.queue("autosave");
    f.queue("quicksave");
    assert_eq!(f.writing_done(), Some("autosave"));
    assert!(f.is_writing(), "the next one is being written");
    assert_eq!(f.check_save(), SaveCheck::Queue);
    assert_eq!(f.writing_done(), Some("quicksave"));
    assert_eq!(f.writing_done(), None);
    assert!(!f.is_writing());
    assert_eq!(f.check_save(), SaveCheck::Go);
}

#[test]
fn the_queue_is_bounded() {
    let mut f = Flow::<usize, u32>::default();
    f.writing_started();
    for i in 0..MAX_QUEUED_SAVES + 3 {
        f.queue(i);
    }
    let mut got = Vec::new();
    while let Some(s) = f.writing_done() {
        got.push(s);
    }
    assert_eq!(got.len(), MAX_QUEUED_SAVES);
    assert_eq!(got.last(), Some(&(MAX_QUEUED_SAVES + 2)), "newest kept");
}
