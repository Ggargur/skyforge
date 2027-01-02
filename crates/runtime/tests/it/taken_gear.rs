//! What actors no longer have of what they wore and fought with
//! (`Runtime::taken_gear`), over `sky_world::item_fixture`.
use crate::common;

use common::{call, library};
use sky_loadorder::GlobalFormId;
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

fn npc() -> GlobalFormId {
    iid(ROOM_NPC)
}

#[test]
fn the_last_of_a_piece_taken_from_a_body_stays_off_when_it_is_put_back() {
    let mut rt = runtime();
    let (me, npc) = (rt.player(), npc());
    rt.fill_inventory(npc);
    assert!(rt.kill(npc, None));
    assert!(rt.actors_with_taken_gear().is_empty());
    assert_eq!(rt.transfer(npc, me, iid(CUIRASS), 1), 1);
    assert_eq!(rt.taken_gear(npc), [iid(CUIRASS)]);
    assert_eq!(rt.actors_with_taken_gear(), [npc]);
    assert_eq!(rt.transfer(me, npc, iid(CUIRASS), 1), 1);
    assert_eq!(
        rt.taken_gear(npc),
        [iid(CUIRASS)],
        "not before it is raised"
    );
}

#[test]
fn a_living_actor_that_gets_a_piece_back_wears_it() {
    let mut rt = runtime();
    let npc = npc();
    rt.fill_inventory(npc);
    assert_eq!(rt.remove_item(npc, iid(CUIRASS), 1), 1);
    // Still among them: it may die like this.
    assert_eq!(rt.taken_gear(npc), [iid(CUIRASS)]);
    assert!(rt.actors_with_taken_gear().is_empty(), "only the dead");
    rt.add_item(npc, iid(CUIRASS), 1);
    assert!(rt.taken_gear(npc).is_empty());
}

#[test]
fn what_is_not_worn_or_held_and_what_is_left_of_a_stack_are_not_noted() {
    let mut rt = runtime();
    let (me, npc) = (rt.player(), npc());
    rt.fill_inventory(npc);
    rt.add_item(npc, iid(SWORD), 1);
    rt.add_item(npc, iid(COIN), 5);
    assert!(rt.kill(npc, None));
    rt.transfer(npc, me, iid(SWORD), 1);
    rt.transfer(npc, me, iid(COIN), 100);
    assert!(rt.taken_gear(npc).is_empty());
    // A container is no actor, nor is the player noted.
    rt.add_item(me, iid(CUIRASS), 1);
    rt.remove_item(me, iid(CUIRASS), 1);
    assert!(rt.taken_gear(me).is_empty());
}

#[test]
fn a_reset_and_a_save_keep_or_forget_what_was_taken() {
    let mut rt = runtime();
    let (me, npc) = (rt.player(), npc());
    rt.fill_inventory(npc);
    assert!(rt.kill(npc, None));
    rt.transfer(npc, me, iid(CUIRASS), 1);
    let saved = rt.snapshot();
    let mut other = runtime();
    other.restore(&saved);
    assert_eq!(other.taken_gear(npc), [iid(CUIRASS)]);
    assert_eq!(other.actors_with_taken_gear(), [npc]);
    let who = ObjRef::new(form_handle(npc), "Actor");
    call(&mut rt, who, "Reset", vec![Value::None]);
    assert!(rt.taken_gear(npc).is_empty(), "filled from its record anew");
    // Over a running game, a save without the note takes it away.
    other.restore(&runtime().snapshot());
    assert!(other.taken_gear(npc).is_empty());
}

/// One that wears the best of what it carries is not without what it gave
/// back: what it wore since is all there is to take.
#[test]
fn a_dressed_actors_trades_are_no_loss() {
    let mut rt = runtime();
    let (me, npc) = (rt.player(), npc());
    rt.fill_inventory(npc);
    // From before the trade: what it carries says the same.
    assert_eq!(rt.remove_item(npc, iid(CUIRASS), 1), 1);
    rt.set_dressed(npc);
    assert!(rt.taken_gear(npc).is_empty());
    rt.add_item(npc, iid(RAGS), 1);
    rt.transfer(npc, me, iid(RAGS), 1);
    assert!(rt.taken_gear(npc).is_empty());
    rt.add_item(npc, iid(RAGS), 1);
    assert!(rt.kill(npc, None));
    assert!(rt.actors_with_taken_gear().is_empty());
    rt.transfer(npc, me, iid(RAGS), 1);
    assert_eq!(rt.taken_gear(npc), [iid(RAGS)], "from the body");
}

/// A script's outfit is worn whole, whatever went before it, by a body too.
#[test]
fn a_new_outfit_forgets_what_was_taken() {
    let mut rt = runtime();
    let npc = npc();
    let set = |rt: &mut Runtime, outfit| {
        let outfit = Value::Object(ObjRef::new(form_handle(iid(outfit)), "Outfit"));
        let who = ObjRef::new(form_handle(npc), "Actor");
        call(rt, who, "SetOutfit", vec![outfit, Value::Bool(false)]);
    };
    set(&mut rt, RAGS_OUTFIT);
    assert!(rt.taken_gear(npc).is_empty(), "the record's, alive");
    assert!(rt.kill(npc, None));
    set(&mut rt, OUTFIT);
    assert_eq!(rt.item_count(npc, iid(CUIRASS)), 1);
    assert!(rt.taken_gear(npc).is_empty(), "the script's, dead");
}

/// A summoned one is not saved, nor what was taken from it: saves would
/// grow with every one of them.
#[test]
fn what_a_temporary_one_lost_is_not_saved() {
    let mut rt = runtime();
    let base = rt.base_of(npc()).expect("a base");
    let summon = rt.place_temporary(base, npc()).expect("temporary");
    rt.fill_inventory(summon);
    rt.add_item(summon, iid(CUIRASS), 1);
    rt.remove_item(summon, iid(CUIRASS), u32::MAX);
    assert_eq!(rt.taken_gear(summon), [iid(CUIRASS)]);
    assert!(rt.snapshot().items.taken.is_empty());
}
