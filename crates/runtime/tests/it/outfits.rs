//! `Actor.SetOutfit`, over `sky_world::item_fixture`.
use crate::common;

use common::{call, library};
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_runtime::{Runtime, form_handle};
use sky_world::item_fixture::*;

fn runtime() -> Runtime {
    let world = common::world_of(vec![("Items.esm", items_plugin_with(&[]))]);
    let mut src = MemorySource::default();
    for s in library() {
        src.insert(s.name(), s.build());
    }
    let mut rt = Runtime::new(world, src, MemoryLog::default());
    rt.start_new_game().expect("startup");
    rt.run_ops(100_000);
    rt
}

fn object(id: u32, class: &str) -> Value {
    Value::Object(ObjRef::new(form_handle(iid(id)), class))
}

fn set_outfit(rt: &mut Runtime, outfit: u32, sleep: bool) {
    let npc = ObjRef::new(form_handle(iid(ROOM_NPC)), "Actor");
    let args = vec![object(outfit, "Outfit"), Value::Bool(sleep)];
    call(rt, npc, "SetOutfit", args);
}

fn has(rt: &Runtime, form: u32) -> (u32, bool) {
    let (npc, form) = (iid(ROOM_NPC), iid(form));
    let worn = rt.inventory(npc).equipped.contains(&form);
    (rt.item_count(npc, form), worn)
}

#[test]
fn a_new_outfit_takes_the_place_of_the_records() {
    let mut rt = runtime();
    set_outfit(&mut rt, RAGS_OUTFIT, false);
    assert_eq!(has(&rt, CUIRASS), (0, false), "the record's went");
    assert_eq!(has(&rt, RAGS), (1, true));
    assert_eq!(has(&rt, SWORD).0, 1, "what else he has stays");
    assert_eq!(rt.outfitted_actors(), [iid(ROOM_NPC)]);
    // Again, and nothing is doubled; back, and the rags go.
    set_outfit(&mut rt, RAGS_OUTFIT, false);
    assert_eq!(has(&rt, RAGS), (1, true));
    set_outfit(&mut rt, OUTFIT, false);
    assert_eq!(has(&rt, RAGS), (0, false));
    assert_eq!(has(&rt, CUIRASS), (1, true));
}

#[test]
fn a_piece_the_player_gave_him_stays() {
    let mut rt = runtime();
    set_outfit(&mut rt, RAGS_OUTFIT, false);
    rt.add_item(iid(ROOM_NPC), iid(RAGS), 1);
    set_outfit(&mut rt, OUTFIT, false);
    assert_eq!(has(&rt, RAGS).0, 1);
}

/// A recruit in the armor the player gave him: the script's piece takes
/// its place, on him and in what scripts and enchantments go by.
#[test]
fn a_piece_takes_off_what_it_does_not_fit_over() {
    let mut rt = runtime();
    let npc = iid(ROOM_NPC);
    rt.fill_inventory(npc);
    rt.add_item(npc, iid(CUIRASS), 1);
    assert!(rt.set_equipped(npc, iid(CUIRASS), true));
    assert!(rt.set_equipped(npc, iid(SWORD), true));
    set_outfit(&mut rt, RAGS_OUTFIT, false);
    assert_eq!(has(&rt, CUIRASS), (1, false), "carried, not worn");
    assert_eq!(has(&rt, RAGS), (1, true));
    assert_eq!(has(&rt, SWORD), (1, true), "what does not clash stays on");
}

#[test]
fn the_sleep_outfit_changes_no_clothes() {
    let mut rt = runtime();
    set_outfit(&mut rt, RAGS_OUTFIT, true);
    assert_eq!(has(&rt, RAGS).0, 0);
    assert!(rt.outfitted_actors().is_empty());
    assert_eq!(rt.snapshot().followers.outfits.len(), 1);
}

#[test]
fn what_is_no_outfit_and_the_player_are_left_alone() {
    let mut rt = runtime();
    set_outfit(&mut rt, SWORD, false);
    let player = ObjRef::new(form_handle(rt.player()), "Actor");
    let args = vec![object(RAGS_OUTFIT, "Outfit"), Value::Bool(false)];
    call(&mut rt, player, "SetOutfit", args);
    assert!(rt.snapshot().followers.outfits.is_empty());
}

#[test]
fn an_outfit_lasts_through_a_save_and_a_load_over_it_forgets_one() {
    let mut rt = runtime();
    let before = rt.snapshot();
    set_outfit(&mut rt, RAGS_OUTFIT, false);
    let snap = rt.snapshot();
    assert_eq!(snap.followers.check(), Ok(()));
    let mut other = runtime();
    other.restore(&snap);
    assert_eq!(
        other.outfit_pieces(iid(ROOM_NPC)),
        Some(vec![(iid(RAGS), 1)])
    );
    assert_eq!(has(&other, RAGS), (1, true));
    other.restore(&before);
    assert!(other.outfitted_actors().is_empty());
    let mut twice = snap.followers.clone();
    twice.outfits.push(twice.outfits[0].clone());
    assert!(twice.check().is_err());
    let mut none = snap.followers;
    none.outfits[0].pieces[0].1 = 0;
    assert!(none.check().is_err());
}

#[test]
fn a_reset_gives_the_scripts_outfit_again() {
    let mut rt = runtime();
    set_outfit(&mut rt, RAGS_OUTFIT, false);
    rt.remove_item(iid(ROOM_NPC), iid(RAGS), 1);
    let npc = ObjRef::new(form_handle(iid(ROOM_NPC)), "Actor");
    call(&mut rt, npc, "Reset", vec![Value::None]);
    assert_eq!(has(&rt, RAGS), (1, true));
    assert_eq!(has(&rt, CUIRASS).0, 0);
}

#[test]
fn a_body_is_given_the_outfit_too() {
    let mut rt = runtime();
    assert!(rt.kill(iid(ROOM_NPC), None));
    set_outfit(&mut rt, RAGS_OUTFIT, false);
    assert_eq!(has(&rt, RAGS), (1, true));
}
