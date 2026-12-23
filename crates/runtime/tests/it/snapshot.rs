//! Runtime snapshots: a fresh runtime restored from a snapshot has the
//! same state and goes on exactly like the original.
use crate::common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use sky_papyrus::{MemoryLog, ObjRef, StackStatus, Value};
use sky_runtime::{EventKind, Runtime, RuntimeSnapshot, alias_handle, form_handle};
use sky_world::World;

fn obj(local: u32, class: &str) -> ObjRef {
    ObjRef::new(form_handle(gid(local)), class)
}

fn val(local: u32, class: &str) -> Value {
    Value::Object(obj(local, class))
}

/// Restores `rt`'s snapshot into a fresh runtime over `world`; checks the
/// copy's snapshot is the same, and returns it with its log.
fn reload(rt: &mut Runtime, world: Arc<World<'static>>) -> (Runtime, MemoryLog, RuntimeSnapshot) {
    let snap = rt.snapshot();
    let (mut copy, log) = runtime_over(world);
    let report = copy.restore(&snap);
    assert_eq!(report.vm.stacks_dropped, 0, "{report:?}");
    assert_eq!(report.vm.instances_dropped, 0, "{report:?}");
    assert_eq!(report.refs_dropped, 0);
    assert_eq!(report.globals_dropped, 0);
    assert_eq!(copy.snapshot(), snap, "the restore is complete");
    (copy, log, snap)
}

/// Runs both for a few frames with the same input and checks they stay
/// equal: same snapshot, same messages.
fn run_together(a: &mut Runtime, b: &mut Runtime, frames: usize) {
    a.take_messages();
    b.take_messages();
    for _ in 0..frames {
        for rt in [&mut *a, &mut *b] {
            rt.advance_time(Duration::from_millis(500), false, 0.25);
            rt.run_ops(100_000);
        }
        assert_eq!(a.take_messages(), b.take_messages());
    }
    assert_eq!(a.snapshot(), b.snapshot());
}

#[test]
fn quests_globals_timers_and_waiting_stacks_survive() {
    let (mut a, _) = runtime();
    a.start_new_game().expect("startup");
    a.run_ops(1_000_000);
    // Quest work: a stage with a fragment, an objective, the active flag.
    assert!(a.set_stage(gid(START_QUEST), 10));
    let quest = obj(START_QUEST, "Quest");
    call(
        &mut a,
        quest.clone(),
        "SetObjectiveCompleted",
        vec![Value::Int(10), Value::Bool(true)],
    );
    call(&mut a, quest.clone(), "SetActive", vec![Value::Bool(true)]);
    // Globals, a reference moved and turned, one disabled.
    call(
        &mut a,
        obj(GLOB, "GlobalVariable"),
        "SetValue",
        vec![Value::Float(7.5)],
    );
    call(
        &mut a,
        obj(LEVER, "ObjectReference"),
        "SetPosition",
        vec![Value::Float(1.0), Value::Float(2.0), Value::Float(3.0)],
    );
    call(
        &mut a,
        obj(BARE_LEVER, "ObjectReference"),
        "Disable",
        vec![Value::Bool(false)],
    );
    // Update registrations on both clocks, a single one, user logs, randomness.
    let lever = obj(LEVER, "LeverScript");
    call(
        &mut a,
        lever.clone(),
        "RegisterForUpdate",
        vec![Value::Float(1.0)],
    );
    call(
        &mut a,
        lever.clone(),
        "RegisterForSingleUpdateGameTime",
        vec![Value::Float(0.6)],
    );
    call_static(&mut a, "Debug", "OpenUserLog", vec![Value::from("mine")]);
    call_static(
        &mut a,
        "Utility",
        "RandomInt",
        vec![Value::Int(0), Value::Int(100)],
    );
    // Stacks in flight: real-time and game-time waits.
    let wait = a
        .vm_mut()
        .call_static("Utility", "Wait", vec![Value::Float(2.0)])
        .expect("link");
    let game_wait = a
        .vm_mut()
        .call_static("Utility", "WaitGameTime", vec![Value::Float(1.0)])
        .expect("link");
    a.run_ops(1000);
    a.advance_time(Duration::from_millis(700), false, 0.1);
    a.run_ops(100_000);
    assert_eq!(a.vm().stack_status(wait), Some(StackStatus::Waiting));

    let (mut b, _, snap) = reload(&mut a, world());
    assert!(!snap.quests.is_empty() && !snap.aliases.is_empty());
    assert!(!snap.globals.is_empty() && !snap.timers.is_empty());
    assert!(!snap.refs.is_empty() && !snap.user_logs.is_empty());
    assert!(!snap.attached.is_empty() && !snap.started_once.is_empty());
    assert!(snap.clock_real > 0.0 && snap.clock_game > 0.0);
    let q = b.quest(gid(START_QUEST)).expect("quest");
    assert_eq!(q, a.quest(gid(START_QUEST)).expect("quest"));
    assert!(q.running && q.active && q.stage == 10 && q.objectives[&10].completed);
    assert_eq!(b.global(gid(GLOB)), Some(7.5));
    assert_eq!(b.position(gid(LEVER)), Some([1.0, 2.0, 3.0]));
    assert!(b.is_disabled(gid(BARE_LEVER)));
    assert_eq!(
        b.alias_ref(gid(START_QUEST), 0),
        a.alias_ref(gid(START_QUEST), 0)
    );
    // Every restored reference is reported to the host.
    let changed = b.take_changed_references();
    assert!(changed.contains(&gid(LEVER)) && changed.contains(&gid(BARE_LEVER)));

    // Both go on alike: the update fires, the waits end, on both.
    run_together(&mut a, &mut b, 8);
    for rt in [&mut a, &mut b] {
        assert!(rt.vm_mut().take_result(wait).is_some());
        assert!(rt.vm_mut().take_result(game_wait).is_some());
    }
}

#[test]
fn actors_references_and_form_data_survive() {
    let world = common::social::world();
    let (mut a, _) = runtime_over(world.clone());
    a.start_new_game().expect("startup");
    a.run_ops(1_000_000);
    use common::social::*;
    let guard = || obj(GUARD, "Actor");
    call(
        &mut a,
        guard(),
        "SetFactionRank",
        vec![val(FACT_B, "Faction"), Value::Int(3)],
    );
    call(
        &mut a,
        guard(),
        "RemoveFromFaction",
        vec![val(FACT_A, "Faction")],
    );
    call(
        &mut a,
        guard(),
        "AddSpell",
        vec![val(OTHER_SPELL, "Spell"), Value::Bool(false)],
    );
    call(&mut a, guard(), "AddPerk", vec![val(PERK, "Perk")]);
    call(
        &mut a,
        guard(),
        "SetCrimeFaction",
        vec![val(FACT_C, "Faction")],
    );
    call(&mut a, guard(), "EvaluatePackage", vec![]);
    call(&mut a, obj(PAL, "Actor"), "Kill", vec![Value::None]);
    call(
        &mut a,
        val(FACT_A, "Faction").as_obj(),
        "SetEnemy",
        vec![
            val(FACT_C, "Faction"),
            Value::Bool(false),
            Value::Bool(false),
        ],
    );
    call(
        &mut a,
        obj(HERO_NPC, "ActorBase"),
        "SetEssential",
        vec![Value::Bool(false)],
    );
    a.package_changed(gid(GUARD), None, Some(gid(SPELL)));
    // References: locks, doors, destruction, activation, favor.
    call(
        &mut a,
        obj(LOCKED_DOOR, "ObjectReference"),
        "Lock",
        vec![Value::Bool(false)],
    );
    call(
        &mut a,
        obj(PLAIN_DOOR, "ObjectReference"),
        "SetOpen",
        vec![Value::Bool(true)],
    );
    call(
        &mut a,
        obj(STATIC_REF, "ObjectReference"),
        "SetDestroyed",
        vec![Value::Bool(true)],
    );
    call(
        &mut a,
        obj(CHEST, "ObjectReference"),
        "BlockActivation",
        vec![Value::Bool(true)],
    );
    call(
        &mut a,
        obj(CHEST, "ObjectReference"),
        "SetNoFavorAllowed",
        vec![Value::Bool(true)],
    );
    call(
        &mut a,
        obj(GUARD, "Actor"),
        "IgnoreFriendlyHits",
        vec![Value::Bool(true)],
    );
    // The host moved clutter (physics) and the player.
    assert!(a.set_reference_placement(gid(STATIC_REF), [5.0, 6.0, 7.0], [0.1, 0.2, 0.3]));
    a.set_player_placement([10.0, 20.0, 30.0], [0.0, 0.0, 1.5]);
    // Lists, location data, registrations.
    call(
        &mut a,
        obj(FLST, "FormList"),
        "AddForm",
        vec![val(SPELL, "Spell")],
    );
    call(
        &mut a,
        obj(LVLI, "LeveledItem"),
        "AddForm",
        vec![val(SPELL, "Spell"), Value::Int(3), Value::Int(2)],
    );
    call(
        &mut a,
        obj(LCTN, "Location"),
        "SetKeywordData",
        vec![val(KW, "Keyword"), Value::Float(4.0)],
    );
    let watched = obj(WATCHED, "WatchScript");
    call(&mut a, watched.clone(), "RegisterForSleep", vec![]);
    call(
        &mut a,
        watched.clone(),
        "AddInventoryEventFilter",
        vec![val(SPELL, "Spell")],
    );

    let (b, _, snap) = reload(&mut a, world);
    assert!(!snap.actors.is_empty() && !snap.reactions.is_empty());
    assert!(!snap.essential.is_empty() && !snap.packages.is_empty());
    assert!(!snap.evaluate.is_empty() && !snap.form_lists.is_empty());
    assert!(!snap.leveled.is_empty() && !snap.keyword_data.is_empty());
    assert!(!snap.registrations.is_empty() && !snap.inventory_filters.is_empty());
    assert!(b.is_dead(gid(PAL)));
    assert_eq!(b.actor_perks(gid(GUARD)), vec![gid(PERK)]);
    assert_eq!(b.faction_reaction(gid(FACT_A), gid(FACT_C)), Some(1));
    let info = b.reference_info(gid(LOCKED_DOOR)).expect("door");
    assert!(!info.locked);
    assert_eq!(
        b.reference_info(gid(PLAIN_DOOR)).map(|i| i.open_state),
        Some(1)
    );
    assert_eq!(
        b.placement(gid(STATIC_REF)).map(|p| p.position),
        Some([5.0, 6.0, 7.0])
    );
    assert_eq!(
        b.placement(b.player()).map(|p| p.position),
        Some([10.0, 20.0, 30.0])
    );
    assert!(b.is_registered(watched.handle, "WatchScript", EventKind::Sleep));
    assert_eq!(b.form_list(gid(FLST)), a.form_list(gid(FLST)));
    assert_eq!(
        b.leveled_additions(gid(LVLI)),
        a.leveled_additions(gid(LVLI))
    );
}

#[test]
fn created_references_and_alias_handles_survive() {
    let world = common::fills::world();
    let (mut a, _) = runtime_over(world.clone());
    a.start_new_game().expect("startup");
    a.run_ops(1_000_000);
    let made = a
        .alias_ref(gid(common::fills::FILL_QUEST), 6)
        .expect("created reference");
    let (b, _, snap) = reload(&mut a, world);
    assert!(snap.created_refs > 0);
    assert!(snap.refs.iter().any(|r| r.id == made));
    assert_eq!(b.alias_ref(gid(common::fills::FILL_QUEST), 6), Some(made));
    assert_eq!(b.placement(made), a.placement(made));
    // Alias objects in the VM point at the same table slots.
    let slots: Vec<_> = snap
        .vm
        .objects
        .iter()
        .filter(|o| o.handle.0 & (1 << 62) != 0)
        .map(|o| o.handle)
        .collect();
    for h in slots {
        assert!(snap.aliases.len() > (h.0 & 0xFFFF) as usize);
        assert_eq!(h, alias_handle((h.0 & 0xFFFF) as usize));
    }
}

#[test]
fn loaded_references_wait_for_the_host_to_load_them_again() {
    let (mut a, _) = runtime();
    a.start_new_game().expect("startup");
    a.run_ops(1_000_000);
    a.reference_loaded(gid(LEVER));
    a.run_ops(1_000_000);
    call(
        &mut a,
        obj(LEVER, "LeverScript"),
        "RegisterForUpdate",
        vec![Value::Float(0.1)],
    );
    let snap = a.snapshot();
    assert_eq!(snap.loaded, vec![gid(LEVER)]);
    let (mut b, _) = runtime();
    b.restore(&snap);
    assert!(!b.is_reference_loaded(gid(LEVER)));
    b.advance_time(Duration::from_secs(1), false, 0.0);
    b.run_ops(100_000);
    let msgs = |rt: &mut Runtime| format!("{:?}", rt.take_messages());
    assert!(
        !msgs(&mut b).contains("lever update"),
        "paused while unloaded"
    );
    let loaded = b.reference_loaded(gid(LEVER));
    assert_eq!(loaded.newly_attached, 0, "scripts came with the save");
    b.run_ops(100_000);
    assert!(msgs(&mut b).contains("lever update"));
}

trait AsObj {
    fn as_obj(&self) -> ObjRef;
}

impl AsObj for Value {
    fn as_obj(&self) -> ObjRef {
        match self {
            Value::Object(o) => o.clone(),
            _ => panic!("not an object"),
        }
    }
}

/// A damaged save's counter of made references stops at its end.
#[test]
fn a_counter_at_its_highest_does_not_overflow() {
    let (mut a, _) = runtime();
    let mut snap = a.snapshot();
    snap.created_refs = u32::MAX;
    a.restore(&snap);
    assert!(a.place_at(gid(MARKER_BASE), gid(MARKER), 1).is_some());
}

#[test]
fn temporary_references_are_left_out_of_saves_and_deleted_ones_go() {
    let (mut a, _) = runtime();
    a.start_new_game().expect("startup");
    a.run_ops(1_000_000);
    let summon = a
        .place_temporary(gid(BOSS_NPC), gid(MARKER))
        .expect("temporary");
    assert!(a.is_temporary(summon));
    a.set_actor_value(summon, "Health", 40.0);
    a.add_item(summon, gid(LEVER_BASE), 2);
    a.set_dressed(summon);
    a.edit_controls(|c| {
        c.restrained.insert(summon);
    });
    let kept = a
        .place_at(gid(MARKER_BASE), gid(MARKER), 1)
        .expect("placed");
    let snap = a.snapshot();
    assert!(snap.refs.iter().any(|r| r.id == kept));
    assert!(snap.refs.iter().all(|r| r.id != summon));
    assert!(snap.actor_values.iter().all(|v| v.id != summon));
    assert!(snap.inventories.iter().all(|i| i.holder != summon));
    assert!(snap.controls.restrained.is_empty());
    assert!(snap.followers.dressed.is_empty());
    // Its id is counted: a later game never gives it again.
    assert!(snap.created_refs >= summon.local_id());
    let (b, _) = runtime();
    let mut b = b;
    b.restore(&snap);
    assert!(b.base_of(summon).is_none());

    // Deleted: it and what was kept for it go, and saves stay small.
    assert!(a.delete_reference(summon));
    assert!(a.base_of(summon).is_none());
    assert!(!a.is_temporary(summon));
    assert!(a.dressed_actors().is_empty());
    assert_eq!(a.snapshot(), snap);
    a.edit_controls(|c| {
        assert!(c.restrained.is_empty());
        c.restrained.insert(kept);
    });
    assert!(a.delete_reference(kept));
    let after = a.snapshot();
    assert!(after.refs.iter().all(|r| r.id != kept));
    assert!(after.controls.restrained.is_empty());
    // Records and the player stay.
    assert!(!a.delete_reference(gid(LEVER)));
    let player = a.player();
    assert!(!a.delete_reference(player));
    let next = a
        .place_at(gid(MARKER_BASE), gid(MARKER), 1)
        .expect("placed");
    assert!(next.local_id() > kept.local_id().max(summon.local_id()));
}

/// A head cut off a corpse stays off: the flag is in the snapshot, the
/// living are never beheaded, and a revived actor has its head back.
#[test]
fn a_beheaded_corpse_stays_beheaded() {
    use common::social::*;
    let world = common::social::world();
    let (mut a, _) = runtime_over(world.clone());
    a.start_new_game().expect("startup");
    a.run_ops(1_000_000);
    assert!(!a.is_beheaded(gid(GUARD)));
    assert!(a.note_beheaded(gid(GUARD)));
    assert!(!a.note_beheaded(gid(GUARD)), "once");
    assert!(a.is_beheaded(gid(GUARD)));
    assert!(!a.note_beheaded(gid(STATIC_REF)), "not an actor");
    // Still alive: the save has nothing of it.
    let snap = a.snapshot();
    assert!(snap.refs.iter().all(|r| !r.beheaded));
    let (mut b, _) = runtime_over(world.clone());
    b.restore(&snap);
    assert!(!b.is_beheaded(gid(GUARD)));
    // Dead: the save keeps it.
    assert!(a.kill_outright(gid(GUARD), None));
    let (b, _, snap) = reload(&mut a, world);
    assert!(b.is_dead(gid(GUARD)) && b.is_beheaded(gid(GUARD)));
    assert_eq!(snap.refs.iter().filter(|r| r.beheaded).count(), 1);
    assert!(!b.is_beheaded(gid(PAL)));
    // Resurrected: its head is back.
    call(&mut a, obj(GUARD, "Actor"), "Resurrect", vec![]);
    assert!(!a.is_dead(gid(GUARD)) && !a.is_beheaded(gid(GUARD)));
    // A hostile snapshot cannot behead the living.
    let mut hostile = snap.clone();
    for r in &mut hostile.refs {
        r.dead = false;
        r.beheaded = true;
    }
    let (mut c, _) = runtime_over(common::social::world());
    c.restore(&hostile);
    assert!(!c.is_beheaded(gid(GUARD)));
}
