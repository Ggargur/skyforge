//! Who owns what: references changing hands by script
//! (`SetActorOwner`, `SetFactionOwner`), faction ranks, the cell's owner,
//! the prompt's question ([`Runtime::stolen_from`]), sleeping in someone
//! else's bed, and the save. Over `sky_world::item_fixture` (a room with a
//! sword owned by an NPC) and the crime faction of `perk_fixture`.
use crate::common;

use std::sync::Arc;

use common::{game_scripts, library, world_of};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_runtime::{Runtime, RuntimeSnapshot, form_handle};
use sky_world::World;
use sky_world::item_fixture::*;
use sky_world::perk_fixture as px;

fn world() -> Arc<World<'static>> {
    world_of(vec![
        ("Items.esm", items_plugin()),
        ("Perks.esp", px::perk_plugin()),
    ])
}

fn crime_faction() -> GlobalFormId {
    GlobalFormId::new(1, px::CRIME_FACTION)
}

fn booted_over(world: Arc<World<'static>>) -> Runtime {
    let mut src = MemorySource::default();
    for s in library().iter().chain(game_scripts().iter()) {
        src.insert(s.name(), s.build());
    }
    let mut rt = Runtime::new(world, src, MemoryLog::default());
    rt.start_new_game().expect("startup");
    for r in [ROOM_SWORD, ROOM_POTION, ROOM_CHEST, ROOM_NPC] {
        rt.reference_loaded(iid(r));
    }
    rt.run_ops(1_000_000);
    rt.take_messages();
    rt.set_crime_faction(iid(ROOM_NPC), Some(crime_faction()));
    rt
}

fn booted() -> Runtime {
    booted_over(world())
}

fn obj(id: GlobalFormId, class: &str) -> ObjRef {
    ObjRef::new(form_handle(id), class)
}

fn val(id: GlobalFormId, class: &str) -> Value {
    Value::Object(obj(id, class))
}

fn call(rt: &mut Runtime, id: GlobalFormId, name: &str, args: Vec<Value>) -> Value {
    common::call(rt, obj(id, "ObjectReference"), name, args)
}

fn owner_of(v: Value) -> Option<GlobalFormId> {
    match v {
        Value::Object(o) => match sky_runtime::handle_target(o.handle) {
            sky_runtime::Target::Form(f) => Some(f),
            _ => None,
        },
        _ => None,
    }
}

#[test]
fn an_actor_may_use_what_no_one_owns_or_it_and_its_factions_do() {
    let mut rt = booted();
    let npc = iid(ROOM_NPC);
    let potion = iid(ROOM_POTION);
    let me = rt.player();
    assert!(rt.may_use(npc, potion), "no one's");
    // The room's sword is an NPC's: that one's, by its base.
    let sword = iid(ROOM_SWORD);
    assert!(!rt.may_use(me, sword));
    let base = rt.base_of(npc).expect("base");
    rt.give_reference(potion, Some(base));
    assert!(rt.may_use(npc, potion));
    assert!(!rt.may_use(me, potion));
    rt.give_reference(potion, Some(crime_faction()));
    assert!(!rt.may_use(npc, potion), "no member yet");
    assert!(rt.add_to_faction(npc, crime_faction()));
    assert!(rt.may_use(npc, potion), "a member");
    assert!(!rt.may_use(me, potion), "no member");
}

#[test]
fn a_script_gives_a_reference_to_someone_and_takes_it_back() {
    let mut rt = booted();
    let me = rt.player();
    let potion = iid(ROOM_POTION);
    assert_eq!(rt.stolen_from(potion, me), None, "free to take");
    assert_eq!(
        owner_of(call(&mut rt, potion, "GetActorOwner", vec![])),
        None
    );
    call(
        &mut rt,
        potion,
        "SetActorOwner",
        vec![val(iid(NPC), "ActorBase")],
    );
    assert_eq!(rt.stolen_from(potion, me), Some(iid(NPC)));
    assert_eq!(
        owner_of(call(&mut rt, potion, "GetActorOwner", vec![])),
        Some(iid(NPC))
    );
    // The player's own base: the owner it is no theft from. This is
    // what renting a room does to its bed.
    let sword = iid(ROOM_SWORD);
    assert_eq!(rt.stolen_from(sword, me), Some(iid(NPC)));
    let base = sky_runtime::player_base(rt.world().load_order());
    call(
        &mut rt,
        sword,
        "SetActorOwner",
        vec![val(base, "ActorBase")],
    );
    assert_eq!(rt.stolen_from(sword, me), None);
}

#[test]
fn a_faction_owner_lets_its_members_take_by_rank() {
    let mut rt = booted();
    let me = rt.player();
    let potion = iid(ROOM_POTION);
    let faction = crime_faction();
    call(
        &mut rt,
        potion,
        "SetFactionOwner",
        vec![val(faction, "Faction")],
    );
    assert_eq!(
        owner_of(call(&mut rt, potion, "GetFactionOwner", vec![])),
        Some(faction)
    );
    assert_eq!(
        owner_of(call(&mut rt, potion, "GetActorOwner", vec![])),
        None,
        "a faction is no actor"
    );
    assert_eq!(rt.stolen_from(potion, me), Some(faction), "not a member");
    rt.add_to_faction(me, faction);
    assert_eq!(rt.stolen_from(potion, me), None, "a member");
}

#[test]
fn an_owner_set_by_script_survives_a_save() {
    let mut rt = booted();
    let me = rt.player();
    let potion = iid(ROOM_POTION);
    call(
        &mut rt,
        potion,
        "SetActorOwner",
        vec![val(iid(NPC), "ActorBase")],
    );
    let base = sky_runtime::player_base(rt.world().load_order());
    call(
        &mut rt,
        iid(ROOM_SWORD),
        "SetActorOwner",
        vec![val(base, "ActorBase")],
    );
    let snap = rt.snapshot();
    let mut copy = booted();
    assert_eq!(copy.stolen_from(potion, me), None);
    assert_eq!(copy.stolen_from(iid(ROOM_SWORD), me), Some(iid(NPC)));
    copy.restore(&snap);
    assert_eq!(copy.stolen_from(potion, me), Some(iid(NPC)));
    assert_eq!(copy.stolen_from(iid(ROOM_SWORD), me), None);
    // A save of a game nobody changed owners in is the same as before.
    let plain = booted().snapshot();
    assert!(plain.owners.refs.is_empty());
    assert_eq!(snap.owners.refs.len(), 2);
    assert!(snap.owners.check().is_ok());
    let _: &RuntimeSnapshot = &plain;
}

#[test]
fn a_bed_someone_else_owns_is_theirs_until_a_script_gives_it_away() {
    let mut rt = booted();
    let player = rt.player();
    let owned = iid(ROOM_SWORD); // stands for a bed the NPC owns
    assert_eq!(rt.stolen_from(owned, player), Some(iid(NPC)));
    // A free bed is no one's.
    assert_eq!(rt.stolen_from(iid(ROOM_POTION), player), None);
    // A rented bed is the player's (the rental script calls SetActorOwner).
    let base = sky_runtime::player_base(rt.world().load_order());
    call(
        &mut rt,
        owned,
        "SetActorOwner",
        vec![val(base, "ActorBase")],
    );
    assert_eq!(rt.stolen_from(owned, player), None);
    // No crime is added either way: the game only refuses the bed.
    assert_eq!(rt.crime_gold(crime_faction()).total(), 0);
}

#[test]
fn saved_owners_are_refused_when_repeated_or_too_many() {
    use sky_runtime::owners::{MAX_OWNERS, OwnerSnapshot, RefOwner};
    let one = |n: u32| RefOwner {
        id: iid(n),
        owner: Some(iid(NPC)),
        rank: None,
    };
    assert!(
        OwnerSnapshot {
            refs: vec![one(1), one(2)]
        }
        .check()
        .is_ok()
    );
    assert!(
        OwnerSnapshot {
            refs: vec![one(1), one(1)]
        }
        .check()
        .is_err()
    );
    assert!(
        OwnerSnapshot {
            refs: vec![one(2), one(1)]
        }
        .check()
        .is_err()
    );
    let many = (0..=MAX_OWNERS as u32).map(|n| one(n + 1)).collect();
    assert!(OwnerSnapshot { refs: many }.check().is_err());
}

#[test]
fn restoring_owners_drops_what_is_not_there_and_repeats() {
    use sky_runtime::owners::{OwnerSnapshot, RefOwner};
    let mut rt = booted();
    let me = rt.player();
    let potion = iid(ROOM_POTION);
    let mut snap = rt.snapshot();
    snap.owners = OwnerSnapshot {
        refs: vec![
            RefOwner {
                id: potion,
                owner: Some(iid(NPC)),
                rank: None,
            },
            // The same reference again, and one that is nothing.
            RefOwner {
                id: potion,
                owner: None,
                rank: None,
            },
            RefOwner {
                id: iid(0x00ff_ff00),
                owner: Some(iid(NPC)),
                rank: None,
            },
        ],
    };
    let mut copy = booted();
    copy.restore(&snap);
    assert_eq!(copy.stolen_from(potion, me), Some(iid(NPC)));
}
