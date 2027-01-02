//! Saves round-trip every piece of runtime state through bytes, survive
//! load-order changes and resume exactly where they were made.

use crate::common;

use std::sync::Arc;
use std::time::Duration;

use common::*;
use sky_esp::testutil::tes4;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, SnapDest, StackStatus, Value};
use sky_runtime::{Runtime, form_handle};
use sky_save::{PlayerState, SaveGame, SaveInfo, Space};
use sky_world::World;

fn obj(local: u32, class: &str) -> ObjRef {
    ObjRef::new(form_handle(gid(local)), class)
}

fn val(local: u32, class: &str) -> Value {
    Value::Object(obj(local, class))
}

/// The common plugin's game, a few frames in, with quest work, globals,
/// moved references, timers and waiting stacks.
fn quest_game() -> Runtime {
    let (mut rt, _) = runtime();
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    assert!(rt.set_stage(gid(START_QUEST), 10));
    let quest = obj(START_QUEST, "Quest");
    call(
        &mut rt,
        quest.clone(),
        "SetObjectiveCompleted",
        vec![Value::Int(10), Value::Bool(true)],
    );
    // Hidden again: that it was shown is kept.
    call(
        &mut rt,
        quest.clone(),
        "SetObjectiveDisplayed",
        vec![Value::Int(10), Value::Bool(false)],
    );
    call(&mut rt, quest, "SetActive", vec![Value::Bool(true)]);
    call(
        &mut rt,
        obj(GLOB, "GlobalVariable"),
        "SetValue",
        vec![Value::Float(7.5)],
    );
    call(
        &mut rt,
        obj(LEVER, "ObjectReference"),
        "SetPosition",
        vec![Value::Float(1.0), Value::Float(2.0), Value::Float(3.0)],
    );
    call(
        &mut rt,
        obj(BARE_LEVER, "ObjectReference"),
        "Disable",
        vec![Value::Bool(false)],
    );
    let lever = obj(LEVER, "LeverScript");
    call(
        &mut rt,
        lever.clone(),
        "RegisterForUpdate",
        vec![Value::Float(1.0)],
    );
    call(
        &mut rt,
        lever,
        "RegisterForSingleUpdateGameTime",
        vec![Value::Float(0.6)],
    );
    call_static(&mut rt, "Debug", "OpenUserLog", vec![Value::from("mine")]);
    call_static(
        &mut rt,
        "Utility",
        "RandomInt",
        vec![Value::Int(0), Value::Int(100)],
    );
    rt.vm_mut()
        .call_static("Utility", "Wait", vec![Value::Float(2.0)])
        .expect("link");
    rt.vm_mut()
        .call_static("Utility", "WaitGameTime", vec![Value::Float(1.0)])
        .expect("link");
    rt.run_ops(1000);
    rt.advance_time(Duration::from_millis(700), false, 0.1);
    rt.run_ops(100_000);
    rt
}

/// The social plugin's game with actor, reference and list changes.
fn social_game() -> Runtime {
    use common::social::*;
    let (mut rt, _) = runtime_over(common::social::world());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    let guard = || obj(GUARD, "Actor");
    call(
        &mut rt,
        guard(),
        "SetFactionRank",
        vec![val(FACT_B, "Faction"), Value::Int(3)],
    );
    call(
        &mut rt,
        guard(),
        "RemoveFromFaction",
        vec![val(FACT_A, "Faction")],
    );
    call(
        &mut rt,
        guard(),
        "AddSpell",
        vec![val(OTHER_SPELL, "Spell"), Value::Bool(false)],
    );
    call(&mut rt, guard(), "AddPerk", vec![val(PERK, "Perk")]);
    call(
        &mut rt,
        guard(),
        "SetCrimeFaction",
        vec![val(FACT_C, "Faction")],
    );
    call(&mut rt, guard(), "EvaluatePackage", vec![]);
    call(&mut rt, obj(PAL, "Actor"), "Kill", vec![Value::None]);
    call(
        &mut rt,
        obj(FACT_A, "Faction"),
        "SetEnemy",
        vec![
            val(FACT_C, "Faction"),
            Value::Bool(false),
            Value::Bool(false),
        ],
    );
    call(
        &mut rt,
        obj(HERO_NPC, "ActorBase"),
        "SetEssential",
        vec![Value::Bool(false)],
    );
    rt.package_changed(gid(GUARD), None, Some(gid(SPELL)));
    call(
        &mut rt,
        obj(LOCKED_DOOR, "ObjectReference"),
        "Lock",
        vec![Value::Bool(false)],
    );
    call(
        &mut rt,
        obj(PLAIN_DOOR, "ObjectReference"),
        "SetOpen",
        vec![Value::Bool(true)],
    );
    call(
        &mut rt,
        obj(STATIC_REF, "ObjectReference"),
        "SetDestroyed",
        vec![Value::Bool(true)],
    );
    call(
        &mut rt,
        obj(CHEST, "ObjectReference"),
        "BlockActivation",
        vec![Value::Bool(true)],
    );
    call(
        &mut rt,
        obj(CHEST, "ObjectReference"),
        "SetNoFavorAllowed",
        vec![Value::Bool(true)],
    );
    call(
        &mut rt,
        guard(),
        "IgnoreFriendlyHits",
        vec![Value::Bool(true)],
    );
    rt.set_reference_placement(gid(STATIC_REF), [5.0, 6.0, 7.0], [0.1, 0.2, 0.3]);
    rt.set_player_placement([10.0, 20.0, 30.0], [0.0, 0.0, 1.5]);
    call(
        &mut rt,
        obj(FLST, "FormList"),
        "AddForm",
        vec![val(SPELL, "Spell")],
    );
    call(
        &mut rt,
        obj(LVLI, "LeveledItem"),
        "AddForm",
        vec![val(SPELL, "Spell"), Value::Int(3), Value::Int(2)],
    );
    call(
        &mut rt,
        obj(LCTN, "Location"),
        "SetKeywordData",
        vec![val(KW, "Keyword"), Value::Float(4.0)],
    );
    let watched = obj(WATCHED, "WatchScript");
    call(&mut rt, watched.clone(), "RegisterForSleep", vec![]);
    call(
        &mut rt,
        watched,
        "AddInventoryEventFilter",
        vec![val(SPELL, "Spell")],
    );
    rt
}

fn save_of(rt: &mut Runtime) -> SaveGame {
    SaveGame {
        info: SaveInfo {
            description: "test".into(),
            game_days: 3.25,
            saved_at: 1_700_000_000,
            plugins: Vec::new(),
            place: "Whiterun".into(),
            level: 12,
            name: "Ashe".into(),
            ..Default::default()
        },
        player: Some(PlayerState {
            space: Space::Interior(gid(0x900)),
            position: [1.0, -2.0, 3.5],
            yaw: 1.25,
            pitch: -0.5,
            flying: false,
            drawn: true,
            third_person: true,
        }),
        runtime: rt.snapshot(),
        world: Default::default(),
    }
}

/// Writes, reads back, checks nothing was lost, restores into a fresh
/// runtime over `world` and checks both go on alike.
fn round_trip(mut rt: Runtime, world: Arc<World<'static>>) {
    let save = save_of(&mut rt);
    let bytes = sky_save::write(&save, world.load_order());
    let (back, report) = sky_save::read(&bytes, world.load_order()).expect("read");
    assert_eq!(report, sky_save::ReadReport::default());
    assert_eq!(
        back.runtime, save.runtime,
        "runtime state survives the bytes"
    );
    assert_eq!(back.player, save.player);
    assert_eq!(back.info.description, "test");
    assert_eq!(back.info.game_days, 3.25);
    assert_eq!(back.info.plugins.len(), world.load_order().len());
    let info = sky_save::read_info(&bytes).expect("info");
    assert_eq!(info.game_days, 3.25);
    // What a save list shows of it.
    assert_eq!((info.place.as_str(), info.level), ("Whiterun", 12));
    assert_eq!(info.name, "Ashe");

    let (mut copy, _) = runtime_over(world);
    let r = copy.restore(&back.runtime);
    assert_eq!(
        r.vm.stacks_dropped + r.vm.instances_dropped + r.refs_dropped,
        0
    );
    assert_eq!(copy.snapshot(), save.runtime);
    rt.take_messages();
    for _ in 0..8 {
        for x in [&mut rt, &mut copy] {
            x.advance_time(Duration::from_millis(500), false, 0.25);
            x.run_ops(100_000);
        }
        assert_eq!(rt.take_messages(), copy.take_messages());
    }
    assert_eq!(rt.snapshot(), copy.snapshot());
}

#[test]
fn quests_globals_timers_and_stacks_round_trip() {
    let game = quest_game();
    let log = &game.quest(gid(START_QUEST)).expect("state").log;
    assert!(log.ends_with(&[(10, 0)]), "{log:?}");
    round_trip(game, world());
}

/// A call whose result goes into a parent's variable is saved with that
/// destination.
#[test]
fn a_parents_variable_as_a_waiting_destination_round_trips() {
    let mut rt = quest_game();
    let mut save = save_of(&mut rt);
    let stack = save.runtime.vm.stacks.first_mut().expect("a waiting stack");
    stack.pending = Some(SnapDest::Inherited(1, 2));
    let bytes = sky_save::write(&save, world().load_order());
    let (back, _) = sky_save::read(&bytes, world().load_order()).expect("read");
    assert_eq!(back.runtime.vm.stacks, save.runtime.vm.stacks);
}

#[test]
fn actors_references_and_lists_round_trip() {
    round_trip(social_game(), common::social::world());
}

/// Actor values, a downed actor and who fights whom survive a save; the
/// scripts' combat requests and the factions they changed are not redone.
#[test]
fn actor_values_and_combat_round_trip() {
    use common::social::*;
    let mut rt = social_game();
    let player = rt.player();
    rt.damage_actor_value(gid(GUARD), "Health", 25.0);
    rt.damage_actor_value(gid(GUARD), "Stamina", 10.0);
    call(
        &mut rt,
        obj(GUARD, "Actor"),
        "ModActorValue",
        vec![Value::from("OneHanded"), Value::Float(5.0)],
    );
    rt.set_combat_target(gid(GUARD), Some(player));
    // Hero is essential: at 0 health it is down.
    rt.damage_actor_value(gid(HERO), "Health", 10_000.0);
    call(
        &mut rt,
        obj(GUARD, "Actor"),
        "StartCombat",
        vec![val(HERO, "Actor")],
    );
    let snap = rt.snapshot();
    let guard = snap
        .actor_values
        .iter()
        .find(|a| a.id == gid(GUARD))
        .expect("the guard's values");
    assert!(
        guard
            .values
            .iter()
            .any(|(n, s)| n == "health" && s.damage == -25.0)
    );
    assert!(
        guard
            .values
            .iter()
            .any(|(n, s)| n == "onehanded" && s.permanent == 5.0)
    );
    assert_eq!(snap.combat_targets, [(gid(GUARD), player)]);
    let hero_down = rt.is_bleeding_out(gid(HERO));
    // A script holds it down; that is kept too.
    call(
        &mut rt,
        obj(HERO, "Actor"),
        "SetNoBleedoutRecovery",
        vec![Value::Bool(true)],
    );
    assert!(rt.no_bleedout_recovery(gid(HERO)));

    let world = common::social::world();
    let save = save_of(&mut rt);
    let bytes = sky_save::write(&save, world.load_order());
    let (back, _) = sky_save::read(&bytes, world.load_order()).expect("read");
    assert_eq!(back.runtime.actor_values, save.runtime.actor_values);
    assert_eq!(back.runtime.combat_targets, save.runtime.combat_targets);
    let (mut copy, _) = runtime_over(world);
    copy.restore(&back.runtime);
    for name in ["Health", "Stamina", "OneHanded"] {
        assert_eq!(
            copy.actor_value(gid(GUARD), name),
            rt.actor_value(gid(GUARD), name),
            "{name}"
        );
    }
    assert_eq!(copy.combat_target(gid(GUARD)), Some(player));
    assert_eq!(copy.is_bleeding_out(gid(HERO)), hero_down);
    assert!(copy.no_bleedout_recovery(gid(HERO)), "held down");
    assert!(
        copy.take_combat_requests().is_empty(),
        "requests are not saved"
    );
    // The faction the script took away stays away (not seeded again).
    assert_eq!(
        copy.actor_factions(gid(GUARD)),
        rt.actor_factions(gid(GUARD))
    );
    assert!(
        !copy
            .actor_factions(gid(GUARD))
            .iter()
            .any(|f| f.0 == gid(FACT_A))
    );
    round_trip(rt, common::social::world());
}

/// The player's items and what it has equipped, and items given to
/// another reference, survive a save; a save from before the section
/// loads with none, and one with two of it is refused.
#[test]
fn inventories_round_trip() {
    use common::social::*;
    let mut rt = social_game();
    let player = rt.player();
    rt.add_item(player, gid(SPELL), 3);
    rt.add_item(player, gid(OTHER_SPELL), 1);
    rt.set_equipped(player, gid(OTHER_SPELL), true);
    rt.add_item(gid(GUARD), gid(SPELL), 2);
    // Two of them stolen, moved to the player: still stolen.
    rt.transfer_stolen(gid(GUARD), player, gid(SPELL), 2);
    rt.add_item(gid(GUARD), gid(SPELL), 2);
    rt.set_item_seed(99);
    let world = common::social::world();
    let mut save = save_of(&mut rt);
    assert_eq!(save.runtime.inventories.len(), 2);
    assert_eq!(rt.inventory(player).stolen_count(gid(SPELL)), 2);
    save.runtime.items.filled = vec![gid(GUARD)];
    save.runtime.items.held = vec![(gid(LEVER), player)];
    save.runtime.items.stacks = vec![(gid(MARKER), 3, 1)];
    let bytes = sky_save::write(&save, world.load_order());
    let (back, _) = sky_save::read(&bytes, world.load_order()).expect("read");
    assert_eq!(back.runtime.inventories, save.runtime.inventories);
    assert_eq!(back.runtime.items, save.runtime.items);
    assert_eq!(back.runtime.items.seed, 99);
    let (mut copy, _) = runtime_over(Arc::clone(&world));
    copy.restore(&back.runtime);
    assert_eq!(copy.inventory(player), rt.inventory(player));
    assert_eq!(copy.item_count(gid(GUARD), gid(SPELL)), 2);

    let names: Vec<&str> = world
        .load_order()
        .plugins()
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    let old = sky_save::write_without(&save, &names, &[*b"INVT"]);
    let (back, report) = sky_save::read(&old, world.load_order()).expect("an older save");
    assert!(back.runtime.inventories.is_empty());
    assert!(report.unknown_sections.is_empty());
    let twice = sky_save::write_with_section_copies(&save, &names, &[(*b"INVT", 2)]);
    assert!(matches!(
        sky_save::read(&twice, world.load_order()),
        Err(sky_save::Error::Corrupt(_))
    ));
    round_trip(rt, world);
}

/// What was said in dialogue survives a save: say-once responses with
/// their hour, added topics and the actors talked with.
#[test]
fn dialogue_state_round_trips() {
    let mut rt = social_game();
    let world = common::social::world();
    let mut save = save_of(&mut rt);
    save.runtime.dialogue_said = vec![(gid(MARKER), 0.0), (gid(LEVER), 26.5)];
    save.runtime.dialogue_added = vec![gid(MARKER)];
    save.runtime.dialogue_talked = vec![gid(common::social::GUARD)];
    let bytes = sky_save::write(&save, world.load_order());
    let (back, report) = sky_save::read(&bytes, world.load_order()).expect("read");
    assert!(report.unknown_sections.is_empty(), "{report:?}");
    assert_eq!(back.runtime.dialogue_said, save.runtime.dialogue_said);
    assert_eq!(back.runtime.dialogue_added, save.runtime.dialogue_added);
    assert_eq!(back.runtime.dialogue_talked, save.runtime.dialogue_talked);
    let (mut copy, _) = runtime_over(world);
    copy.restore(&back.runtime);
    assert!(copy.dialogue_said(gid(LEVER)));
    assert_eq!(copy.snapshot().dialogue_said, save.runtime.dialogue_said);
}

/// A save without `DLOG` (an older build's) loads: nothing was said,
/// and the rest of the save is there.
#[test]
fn a_save_without_dialogue_loads() {
    let mut rt = social_game();
    let world = common::social::world();
    let mut save = save_of(&mut rt);
    save.runtime.dialogue_said = vec![(gid(LEVER), 26.5)];
    save.runtime.dialogue_talked = vec![gid(common::social::GUARD)];
    let names: Vec<&str> = world
        .load_order()
        .plugins()
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    let full = sky_save::write_without(&save, &names, &[]);
    assert_eq!(full, sky_save::write(&save, world.load_order()));
    let bytes = sky_save::write_without(&save, &names, &[*b"DLOG"]);
    assert!(bytes.len() < full.len());
    let (back, report) = sky_save::read(&bytes, world.load_order()).expect("read");
    assert!(report.unknown_sections.is_empty(), "{report:?}");
    assert!(back.runtime.dialogue_said.is_empty());
    assert!(back.runtime.dialogue_talked.is_empty());
    let mut expected = save.runtime.clone();
    expected.dialogue_said.clear();
    expected.dialogue_talked.clear();
    assert_eq!(back.runtime, expected);
    let (mut copy, _) = runtime_over(world.clone());
    copy.restore(&back.runtime);
    assert!(!copy.dialogue_said(gid(LEVER)));

    // Two `DLOG` sections are refused, as two `SKY_` are.
    let two = sky_save::write_with_section_copies(&save, &names, &[(*b"DLOG", 2)]);
    assert!(matches!(
        sky_save::read(&two, world.load_order()),
        Err(sky_save::Error::Corrupt(_))
    ));
}

/// A save without `AVAL` (an older build's) loads; the actor values are
/// made from the records again.
#[test]
fn a_save_without_actor_values_loads() {
    let mut rt = social_game();
    rt.damage_actor_value(gid(common::social::GUARD), "Health", 25.0);
    let mut save = save_of(&mut rt);
    save.runtime.actor_values.clear();
    save.runtime.combat_targets.clear();
    let world = common::social::world();
    let bytes = sky_save::write(&save, world.load_order());
    let (back, _) = sky_save::read(&bytes, world.load_order()).expect("read");
    assert!(back.runtime.actor_values.is_empty());
    let (mut copy, _) = runtime_over(world);
    copy.restore(&back.runtime);
    assert_eq!(
        copy.actor_value(gid(common::social::GUARD), "Health"),
        Some(f32::from(common::social::GUARD_HEALTH))
    );
}

#[test]
fn created_references_round_trip() {
    let (mut rt, _) = runtime_over(common::fills::world());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    let snap = rt.snapshot();
    assert!(snap.created_refs > 0);
    round_trip(rt, common::fills::world());
}

fn extra_plugin() -> Vec<u8> {
    tes4(0x1, 0, &[], None)
}

#[test]
fn forms_follow_their_plugin_to_a_new_load_order_position() {
    let mut rt = quest_game();
    let save = save_of(&mut rt);
    let bytes = sky_save::write(&save, world().load_order());
    // Now an unrelated master loads first: Test.esm moves to position 1.
    let moved = world_of(vec![("Extra.esm", extra_plugin()), ("Test.esm", plugin())]);
    assert_eq!(moved.load_order().index_of("Test.esm"), Some(1));
    let (back, report) = sky_save::read(&bytes, moved.load_order()).expect("read");
    assert!(report.missing_plugins.is_empty());
    let at = |local| GlobalFormId::new(1, local);
    assert!(
        back.runtime
            .quests
            .iter()
            .any(|(q, _)| *q == at(START_QUEST))
    );
    assert_eq!(
        back.player.map(|p| p.space),
        Some(Space::Interior(at(0x900)))
    );

    let (mut copy, _) = runtime_over(moved);
    let r = copy.restore(&back.runtime);
    assert_eq!(
        r.vm.stacks_dropped + r.refs_dropped + r.globals_dropped,
        0,
        "{r:?}"
    );
    let q = copy.quest(at(START_QUEST)).expect("quest");
    assert!(q.running && q.stage == 10 && q.objectives[&10].completed);
    assert!(q.objectives[&10].shown && !q.objectives[&10].displayed);
    assert_eq!(copy.global(at(GLOB)), Some(7.5));
    assert_eq!(copy.position(at(LEVER)), Some([1.0, 2.0, 3.0]));
    assert!(copy.is_disabled(at(BARE_LEVER)));
    // The scripts carry on in the new position: the lever's update fires.
    copy.take_messages();
    copy.advance_time(Duration::from_secs(2), false, 1.0);
    copy.run_ops(100_000);
    let msgs = format!("{:?}", copy.take_messages());
    assert!(msgs.contains("lever update"), "{msgs}");
    // The VM sees the lever under its new id.
    assert!(
        copy.vm()
            .get_variable(form_handle(at(LEVER)), "LeverScript", "::Power_var")
            .is_some()
    );
}

#[test]
fn light_plugin_forms_follow_their_plugin_and_impossible_ids_are_reported() {
    let world = || world_of(vec![("Test.esm", plugin()), ("Light.esp", light_plugin())]);
    let light_quest = GlobalFormId::new(1, 0x800);
    let (mut rt, _) = runtime_over(world());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    assert!(rt.start_quest(light_quest));
    rt.run_ops(1_000_000);
    let mut save = save_of(&mut rt);
    round_trip(rt, world());
    // Another light plugin now loads first: Light.esp moves to 2.
    let other = world_of(vec![
        ("Test.esm", plugin()),
        ("Other.esp", tes4(0x200, 0, &[], None)),
        ("Light.esp", light_plugin()),
    ]);
    let bytes = sky_save::write(&save, world().load_order());
    let (back, report) = sky_save::read(&bytes, other.load_order()).expect("read");
    assert_eq!(report, sky_save::ReadReport::default());
    let moved = GlobalFormId::new(2, 0x800);
    assert!(back.runtime.quests.iter().any(|(q, _)| *q == moved));
    let (mut copy, _) = runtime_over(other);
    copy.restore(&back.runtime);
    assert!(copy.quest(moved).expect("quest").running);
    // A form id a light plugin cannot have (it was a full plugin when
    // saved) is dropped and reported, not looked up.
    save.runtime.started_once.push(GlobalFormId::new(1, 0x1000));
    let bytes = sky_save::write(&save, world().load_order());
    let (back, report) = sky_save::read(&bytes, world().load_order()).expect("read");
    assert_eq!(report.out_of_range_forms, 1);
    assert!(
        !back
            .runtime
            .started_once
            .contains(&GlobalFormId::new(1, 0x1000))
    );
}

#[test]
fn a_missing_plugin_drops_its_forms_without_failing() {
    let mut rt = quest_game();
    let save = save_of(&mut rt);
    let mut plugins: Vec<&str> = vec!["Test.esm"];
    plugins.push("Gone.esp");
    // Pretend the save also used a plugin at position 1 that is gone,
    // holding a reference the quest state points at.
    let mut s = save.clone();
    s.runtime.globals.push((GlobalFormId::new(1, 0x800), 1.0));
    s.runtime.started_once.push(GlobalFormId::new(1, 0xD00));
    let bytes = sky_save::write_with_plugins(&s, &plugins);
    let (back, report) = sky_save::read(&bytes, world().load_order()).expect("read");
    assert_eq!(report.missing_plugins, vec!["Gone.esp".to_owned()]);
    assert_eq!(report.dropped_forms, 2);
    assert_eq!(back.runtime, save.runtime);
}

#[test]
fn a_save_without_its_master_loads_empty_but_safely() {
    let mut rt = quest_game();
    let bytes = sky_save::write(&save_of(&mut rt), world().load_order());
    let other = world_of(vec![("Extra.esm", extra_plugin())]);
    let (back, report) = sky_save::read(&bytes, other.load_order()).expect("read");
    assert_eq!(report.missing_plugins, vec!["Test.esm".to_owned()]);
    assert!(report.dropped_forms > 0);
    assert!(back.player.is_none());
    let (mut copy, _) = runtime_over(other);
    copy.restore(&back.runtime);
    copy.advance_time(Duration::from_secs(5), false, 2.0);
    copy.run_ops(1_000_000);
}

fn sound_world() -> Arc<World<'static>> {
    use sky_esp::testutil::{group, record, sub, zstr};
    let mut f = tes4(0, 0, &["Test.esm"], None);
    let soun = sub(b"EDID", &zstr("Chime"));
    f.extend(group(*b"SOUN", 0, &record(b"SOUN", 0, 0x0100_0800, &soun)));
    world_of(vec![("Test.esm", plugin()), ("Sounds.esp", f)])
}

/// A save made while a `PlayAndWait` waits; the sound's play.
fn waiting_on_a_sound() -> (Runtime, sky_papyrus::StackId, Arc<World<'static>>) {
    let sounds = sound_world();
    let (mut rt, _) = runtime_over(sounds.clone());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    let sound = ObjRef::new(form_handle(GlobalFormId::new(1, 0x800)), "Sound");
    let marker = val(MARKER, "ObjectReference");
    let id = rt.vm_mut().call_method(sound, "PlayAndWait", vec![marker]);
    rt.run_ops(1000);
    assert_eq!(rt.vm().stack_status(id), Some(StackStatus::Suspended));
    (rt, id, sounds)
}

#[test]
fn a_suspended_play_and_wait_plays_again_after_a_load_and_waits_for_the_end() {
    let (mut rt, id, sounds) = waiting_on_a_sound();
    let bytes = sky_save::write(&save_of(&mut rt), sounds.load_order());
    let (back, _) = sky_save::read(&bytes, sounds.load_order()).expect("read");
    assert_eq!(back.runtime.sound_waiting.len(), 1);
    assert_eq!(back.runtime.sound_plays.len(), 1);
    let (mut copy, _) = runtime_over(sounds);
    copy.restore(&back.runtime);
    assert_eq!(copy.vm().stack_status(id), Some(StackStatus::Suspended));
    // The sound plays again, and the wait goes on until it ends.
    let requests = copy.take_sound_requests();
    let instance = back.runtime.sound_plays[0].instance;
    assert_eq!(
        requests,
        vec![sky_runtime::SoundRequest::Play {
            instance,
            sound: GlobalFormId::new(1, 0x800),
            source: Some(gid(MARKER)),
        }]
    );
    copy.run_ops(1000);
    assert_eq!(copy.vm().stack_status(id), Some(StackStatus::Suspended));
    assert!(copy.sound_finished(instance));
    copy.run_ops(1000);
    assert!(matches!(
        copy.vm_mut().take_result(id),
        Some(Value::Bool(true))
    ));
    // Saved again before the host took the play: it is still known.
    let (mut again, _, _) = waiting_on_a_sound();
    let snap = again.snapshot();
    assert_eq!(snap.sound_plays.len(), 1);
}

#[test]
fn a_play_and_wait_from_a_save_without_sounds_returns_after_a_load() {
    let (mut rt, id, sounds) = waiting_on_a_sound();
    let bytes =
        sky_save::write_without(&save_of(&mut rt), &["Test.esm", "Sounds.esp"], &[*b"SOND"]);
    let (back, _) = sky_save::read(&bytes, sounds.load_order()).expect("read");
    assert!(back.runtime.sound_plays.is_empty());
    let (mut copy, _) = runtime_over(sounds);
    copy.restore(&back.runtime);
    assert!(copy.take_sound_requests().is_empty());
    copy.run_ops(1000);
    assert!(matches!(
        copy.vm_mut().take_result(id),
        Some(Value::Bool(true))
    ));
}

fn weather_plugin() -> Vec<u8> {
    use sky_esp::testutil::{group, record, sub, zstr};
    let wthr = |id: u32, name: &str| {
        let mut body = sub(b"EDID", &zstr(name));
        body.extend(sub(b"DATA", &[0u8; 19]));
        record(b"WTHR", 0, id, &body)
    };
    let mut w = wthr(0x0100_0800, "TestClear");
    w.extend(wthr(0x0100_0801, "TestRain"));
    let mut f = tes4(0, 0, &["Test.esm"], None);
    f.extend(group(*b"WTHR", 0, &w));
    f
}

#[test]
fn the_weather_mid_transition_round_trips() {
    let files = || vec![("Test.esm", plugin()), ("Sky.esp", weather_plugin())];
    let world = world_of(files());
    let (mut rt, _) = runtime_over(world.clone());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    let (clear, rain) = (GlobalFormId::new(1, 0x800), GlobalFormId::new(1, 0x801));
    let mut state = sky_runtime::WeatherState::default();
    state.force_active(clear, false);
    state.set_active(rain, true, true);
    state.advance_transition(0.5, 125, 16.0);
    rt.set_weather_state(state);
    assert!(state.in_transition() && state.transition > 0.0);

    let save = save_of(&mut rt);
    let bytes = sky_save::write(&save, world.load_order());
    let (back, report) = sky_save::read(&bytes, world.load_order()).expect("read");
    assert_eq!(report, sky_save::ReadReport::default());
    assert_eq!(back.runtime.weather, state);
    round_trip(rt, world.clone());

    // The weathers follow their plugin to another load-order position.
    let mut moved = files();
    moved.insert(1, ("Extra.esp", extra_plugin()));
    let moved = world_of(moved);
    let (back, _) = sky_save::read(&bytes, moved.load_order()).expect("read");
    assert_eq!(
        back.runtime.weather.current,
        Some(GlobalFormId::new(2, 0x801))
    );
    assert_eq!(
        back.runtime.weather.outgoing,
        Some(GlobalFormId::new(2, 0x800))
    );
    assert_eq!(back.runtime.weather.transition, state.transition);

    // Without their plugin the weather is gone and the transition over.
    let bare = world_of(vec![("Test.esm", plugin())]);
    let (back, report) = sky_save::read(&bytes, bare.load_order()).expect("read");
    assert!(report.dropped_forms >= 2);
    let w = back.runtime.weather;
    assert_eq!((w.current, w.outgoing, w.transition), (None, None, 1.0));
    assert!(!w.overridden && !w.accelerated);
}

#[test]
fn a_save_without_the_sky_section_loads_and_two_are_refused() {
    let files = || vec![("Test.esm", plugin()), ("Sky.esp", weather_plugin())];
    let world = world_of(files());
    let (mut rt, _) = runtime_over(world.clone());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    let mut state = sky_runtime::WeatherState::default();
    state.force_active(GlobalFormId::new(1, 0x800), true);
    rt.set_weather_state(state);
    let save = save_of(&mut rt);
    let names: Vec<&str> = world
        .load_order()
        .plugins()
        .iter()
        .map(|p| p.name.as_str())
        .collect();

    let none = sky_save::write_with_sky_sections(&save, &names, 0);
    let (back, report) = sky_save::read(&none, world.load_order()).expect("read");
    assert_eq!(report, sky_save::ReadReport::default());
    assert_eq!(back.runtime.weather, sky_runtime::WeatherState::default());

    let two = sky_save::write_with_sky_sections(&save, &names, 2);
    assert!(matches!(
        sky_save::read(&two, world.load_order()),
        Err(sky_save::Error::Corrupt(_))
    ));
}

#[test]
fn a_weather_state_that_makes_no_sense_is_put_right_on_load() {
    let files = || vec![("Test.esm", plugin()), ("Sky.esp", weather_plugin())];
    let world = world_of(files());
    let (mut rt, _) = runtime_over(world.clone());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    let (clear, rain) = (GlobalFormId::new(1, 0x800), GlobalFormId::new(1, 0x801));
    let read = |rt: &mut Runtime| {
        let bytes = sky_save::write(&save_of(rt), world.load_order());
        sky_save::read(&bytes, world.load_order()).expect("read").0
    };

    // Not-a-number: the transition is over.
    let mut state = sky_runtime::WeatherState::default();
    state.force_active(clear, false);
    state.set_active(rain, false, false);
    state.transition = f32::NAN;
    state.hours_to_change = f32::INFINITY;
    rt.set_weather_state(state);
    let w = read(&mut rt).runtime.weather;
    assert_eq!(
        (w.current, w.outgoing, w.transition),
        (Some(rain), None, 1.0)
    );
    assert_eq!(w.hours_to_change, 0.0);

    // A form that is not a weather, held by an override: restoring drops
    // it, or the game would be stuck without a weather.
    let mut state = sky_runtime::WeatherState::default();
    state.force_active(gid(GLOB), true);
    rt.set_weather_state(state);
    let back = read(&mut rt);
    let (mut copy, _) = runtime_over(world.clone());
    copy.restore(&back.runtime);
    let w = copy.weather_state();
    assert_eq!((w.current, w.overridden), (None, false));

    // An outgoing form that is not a weather ends the fade.
    let mut state = sky_runtime::WeatherState::default();
    state.force_active(gid(GLOB), false);
    state.set_active(rain, true, false);
    state.transition = 0.5;
    rt.set_weather_state(state);
    let back = read(&mut rt);
    let (mut copy, _) = runtime_over(world.clone());
    copy.restore(&back.runtime);
    let w = copy.weather_state();
    assert_eq!(
        (w.current, w.outgoing, w.transition),
        (Some(rain), None, 1.0)
    );
    assert!(w.overridden);
}

/// A world with the social plugin and the synthetic magic plugin, whose
/// scripted effect runs `MagicProbe`.
fn magic_game() -> (Runtime, Arc<World<'static>>, impl Fn() -> Runtime) {
    use sky_papyrus::testutil::Script;
    use sky_papyrus::{MemoryLog, MemorySource};
    let script = vmad(&[("MagicProbe", vec![])]);
    let world = world_of(vec![
        ("Social.esm", common::social::plugin()),
        (
            "Magic.esp",
            sky_world::magic_fixture::magic_plugin(Some(&script)),
        ),
    ]);
    let fresh = {
        let world = Arc::clone(&world);
        move || {
            let mut src = MemorySource::default();
            for s in library().iter().chain(game_scripts().iter()) {
                src.insert(s.name(), s.build());
            }
            let probe = Script::new("MagicProbe").extends("ActiveMagicEffect").func(
                "",
                "OnEffectFinish",
                event(&trace("effect finish")).params(&[("t", "Actor"), ("c", "Actor")]),
            );
            src.insert(probe.name(), probe.build());
            Runtime::new(Arc::clone(&world), src, MemoryLog::default())
        }
    };
    let mut rt = fresh();
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    (rt, world, fresh)
}

/// The effects on actors, their script objects, the spells in hands,
/// weapon charges and poisons survive a save; a save from before the
/// section loads with none, and one with two of it is refused.
#[test]
fn magic_round_trips() {
    use common::social::*;
    use sky_runtime::magic::{Cast, HAND_RIGHT};
    use sky_world::magic_fixture as fx;
    let mg = |local: u32| GlobalFormId::new(1, local);
    let (mut rt, world, fresh) = magic_game();
    let (player, npc) = (rt.player(), gid(GUARD));
    for (spell, target) in [
        (fx::WEAKNESS, npc),
        (fx::BURNING, npc),
        (fx::SCRIPTED, npc),
        (fx::OAKFLESH, player),
    ] {
        let item = rt.magic_item(mg(spell)).expect("a spell");
        rt.apply_magic(Cast {
            item: &item,
            target,
            caster: Some(player),
            seconds: None,
            splash: false,
        });
    }
    assert!(rt.add_spell(npc, mg(fx::FROST_ABILITY)));
    assert!(rt.add_spell(player, mg(fx::FLAMES)));
    assert!(rt.equip_spell(player, HAND_RIGHT, Some(mg(fx::FLAMES))));
    rt.add_item(player, mg(0x999), 1);
    assert!(rt.use_charge(player, mg(0x999), 100.0, 30.0));
    assert!(rt.poison_weapon(player, mg(fx::PARALYSIS_POISON)));
    rt.tick_magic(1.0);
    rt.run_ops(1_000_000);

    let save = save_of(&mut rt);
    assert_eq!(save.runtime.magic.effects.len(), 2);
    assert!(
        save.runtime.attached.iter().any(|(h, _)| matches!(
            sky_runtime::handle_target(*h),
            sky_runtime::Target::Effect(_)
        )),
        "the scripted effect's object is saved"
    );
    let bytes = sky_save::write(&save, world.load_order());
    let (back, report) = sky_save::read(&bytes, world.load_order()).expect("read");
    assert_eq!(report, sky_save::ReadReport::default());
    assert_eq!(back.runtime, save.runtime);

    let mut copy = fresh();
    copy.restore(&back.runtime);
    assert_eq!(copy.snapshot(), save.runtime);
    assert_eq!(copy.active_effects(npc), rt.active_effects(npc));
    assert_eq!(copy.actor_value(npc, "FireResist"), Some(-50.0));
    assert_eq!(copy.actor_value(npc, "FrostResist"), Some(50.0));
    assert_eq!(copy.actor_value(player, "DamageResist"), Some(40.0));
    assert_eq!(
        copy.equipped_spell(player, HAND_RIGHT),
        Some(mg(fx::FLAMES))
    );
    assert_eq!(copy.weapon_charge(player, mg(0x999), 100.0), 70.0);
    // Both go on alike: the burning, then the script's end.
    rt.take_messages();
    for _ in 0..8 {
        for x in [&mut rt, &mut copy] {
            x.advance_time(Duration::from_millis(1000), false, 0.0);
            x.tick_magic(1.0);
            x.run_ops(100_000);
        }
        assert_eq!(rt.take_messages(), copy.take_messages());
        assert_eq!(
            rt.actor_value(npc, "Health"),
            copy.actor_value(npc, "Health")
        );
    }
    assert!(!copy.has_magic_effect(npc, mg(fx::SCRIPT_EFFECT)));
    assert_eq!(rt.snapshot(), copy.snapshot());

    let names: Vec<&str> = world
        .load_order()
        .plugins()
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    let old = sky_save::write_without(&save, &names, &[*b"MAGI"]);
    let (back, report) = sky_save::read(&old, world.load_order()).expect("an older save");
    assert_eq!(back.runtime.magic, Default::default());
    assert!(report.unknown_sections.is_empty());
    // Restored, nothing is on anyone and no modifier is left behind
    // (the object of the effect that is gone is dropped in time).
    let mut copy = fresh();
    copy.restore(&back.runtime);
    assert!(copy.active_effects(npc).is_empty());
    assert_eq!(copy.actor_value(npc, "FireResist"), Some(0.0));
    assert_eq!(copy.actor_value(player, "DamageResist"), Some(0.0));
    let attached = copy.attached_handles().len();
    copy.advance_time(Duration::from_secs(60), false, 0.0);
    copy.run_ops(100_000);
    assert_eq!(copy.attached_handles().len(), attached - 1);

    let twice = sky_save::write_with_section_copies(&save, &names, &[(*b"MAGI", 2)]);
    assert!(matches!(
        sky_save::read(&twice, world.load_order()),
        Err(sky_save::Error::Corrupt(_))
    ));

    // Without the magic plugin its effects are gone, and so are their
    // modifiers; the save still loads.
    let social = common::social::world();
    let (back, report) = sky_save::read(&bytes, social.load_order()).expect("fewer plugins");
    assert!(report.dropped_forms > 0);
    assert!(back.runtime.magic.effects.is_empty());
    let (mut copy, _) = runtime_over(Arc::clone(&social));
    copy.restore(&back.runtime);
    assert_eq!(copy.actor_value(npc, "FireResist"), Some(0.0));
}

/// The player's perks, its bounties and the crimes behind them survive a
/// save; a save from before the section loads with no bounty, one with
/// two of it is refused, and without the perk plugin both are gone.
#[test]
fn perks_and_crime_round_trip() {
    use common::social::*;
    use sky_runtime::crime::{Bounty, CrimeKind};
    use sky_world::perk_fixture as px;
    let pk = |local: u32| GlobalFormId::new(1, local);
    let world = world_of(vec![
        ("Social.esm", common::social::plugin()),
        ("Perks.esp", px::perk_plugin()),
    ]);
    let fresh = || {
        let (mut rt, _) = runtime_over(Arc::clone(&world));
        rt.start_new_game().expect("startup");
        rt
    };
    let mut rt = fresh();
    let (player, guard, pal) = (rt.player(), gid(GUARD), gid(PAL));
    let faction = pk(px::CRIME_FACTION);
    rt.add_perk(player, pk(px::ARMSMAN));
    rt.add_perk(guard, pk(px::FROSTY));
    rt.set_crime_faction(pal, Some(faction));
    assert_eq!(
        rt.commit_crime(CrimeKind::Assault, pal, &[pal, guard]),
        Some((faction, 40))
    );
    rt.commit_crime(CrimeKind::Trespass, pal, &[guard]);
    rt.resist_arrest(pal);
    rt.note_assaulted(pal);
    rt.take_crime_events();
    let save = SaveGame {
        info: SaveInfo::default(),
        player: None,
        runtime: rt.snapshot(),
        world: Default::default(),
    };
    let bytes = sky_save::write(&save, world.load_order());
    let (back, report) = sky_save::read(&bytes, world.load_order()).expect("reads");
    assert!(back.runtime == save.runtime, "the runtime differs");
    assert_eq!(report.dropped_forms, 0);

    let mut copy = fresh();
    copy.restore(&back.runtime);
    assert_eq!(copy.actor_perks(player), vec![pk(px::ARMSMAN)]);
    let sword = [Some(pk(px::SWORD)), None];
    assert_eq!(
        copy.perk_value(player, px::EP_MOD_ATTACK_DAMAGE, 10.0, sword),
        12.0
    );
    assert_eq!(
        copy.actor_value(guard, "FrostResist"),
        rt.actor_value(guard, "FrostResist")
    );
    let owed = Bounty {
        violent: 40,
        nonviolent: 5,
    };
    assert_eq!(copy.crime_gold(faction), owed);
    assert!(copy.resists_arrest(faction) && copy.was_assaulted(pal));
    // The crimes still come off with their witnesses.
    assert!(copy.kill(guard, Some(player)));
    assert_eq!(copy.crime_gold(faction).nonviolent, 0);
    assert_eq!(copy.crime_gold(faction).violent, 40);

    let names: Vec<&str> = world
        .load_order()
        .plugins()
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    let old = sky_save::write_without(&save, &names, &[*b"CRIM"]);
    let (back, report) = sky_save::read(&old, world.load_order()).expect("an older save");
    assert_eq!(back.runtime.crime, Default::default());
    assert!(report.unknown_sections.is_empty());
    let mut copy = fresh();
    copy.mod_crime_gold(faction, 7, false);
    copy.restore(&back.runtime);
    assert_eq!(copy.crime_gold(faction), Bounty::default());
    let twice = sky_save::write_with_section_copies(&save, &names, &[(*b"CRIM", 2)]);
    assert!(matches!(
        sky_save::read(&twice, world.load_order()),
        Err(sky_save::Error::Corrupt(_))
    ));

    // Without the perk plugin the perks and the faction's bounty are
    // gone; the save still loads.
    let social = common::social::world();
    let (back, report) = sky_save::read(&bytes, social.load_order()).expect("fewer plugins");
    assert!(report.dropped_forms > 0);
    assert!(back.runtime.crime.bounties.is_empty());
    assert!(back.runtime.crime.crimes.is_empty());
    let (mut copy, _) = runtime_over(Arc::clone(&social));
    copy.restore(&back.runtime);
    assert!(copy.actor_perks(player).is_empty());
    assert!(copy.bounties().is_empty());
}

/// When each vendor chest was last filled and the player's skill
/// experience survive a save; a save from before the section loads
/// with every chest to fill and no experience, one with two of it is
/// refused.
#[test]
fn barter_state_round_trips() {
    use sky_runtime::barter::SPEECH;
    use sky_world::barter_fixture::*;
    let world = world_of(vec![("Barter.esm", barter_plugin())]);
    let fresh = || {
        let (mut rt, _) = runtime_over(Arc::clone(&world));
        rt.start_new_game().expect("startup");
        rt.add_to_faction(bid(MERCHANT_REF), bid(MERCHANT_FACTION));
        rt
    };
    let mut rt = fresh();
    let player = rt.player();
    let vendor = rt.vendor_of(bid(MERCHANT_REF)).expect("a vendor");
    rt.advance_time(Duration::ZERO, false, 12.0);
    rt.stock_vendor(&vendor);
    rt.advance_skill(player, SPEECH, 50.0);
    let save = SaveGame {
        info: SaveInfo::default(),
        player: None,
        runtime: rt.snapshot(),
        world: Default::default(),
    };
    assert_eq!(save.runtime.barter.restocked, [(bid(MERCHANT_CHEST), 0.5)]);
    let bytes = sky_save::write(&save, world.load_order());
    let (back, report) = sky_save::read(&bytes, world.load_order()).expect("reads");
    assert!(back.runtime == save.runtime, "the runtime differs");
    assert_eq!(report.dropped_forms, 0);
    let mut copy = fresh();
    copy.restore(&back.runtime);
    assert_eq!(copy.skill_xp(SPEECH), rt.skill_xp(SPEECH));

    let names = ["Barter.esm"];
    let old = sky_save::write_without(&save, &names, &[*b"BRTR"]);
    let (back, report) = sky_save::read(&old, world.load_order()).expect("an older save");
    assert_eq!(back.runtime.barter, Default::default());
    assert!(report.unknown_sections.is_empty());
    let twice = sky_save::write_with_section_copies(&save, &names, &[(*b"BRTR", 2)]);
    assert!(matches!(
        sky_save::read(&twice, world.load_order()),
        Err(sky_save::Error::Corrupt(_))
    ));
}

/// The player's level, experience, perk points and the levels kept
/// survive a save; a save from before the section loads at level 1, one
/// with two of it is refused.
#[test]
fn progression_round_trips() {
    use sky_world::barter_fixture::*;
    let world = world_of(vec![("Barter.esm", barter_plugin())]);
    let fresh = || {
        let (mut rt, _) = runtime_over(Arc::clone(&world));
        rt.start_new_game().expect("startup");
        rt
    };
    let mut rt = fresh();
    rt.set_player_level(8);
    rt.add_player_xp(30.0);
    rt.set_perk_points(4);
    // Two trainings this level and a skill made legendary.
    let me = rt.player();
    rt.set_actor_value(me, "marksman", 15.0);
    rt.add_item(me, bid(GOLD), 10_000);
    rt.train(bid(ARCHERY_TRAINER_REF)).expect("trains");
    rt.train(bid(ARCHERY_TRAINER_REF)).expect("trains");
    rt.set_actor_value(me, "speechcraft", 100.0);
    rt.make_legendary("speechcraft").expect("legendary");
    assert_eq!(world.reference_level(bid(MERCHANT_REF)), 8);
    let save = SaveGame {
        info: SaveInfo::default(),
        player: None,
        runtime: rt.snapshot(),
        world: Default::default(),
    };
    let bytes = sky_save::write(&save, world.load_order());
    let (back, _) = sky_save::read(&bytes, world.load_order()).expect("reads");
    assert_eq!(back.runtime.progression, save.runtime.progression);
    assert_eq!(back.runtime.progression.trained, 2);
    assert_eq!(back.runtime.progression.legendary[11], 1);
    let mut copy = fresh();
    assert_eq!(copy.player_level(), 1);
    copy.restore(&back.runtime);
    assert_eq!((copy.player_level(), copy.perk_points()), (8, 4));
    assert_eq!(copy.trained_this_level(), 2);
    assert_eq!(copy.legendary_count("speechcraft"), 1);
    copy.attach_leveling();
    assert_eq!(world.leveling().kept(bid(MERCHANT_REF)), Some(8));

    let names = ["Barter.esm"];
    let old = sky_save::write_without(&save, &names, &[*b"PROG"]);
    let (back, report) = sky_save::read(&old, world.load_order()).expect("an older save");
    assert_eq!(back.runtime.progression, Default::default());
    assert_eq!(back.runtime.progression.level, 1);
    assert!(report.unknown_sections.is_empty());
    let twice = sky_save::write_with_section_copies(&save, &names, &[(*b"PROG", 2)]);
    assert!(matches!(
        sky_save::read(&twice, world.load_order()),
        Err(sky_save::Error::Corrupt(_))
    ));
}

/// The strain on the pick in hand, the locks the player picked and who
/// caught it pickpocketing survive a save; a save from before the
/// section loads with a new pick and nothing remembered, one with two
/// of it is refused.
#[test]
fn thievery_round_trips() {
    use sky_runtime::lockpicking::LockpickSnapshot;
    use sky_runtime::pickpocket::PickpocketSnapshot;
    use sky_world::item_fixture::*;
    let world = world_of(vec![("Items.esm", items_plugin())]);
    let mut save = SaveGame::default();
    save.runtime.lockpicking = LockpickSnapshot {
        health: 0.5,
        picked: vec![iid(ROOM_CHEST)],
    };
    save.runtime.pickpocket = PickpocketSnapshot {
        caught: vec![(iid(ROOM_NPC), 3.5)],
    };
    let bytes = sky_save::write(&save, world.load_order());
    let (back, report) = sky_save::read(&bytes, world.load_order()).expect("reads");
    assert_eq!(back.runtime.lockpicking, save.runtime.lockpicking);
    assert_eq!(back.runtime.pickpocket, save.runtime.pickpocket);
    assert_eq!(report.dropped_forms, 0);

    let names = ["Items.esm"];
    let old = sky_save::write_without(&save, &names, &[*b"THIF"]);
    let (back, report) = sky_save::read(&old, world.load_order()).expect("an older save");
    assert_eq!(back.runtime.lockpicking, LockpickSnapshot::default());
    assert_eq!(back.runtime.lockpicking.health, 1.0, "a new pick");
    assert_eq!(back.runtime.pickpocket, PickpocketSnapshot::default());
    assert!(report.unknown_sections.is_empty());
    let twice = sky_save::write_with_section_copies(&save, &names, &[(*b"THIF", 2)]);
    assert!(matches!(
        sky_save::read(&twice, world.load_order()),
        Err(sky_save::Error::Corrupt(_))
    ));
}

/// What the player learned and made crafting survives a save; a save
/// from before the section loads knowing nothing, one with two of it is
/// refused, and what a gone plugin named goes.
#[test]
fn crafting_round_trips() {
    use sky_runtime::CREATED_PLUGIN;
    use sky_runtime::crafting::*;
    use sky_world::item_fixture::*;
    let world = world_of(vec![("Items.esm", items_plugin())]);
    let made = |n: u32| GlobalFormId::new(CREATED_PLUGIN, n);
    let effect = |e: u32| CreatedEffect {
        effect: iid(e),
        magnitude: 10.0,
        area: 0,
        duration: 30,
    };
    let mut save = SaveGame::default();
    save.runtime.crafting = CraftingSnapshot {
        known_effects: vec![(iid(APPLE), 0b0101)],
        known_enchantments: vec![iid(GEM)],
        potions: vec![CreatedPotion {
            id: made(5),
            poison: true,
            name_effect: iid(GEM),
            value: 40,
            effects: vec![effect(GEM)],
        }],
        enchantments: vec![CreatedEnchantment {
            id: made(6),
            weapon: true,
            effects: vec![effect(GEM)],
            cost: 12.5,
            charge: 1000,
        }],
        items: vec![CreatedItem {
            id: made(7),
            base: iid(SWORD),
            enchantment: made(6),
            charge: 1000,
            name: "Blade of Woe".into(),
            value: 300,
        }],
        tempered: vec![(iid(ROOM_NPC), iid(SWORD), vec![4, 2])],
        copies: vec![(
            iid(ROOM_NPC),
            iid(SWORD),
            vec![
                sky_runtime::ItemCopy::default(),
                sky_runtime::ItemCopy {
                    quality: 4,
                    used: 30.0,
                },
            ],
        )],
        worn: vec![(iid(ROOM_NPC), vec![made(6)])],
    };
    let bytes = sky_save::write(&save, world.load_order());
    let (back, report) = sky_save::read(&bytes, world.load_order()).expect("reads");
    assert_eq!(back.runtime.crafting, save.runtime.crafting);
    assert_eq!(report.dropped_forms, 0);

    let names = ["Items.esm"];
    let old = sky_save::write_without(&save, &names, &[*b"CRFT"]);
    let (back, report) = sky_save::read(&old, world.load_order()).expect("an older save");
    assert_eq!(back.runtime.crafting, CraftingSnapshot::default());
    assert!(report.unknown_sections.is_empty());
    let twice = sky_save::write_with_section_copies(&save, &names, &[(*b"CRFT", 2)]);
    assert!(matches!(
        sky_save::read(&twice, world.load_order()),
        Err(sky_save::Error::Corrupt(_))
    ));
    // Under a load order without the plugin, what it named goes.
    let other = world_of(vec![("Other.esm", tes4(1, 0, &[], None))]);
    let bytes = sky_save::write_with_plugins(&save, &names);
    let (back, report) = sky_save::read(&bytes, other.load_order()).expect("reads");
    let c = back.runtime.crafting;
    assert!(c.known_effects.is_empty() && c.known_enchantments.is_empty());
    assert!(c.potions.is_empty(), "its only effect is gone");
    assert!(c.enchantments.is_empty(), "its only effect is gone");
    assert!(c.items.is_empty(), "its base is gone");
    assert!(c.tempered.is_empty());
    assert!(report.dropped_forms > 0);
}

/// The books the player read survive a save; a save from before the
/// section loads with none read, one with two of it is refused, and a
/// book of a plugin no longer loaded is dropped.
#[test]
fn books_read_round_trip() {
    use sky_runtime::books::BooksSnapshot;
    use sky_world::item_fixture::*;
    let world = world_of(vec![("Items.esm", items_plugin())]);
    let mut save = SaveGame::default();
    save.runtime.books = BooksSnapshot {
        read: vec![iid(BOOK), iid(SKILL_BOOK)],
    };
    let bytes = sky_save::write(&save, world.load_order());
    let (back, report) = sky_save::read(&bytes, world.load_order()).expect("reads");
    assert_eq!(back.runtime.books, save.runtime.books);
    assert_eq!(report.dropped_forms, 0);

    let names = ["Items.esm"];
    let old = sky_save::write_without(&save, &names, &[*b"BOOK"]);
    let (back, report) = sky_save::read(&old, world.load_order()).expect("an older save");
    assert_eq!(back.runtime.books, BooksSnapshot::default());
    assert!(report.unknown_sections.is_empty());
    let twice = sky_save::write_with_section_copies(&save, &names, &[(*b"BOOK", 2)]);
    assert!(matches!(
        sky_save::read(&twice, world.load_order()),
        Err(sky_save::Error::Corrupt(_))
    ));
    // Saved with another plugin's book: that one is dropped on load.
    let mut other = save.clone();
    other
        .runtime
        .books
        .read
        .push(sky_loadorder::GlobalFormId::new(1, 0x800));
    let bytes = sky_save::write_with_plugins(&other, &["Items.esm", "Gone.esp"]);
    let (back, report) = sky_save::read(&bytes, world.load_order()).expect("reads");
    assert_eq!(back.runtime.books, save.runtime.books);
    assert_eq!(report.dropped_forms, 1);
}

/// Favourites and their keys survive a save; a save from before the
/// section loads with none, a hostile one is refused, and one of a plugin
/// no longer loaded is dropped with its key.
#[test]
fn favorites_round_trip() {
    use sky_runtime::favorites::{Favorite, FavoritesSnapshot, MAX_FAVORITES};
    use sky_world::item_fixture::*;
    let world = world_of(vec![("Items.esm", items_plugin())]);
    let fav = |form, hotkey| Favorite { form, hotkey };
    let mut save = SaveGame::default();
    save.runtime.favorites = FavoritesSnapshot {
        entries: vec![fav(iid(POTION), Some(7)), fav(iid(SWORD), None)],
    };
    save.runtime.favorites.entries.sort_by_key(|e| e.form);
    let names = ["Items.esm"];
    let read = |bytes: &[u8]| sky_save::read(bytes, world.load_order());
    let (back, report) = read(&sky_save::write(&save, world.load_order())).expect("reads");
    assert_eq!(back.runtime.favorites, save.runtime.favorites);
    assert_eq!(report.dropped_forms, 0);

    let old = sky_save::write_without(&save, &names, &[*b"FAVS"]);
    let (back, report) = read(&old).expect("an older save");
    assert_eq!(back.runtime.favorites, FavoritesSnapshot::default());
    assert!(report.unknown_sections.is_empty());

    let refused = |entries: Vec<Favorite>| {
        let mut bad = SaveGame::default();
        bad.runtime.favorites = FavoritesSnapshot { entries };
        let bytes = sky_save::write_with_plugins(&bad, &names);
        matches!(read(&bytes), Err(sky_save::Error::Corrupt(_)))
    };
    let at = |n: u32| sky_loadorder::GlobalFormId::new(0, 0x800 + n);
    assert!(refused(vec![fav(at(1), None), fav(at(1), None)]), "twice");
    assert!(refused(vec![fav(at(1), Some(8))]), "no such key");
    assert!(refused(vec![fav(at(1), Some(254))]), "no such key");
    assert!(
        refused(vec![fav(at(1), Some(2)), fav(at(2), Some(2))]),
        "a key twice"
    );
    assert!(refused(
        (0..=MAX_FAVORITES as u32)
            .map(|n| fav(at(n), None))
            .collect()
    ));
    // 200 favourites, and a form no record has, load.
    assert!(!refused((0..200).map(|n| fav(at(n), None)).collect()));

    let mut other = save.clone();
    other
        .runtime
        .favorites
        .entries
        .push(fav(sky_loadorder::GlobalFormId::new(1, 0x800), Some(1)));
    let bytes = sky_save::write_with_plugins(&other, &["Items.esm", "Gone.esp"]);
    let (back, report) = read(&bytes).expect("reads");
    assert_eq!(back.runtime.favorites, save.runtime.favorites);
    assert_eq!(report.dropped_forms, 1);
}

/// Changed markers survive a save; a save from before the section loads
/// with none, a hostile one is refused, and one of a plugin no longer
/// loaded is dropped.
#[test]
fn map_markers_round_trip() {
    use sky_runtime::markers::{MAX_MARKERS, MarkerSnapshot};
    use sky_world::item_fixture::*;
    let world = world_of(vec![("Items.esm", items_plugin())]);
    let mut save = SaveGame::default();
    save.runtime.markers = MarkerSnapshot {
        entries: vec![(iid(POTION), 1), (iid(SWORD), 3)],
        travel_off: true,
    };
    save.runtime.markers.entries.sort_by_key(|e| e.0);
    let names = ["Items.esm"];
    let read = |bytes: &[u8]| sky_save::read(bytes, world.load_order());
    let (back, report) = read(&sky_save::write(&save, world.load_order())).expect("reads");
    assert_eq!(back.runtime.markers, save.runtime.markers);
    assert_eq!(report.dropped_forms, 0);

    let old = sky_save::write_without(&save, &names, &[*b"MARK"]);
    let (back, report) = read(&old).expect("an older save");
    assert_eq!(back.runtime.markers, MarkerSnapshot::default());
    assert!(report.unknown_sections.is_empty());

    let refused = |entries: Vec<(sky_loadorder::GlobalFormId, u8)>| {
        let mut bad = SaveGame::default();
        bad.runtime.markers = MarkerSnapshot {
            entries,
            travel_off: false,
        };
        let bytes = sky_save::write_with_plugins(&bad, &names);
        matches!(read(&bytes), Err(sky_save::Error::Corrupt(_)))
    };
    let at = |n: u32| sky_loadorder::GlobalFormId::new(0, 0x800 + n);
    assert!(refused(vec![(at(1), 1), (at(1), 3)]), "twice");
    assert!(refused(vec![(at(1), 4)]), "unknown flag");
    assert!(refused(
        (0..=MAX_MARKERS as u32).map(|n| (at(n), 0)).collect()
    ));

    let mut other = save.clone();
    other
        .runtime
        .markers
        .entries
        .push((sky_loadorder::GlobalFormId::new(1, 0x800), 3));
    let bytes = sky_save::write_with_plugins(&other, &["Items.esm", "Gone.esp"]);
    let (back, report) = read(&bytes).expect("reads");
    assert_eq!(back.runtime.markers, save.runtime.markers);
    assert_eq!(report.dropped_forms, 1);
}

#[test]
fn a_play_animation_and_wait_returns_false_after_a_load() {
    let world = world_of(vec![("Test.esm", plugin())]);
    let (mut rt, _) = runtime_over(world.clone());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt.set_animation_graph(
        gid(BOSS),
        Some(Arc::new(sky_runtime::AnimationGraph::new([
            "attackStart",
            "attackStop",
        ]))),
    );
    let id = rt.vm_mut().call_method(
        ObjRef::new(form_handle(gid(BOSS)), "Actor"),
        "PlayAnimationAndWait",
        vec![Value::from("attackStart"), Value::from("attackStop")],
    );
    rt.run_ops(1000);
    assert_eq!(rt.vm().stack_status(id), Some(StackStatus::Suspended));
    let bytes = sky_save::write(&save_of(&mut rt), world.load_order());
    let (back, _) = sky_save::read(&bytes, world.load_order()).expect("read");
    assert_eq!(back.runtime.anim_waiting, [id.0]);
    let (mut copy, _) = runtime_over(world);
    copy.restore(&back.runtime);
    copy.run_ops(1000);
    assert!(matches!(
        copy.vm_mut().take_result(id),
        Some(Value::Bool(false))
    ));
}

#[test]
fn a_say_waiting_for_its_line_goes_on_after_a_load() {
    let world = world_of(vec![("Test.esm", plugin())]);
    let (mut rt, _) = runtime_over(world.clone());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    // Any form stands in for the topic: the host was never asked for the
    // line, so the call is still waiting when the game is saved.
    let id = rt.vm_mut().call_method(
        ObjRef::new(form_handle(gid(BOSS)), "Actor"),
        "Say",
        vec![
            Value::Object(ObjRef::new(form_handle(gid(BOSS)), "Topic")),
            Value::None,
            Value::Bool(false),
        ],
    );
    rt.run_ops(1000);
    assert_eq!(rt.vm().stack_status(id), Some(StackStatus::Suspended));
    let bytes = sky_save::write(&save_of(&mut rt), world.load_order());
    let (back, _) = sky_save::read(&bytes, world.load_order()).expect("read");
    assert_eq!(back.runtime.say_waiting, [id.0]);
    let (mut copy, _) = runtime_over(world);
    copy.restore(&back.runtime);
    copy.run_ops(1000);
    assert!(matches!(copy.vm_mut().take_result(id), Some(Value::None)));
}

/// The scenes that play survive a save; a save from before the section
/// loads with none playing, one with two of it is refused, and a scene of
/// a plugin that is gone is dropped.
#[test]
fn playing_scenes_round_trip() {
    use sky_runtime::scenes::{PlayingSnapshot, SceneSnapshot};
    use sky_world::item_fixture::*;
    let world = world_of(vec![("Items.esm", items_plugin())]);
    let mut save = SaveGame::default();
    let (a, b) = (iid(ROOM_NPC), iid(ROOM_CHEST));
    let playing = |scene| PlayingSnapshot {
        scene,
        began: true,
        phase: 2,
        begun: false,
        done: vec![0, 1],
        timers: vec![(3, 1.5)],
        after: vec![11, u64::MAX],
        without: vec![0, 7],
        asked: vec![(3, false), (4, true)],
    };
    save.runtime.scenes = SceneSnapshot {
        playing: vec![playing(a.min(b)), playing(a.max(b))],
        starting: vec![a.max(b), a.min(b)],
    };
    let bytes = sky_save::write(&save, world.load_order());
    let (back, report) = sky_save::read(&bytes, world.load_order()).expect("reads");
    assert_eq!(back.runtime.scenes, save.runtime.scenes);
    assert_eq!(report.dropped_forms, 0);

    // The answers without actors left out, and neither of the two tails,
    // as in a save of before the answers.
    for p in &mut save.runtime.scenes.playing {
        p.without.clear();
    }
    let read = |save: &SaveGame| {
        let bytes = sky_save::write(save, world.load_order());
        let (back, _) = sky_save::read(&bytes, world.load_order()).expect("reads");
        back.runtime.scenes
    };
    assert_eq!(read(&save), save.runtime.scenes);
    for p in &mut save.runtime.scenes.playing {
        p.asked.clear();
    }
    assert_eq!(read(&save), save.runtime.scenes);

    let names = ["Items.esm"];
    let old = sky_save::write_without(&save, &names, &[*b"SCNE"]);
    let (back, report) = sky_save::read(&old, world.load_order()).expect("an older save");
    assert_eq!(back.runtime.scenes, SceneSnapshot::default());
    assert!(report.unknown_sections.is_empty());
    let twice = sky_save::write_with_section_copies(&save, &names, &[(*b"SCNE", 2)]);
    assert!(matches!(
        sky_save::read(&twice, world.load_order()),
        Err(sky_save::Error::Corrupt(_))
    ));
}

/// What the story manager remembers survives a save; a save from before
/// the section loads with nothing remembered, one with two of it is
/// refused, and the entries of a plugin that is gone are dropped.
#[test]
fn the_story_managers_memory_round_trips() {
    use sky_runtime::story::{StoryEvent, StorySnapshot};
    use sky_world::item_fixture::*;
    let world = world_of(vec![("Items.esm", items_plugin())]);
    let (a, b) = (iid(ROOM_NPC), iid(ROOM_CHEST));
    let (lo, hi) = (a.min(b), a.max(b));
    let event = StoryEvent {
        kind: *b"ADIA",
        refs: [Some(a), Some(b)],
        locations: [None, Some(a)],
        keyword: Some(b),
        form: None,
        values: [3, -4],
    };
    let mut save = SaveGame::default();
    save.runtime.story = StorySnapshot {
        started: vec![(lo, 10.5), (hi, 99.0)],
        rounds: vec![(lo, vec![lo, hi])],
        events: vec![(hi, event)],
    };
    let bytes = sky_save::write(&save, world.load_order());
    let (back, report) = sky_save::read(&bytes, world.load_order()).expect("reads");
    assert_eq!(back.runtime.story, save.runtime.story);
    assert_eq!(report.dropped_forms, 0);

    let names = ["Items.esm"];
    let old = sky_save::write_without(&save, &names, &[*b"STMG"]);
    let (back, report) = sky_save::read(&old, world.load_order()).expect("an older save");
    assert_eq!(back.runtime.story, StorySnapshot::default());
    assert!(report.unknown_sections.is_empty());
    let twice = sky_save::write_with_section_copies(&save, &names, &[(*b"STMG", 2)]);
    assert!(matches!(
        sky_save::read(&twice, world.load_order()),
        Err(sky_save::Error::Corrupt(_))
    ));
}

/// Scenes of two plugins load in order when the plugins were reordered
/// since the save.
#[test]
fn playing_scenes_of_reordered_plugins_load_sorted() {
    use sky_runtime::scenes::{PlayingSnapshot, SceneSnapshot};
    let playing = |scene| PlayingSnapshot {
        scene,
        began: true,
        phase: 0,
        begun: true,
        done: Vec::new(),
        timers: Vec::new(),
        after: Vec::new(),
        without: Vec::new(),
        asked: Vec::new(),
    };
    let mut save = SaveGame::default();
    save.runtime.scenes = SceneSnapshot {
        playing: vec![
            playing(GlobalFormId::new(0, 0x800)),
            playing(GlobalFormId::new(1, 0x800)),
        ],
        ..Default::default()
    };
    let bytes = sky_save::write_with_plugins(&save, &["A.esm", "B.esm"]);
    let swapped = world_of(vec![
        ("B.esm", tes4(1, 0, &[], None)),
        ("A.esm", tes4(1, 0, &[], None)),
    ]);
    let (back, report) = sky_save::read(&bytes, swapped.load_order()).expect("reads");
    let scenes: Vec<_> = back
        .runtime
        .scenes
        .playing
        .iter()
        .map(|p| p.scene)
        .collect();
    assert_eq!(
        scenes,
        vec![GlobalFormId::new(0, 0x800), GlobalFormId::new(1, 0x800)]
    );
    assert_eq!(report.dropped_forms, 0);
}

/// Who the player bribed and intimidated survives a save; a save from
/// before the section loads with no one marked, one with two of it is
/// refused.
#[test]
fn speech_marks_round_trip() {
    use sky_runtime::speech::SpeechSnapshot;
    use sky_world::item_fixture::*;
    let world = world_of(vec![("Items.esm", items_plugin())]);
    let mut save = SaveGame::default();
    let (a, b) = (iid(ROOM_NPC), iid(ROOM_CHEST));
    save.runtime.speech = SpeechSnapshot {
        bribed: vec![a.min(b), a.max(b)],
        intimidated: vec![a],
    };
    let bytes = sky_save::write(&save, world.load_order());
    let (back, report) = sky_save::read(&bytes, world.load_order()).expect("reads");
    assert_eq!(back.runtime.speech, save.runtime.speech);
    assert_eq!(report.dropped_forms, 0);

    let names = ["Items.esm"];
    let old = sky_save::write_without(&save, &names, &[*b"SPCH"]);
    let (back, report) = sky_save::read(&old, world.load_order()).expect("an older save");
    assert_eq!(back.runtime.speech, SpeechSnapshot::default());
    assert!(report.unknown_sections.is_empty());
    let twice = sky_save::write_with_section_copies(&save, &names, &[(*b"SPCH", 2)]);
    assert!(matches!(
        sky_save::read(&twice, world.load_order()),
        Err(sky_save::Error::Corrupt(_))
    ));
}

/// Summons round trip with the game's state; a save from before the
/// section loads with none, one with two copies of it is refused.
#[test]
fn summons_round_trip_and_an_older_save_has_none() {
    use sky_world::item_fixture::*;
    let world = world_of(vec![("Items.esm", items_plugin())]);
    let mut save = SaveGame::default();
    let made = |n: u32| sky_loadorder::GlobalFormId::new(sky_runtime::CREATED_PLUGIN, n);
    save.world.summons = vec![
        sky_save::SummonState {
            creature: made(3),
            caster: iid(ROOM_NPC),
            left: 42.25,
        },
        sky_save::SummonState {
            creature: made(9),
            caster: iid(ROOM_NPC),
            left: 0.5,
        },
    ];
    let bytes = sky_save::write(&save, world.load_order());
    let (back, report) = sky_save::read(&bytes, world.load_order()).expect("reads");
    assert_eq!(back.world.summons, save.world.summons);
    assert_eq!(report.dropped_forms, 0);

    let names = ["Items.esm"];
    let old = sky_save::write_without(&save, &names, &[*b"SUMN"]);
    let (back, report) = sky_save::read(&old, world.load_order()).expect("an older save");
    assert!(back.world.summons.is_empty());
    assert!(report.unknown_sections.is_empty());
    let twice = sky_save::write_with_section_copies(&save, &names, &[(*b"SUMN", 2)]);
    assert!(matches!(
        sky_save::read(&twice, world.load_order()),
        Err(sky_save::Error::Corrupt(_))
    ));
}

/// A cleared lair saved dead and emptied, with its timer, comes back
/// after the load when the timer runs out: the dead actor that respawns
/// stands again and the respawning chest rolls its loot anew. The same
/// save from before this existed (no new section) loads as it did.
#[test]
fn a_respawn_follows_a_save_and_a_load() {
    use sky_runtime::Runtime;
    use sky_world::leveling_fixture::*;
    let world = world_of(vec![("Leveling.esm", leveling_plugin())]);
    let fresh = || {
        let (mut rt, _) = runtime_over(Arc::clone(&world));
        rt.start_new_game().expect("startup");
        rt
    };
    let refs: Vec<_> = [LAIR_BANDIT, LAIR_BOSS, LAIR_CHEST, LAIR_BOX]
        .iter()
        .map(|&r| lid(r))
        .collect();
    let mut rt = fresh();
    rt.set_player_level(10);
    rt.advance_time(Duration::from_millis(16), false, 20.0);
    rt.cell_shown(lid(LAIR));
    for &r in &refs {
        rt.reference_loaded(r);
    }
    rt.fill_inventory(lid(LAIR_CHEST));
    rt.remove_item(lid(LAIR_CHEST), lid(LOOT_LOW), 1);
    assert!(rt.kill(lid(LAIR_BANDIT), None));
    rt.cell_hidden(lid(LAIR), &refs);
    let save = SaveGame {
        info: SaveInfo::default(),
        player: None,
        runtime: rt.snapshot(),
        world: Default::default(),
    };
    let bytes = sky_save::write(&save, world.load_order());
    let (back, report) = sky_save::read(&bytes, world.load_order()).expect("reads");
    assert_eq!(report.dropped_forms, 0);
    assert!(back.runtime == save.runtime, "the runtime differs");

    let mut copy: Runtime = fresh();
    copy.restore(&back.runtime);
    copy.attach_leveling();
    assert!(copy.is_dead(lid(LAIR_BANDIT)));
    assert_eq!(copy.item_count(lid(LAIR_CHEST), lid(LOOT_LOW)), 0);
    world.leveling().set_player_level(25);
    // Left at hour 20; the lair was not cleared (the boss lives): 100.
    copy.advance_time(Duration::from_millis(16), false, 100.0);
    world.cell_assembled(lid(LAIR));
    copy.advance_time(Duration::from_millis(16), false, 0.0);
    assert!(!copy.is_dead(lid(LAIR_BANDIT)));
    assert_eq!(copy.item_count(lid(LAIR_CHEST), lid(LOOT_HIGH)), 1);
}

/// A persistent actor of a worldspace's persistent cell, killed, is dead
/// in the save and the load; it comes back when the grid cell it stands in
/// resets. Nothing new is saved for it.
#[test]
fn a_persistent_actor_respawns_after_a_save_and_a_load() {
    use sky_runtime::Runtime;
    use sky_world::leveling_fixture::*;
    let world = world_of(vec![("Leveling.esm", leveling_plugin())]);
    let fresh = || {
        let (mut rt, _) = runtime_over(Arc::clone(&world));
        rt.start_new_game().expect("startup");
        rt
    };
    let refs = [lid(WILDS_CAMPER), lid(WILDS_WOLF)];
    let mut rt = fresh();
    rt.set_player_level(10);
    rt.advance_time(Duration::from_millis(16), false, 20.0);
    rt.cell_shown(lid(WILDS_HOME));
    for r in refs {
        rt.reference_loaded(r);
        assert!(rt.kill(r, None));
    }
    rt.cell_hidden(lid(WILDS_HOME), &refs);
    let save = SaveGame {
        info: SaveInfo::default(),
        player: None,
        runtime: rt.snapshot(),
        world: Default::default(),
    };
    let bytes = sky_save::write(&save, world.load_order());
    let (back, report) = sky_save::read(&bytes, world.load_order()).expect("reads");
    assert_eq!(report.dropped_forms, 0);
    assert!(back.runtime == save.runtime, "the runtime differs");
    assert_eq!(back.runtime.resets.left, [(lid(WILDS_HOME), 20.0, true)]);

    let mut copy: Runtime = fresh();
    copy.restore(&back.runtime);
    copy.attach_leveling();
    assert!(copy.is_dead(lid(WILDS_WOLF)) && copy.is_dead(lid(WILDS_CAMPER)));
    // Cleared at the save: 300 hours.
    copy.advance_time(Duration::from_millis(16), false, 299.0);
    world.cell_assembled(lid(WILDS_HOME));
    copy.advance_time(Duration::from_millis(16), false, 0.0);
    assert!(copy.is_dead(lid(WILDS_WOLF)), "too soon");
    copy.advance_time(Duration::from_millis(16), false, 1.0);
    world.cell_assembled(lid(WILDS_HOME));
    copy.advance_time(Duration::from_millis(16), false, 0.0);
    assert!(!copy.is_dead(lid(WILDS_WOLF)));
    assert!(!copy.is_dead(lid(WILDS_CAMPER)));
}

/// A beheading is in the save: the corpse is beheaded after the load, a
/// corpse that kept its head still has it, and a save written before the
/// flag existed (its ref flags have no such bit) loads every body whole.
#[test]
fn a_beheaded_corpse_is_beheaded_after_a_save_and_a_load() {
    use sky_runtime::Runtime;
    use sky_world::leveling_fixture::*;
    let world = world_of(vec![("Leveling.esm", leveling_plugin())]);
    let fresh = || {
        let (mut rt, _) = runtime_over(Arc::clone(&world));
        rt.start_new_game().expect("startup");
        rt
    };
    let mut rt = fresh();
    rt.cell_shown(lid(LAIR));
    rt.reference_loaded(lid(LAIR_BANDIT));
    rt.reference_loaded(lid(LAIR_BOSS));
    assert!(rt.note_beheaded(lid(LAIR_BANDIT)));
    assert!(rt.kill_outright(lid(LAIR_BANDIT), None));
    assert!(rt.kill(lid(LAIR_BOSS), None));
    let save = SaveGame {
        info: SaveInfo::default(),
        player: None,
        runtime: rt.snapshot(),
        world: Default::default(),
    };
    let bytes = sky_save::write(&save, world.load_order());
    let (back, report) = sky_save::read(&bytes, world.load_order()).expect("reads");
    assert_eq!(report.dropped_forms, 0);
    assert!(back.runtime == save.runtime, "the runtime differs");
    let mut copy: Runtime = fresh();
    copy.restore(&back.runtime);
    assert!(copy.is_dead(lid(LAIR_BANDIT)) && copy.is_beheaded(lid(LAIR_BANDIT)));
    assert!(copy.is_dead(lid(LAIR_BOSS)) && !copy.is_beheaded(lid(LAIR_BOSS)));

    // The same save without the flag: whole.
    let mut old = save.clone();
    for r in &mut old.runtime.refs {
        r.beheaded = false;
    }
    let bytes = sky_save::write(&old, world.load_order());
    let (back, _) = sky_save::read(&bytes, world.load_order()).expect("reads");
    let mut copy: Runtime = fresh();
    copy.restore(&back.runtime);
    assert!(copy.is_dead(lid(LAIR_BANDIT)) && !copy.is_beheaded(lid(LAIR_BANDIT)));
}

/// Who a script gave a reference to is in the save (a rented room's bed
/// is the player's after a load), and a reference nobody gave has no
/// such bytes.
#[test]
fn a_reference_given_by_script_keeps_its_owner_through_a_save() {
    use sky_world::item_fixture::*;
    let world = world_of(vec![("Items.esm", items_plugin())]);
    let fresh = || {
        let (mut rt, _) = runtime_over(Arc::clone(&world));
        rt.start_new_game().expect("startup");
        for r in [ROOM_SWORD, ROOM_POTION] {
            rt.reference_loaded(iid(r));
        }
        rt.run_ops(1_000_000);
        rt
    };
    let mut rt = fresh();
    let me = rt.player();
    let given = |rt: &mut Runtime, r: u32, to: GlobalFormId| {
        call(
            rt,
            ObjRef::new(form_handle(iid(r)), "ObjectReference"),
            "SetActorOwner",
            vec![Value::Object(ObjRef::new(form_handle(to), "ActorBase"))],
        );
    };
    given(&mut rt, ROOM_POTION, iid(ROOM_NPC));
    let base = sky_runtime::player_base(world.load_order());
    given(&mut rt, ROOM_SWORD, base);
    let save = SaveGame {
        info: SaveInfo::default(),
        player: None,
        runtime: rt.snapshot(),
        world: Default::default(),
    };
    assert_eq!(save.runtime.owners.refs.len(), 2);
    let bytes = sky_save::write(&save, world.load_order());
    let (back, report) = sky_save::read(&bytes, world.load_order()).expect("reads");
    assert_eq!(report.dropped_forms, 0);
    assert!(back.runtime == save.runtime, "the runtime differs");
    let mut copy = fresh();
    assert_eq!(copy.stolen_from(iid(ROOM_POTION), me), None);
    assert!(copy.stolen_from(iid(ROOM_SWORD), me).is_some());
    copy.restore(&back.runtime);
    assert_eq!(copy.stolen_from(iid(ROOM_POTION), me), Some(iid(ROOM_NPC)));
    assert_eq!(copy.stolen_from(iid(ROOM_SWORD), me), None);

    // Nobody gave anything: no reference carries an owner, and the
    // save is what a save without the field was.
    let plain = SaveGame {
        runtime: fresh().snapshot(),
        ..SaveGame::default()
    };
    assert!(plain.runtime.owners.refs.is_empty());
    let bytes = sky_save::write(&plain, world.load_order());
    let (back, _) = sky_save::read(&bytes, world.load_order()).expect("reads");
    assert!(back.runtime == plain.runtime);
}

/// A summon whose time left is beyond what the reader takes (a mod's
/// endless summon, a dual cast's longer one) is written as the longest
/// one: the save loads.
#[test]
fn a_summon_with_too_long_left_is_saved_as_the_longest() {
    use sky_world::item_fixture::*;
    let world = world_of(vec![("Items.esm", items_plugin())]);
    let made = |n: u32| sky_loadorder::GlobalFormId::new(sky_runtime::CREATED_PLUGIN, n);
    let mut save = SaveGame::default();
    let long = |n: u32, left: f32| sky_save::SummonState {
        creature: made(n),
        caster: iid(ROOM_NPC),
        left,
    };
    save.world.summons = vec![
        long(1, 1.0e6),
        long(2, f32::INFINITY),
        long(3, sky_save::MAX_SUMMON_SECONDS),
        long(4, 12.5),
    ];
    let bytes = sky_save::write(&save, world.load_order());
    let (back, _) = sky_save::read(&bytes, world.load_order()).expect("a save it can load");
    let left: Vec<f32> = back.world.summons.iter().map(|s| s.left).collect();
    let max = sky_save::MAX_SUMMON_SECONDS;
    assert_eq!(left, vec![max, max, max, 12.5]);
}

/// A summon whose caster's plugin is gone is kept, with the null form
/// as its caster, so that the game can take its creature (a reference
/// made at play, kept in the runtime's) out of the game.
#[test]
fn a_summon_of_a_missing_plugins_caster_is_kept_without_a_caster() {
    use sky_world::item_fixture::*;
    let world = world_of(vec![("Items.esm", items_plugin())]);
    let made = |n: u32| sky_loadorder::GlobalFormId::new(sky_runtime::CREATED_PLUGIN, n);
    let mut save = SaveGame::default();
    save.world.summons = vec![
        sky_save::SummonState {
            creature: made(5),
            caster: sky_loadorder::GlobalFormId::new(1, 0x800),
            left: 30.0,
        },
        sky_save::SummonState {
            creature: made(6),
            caster: iid(ROOM_NPC),
            left: 9.0,
        },
    ];
    let bytes = sky_save::write_with_plugins(&save, &["Items.esm", "Gone.esp"]);
    let (back, report) = sky_save::read(&bytes, world.load_order()).expect("reads");
    assert_eq!(report.dropped_forms, 1);
    let summons = &back.world.summons;
    assert_eq!(summons.len(), 2, "{summons:?}");
    assert_eq!(summons[0].creature, made(5));
    assert_eq!(summons[0].caster, sky_loadorder::GlobalFormId::NULL);
    assert_eq!(summons[1].caster, iid(ROOM_NPC));
    // A save of that is saved again as it is.
    let again = sky_save::write(&back, world.load_order());
    let (twice, _) = sky_save::read(&again, world.load_order()).expect("reads");
    assert_eq!(twice.world.summons, back.world.summons);
}

/// Flights round trip with the game's state; a save from before the
/// section loads with none, one with two copies of it is refused.
#[test]
fn flights_round_trip_and_an_older_save_has_none() {
    use sky_ai::flight::{Order, Source};
    use sky_ai::{FlierState, FlightMemory, Phase};
    use sky_world::item_fixture::*;
    let world = world_of(vec![("Items.esm", items_plugin())]);
    let mut save = SaveGame::default();
    let state = |phase| FlierState {
        yaw: -2.0,
        pitch: -0.3,
        speed: 900.0,
        phase,
        time: 1.5,
        turning: 0.5,
    };
    save.world.flights = vec![
        FlightMemory {
            reference: iid(ROOM_NPC),
            state: state(Phase::Hovering),
            order: Order::Hover {
                at: glam::Vec3::new(1.0, 2.0, 3.0),
            },
            source: Source::Package,
        },
        FlightMemory {
            reference: iid(ROOM_NPC + 1),
            state: state(Phase::Landing),
            order: Order::Land {
                at: glam::Vec3::new(-5.0, 6.0, 7.0),
                heading: 2.5,
            },
            source: Source::Combat,
        },
        FlightMemory {
            reference: iid(ROOM_NPC + 2),
            state: state(Phase::Grounded),
            order: Order::Stay,
            source: Source::Manual,
        },
    ];
    save.world.flights.sort_by_key(|m| m.reference);
    let bytes = sky_save::write(&save, world.load_order());
    let (back, report) = sky_save::read(&bytes, world.load_order()).expect("reads");
    assert_eq!(back.world.flights, save.world.flights);
    assert_eq!(report.dropped_forms, 0);

    let names = ["Items.esm"];
    let old = sky_save::write_without(&save, &names, &[*b"FLYR"]);
    let (back, report) = sky_save::read(&old, world.load_order()).expect("an older save");
    assert!(back.world.flights.is_empty());
    assert!(report.unknown_sections.is_empty());
    let twice = sky_save::write_with_section_copies(&save, &names, &[(*b"FLYR", 2)]);
    assert!(matches!(
        sky_save::read(&twice, world.load_order()),
        Err(sky_save::Error::Corrupt(_))
    ));
}

#[test]
fn a_teammate_listed_twice_is_refused_and_a_save_without_them_loads() {
    let mut rt = social_game();
    let world = common::social::world();
    let mut save = save_of(&mut rt);
    let names: Vec<&str> = world
        .load_order()
        .plugins()
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    let guard = gid(common::social::GUARD);
    save.runtime.teammates = vec![guard];
    let without = sky_save::write_without(&save, &names, &[*b"TEAM"]);
    let (back, _) = sky_save::read(&without, world.load_order()).expect("read");
    assert!(back.runtime.teammates.is_empty());
    let (mut copy, _) = runtime_over(world.clone());
    copy.restore(&save.runtime);
    assert!(copy.is_player_teammate(guard));
    save.runtime.teammates = vec![guard, guard];
    let twice = sky_save::write(&save, world.load_order());
    assert!(matches!(
        sky_save::read(&twice, world.load_order()),
        Err(sky_save::Error::Corrupt(_))
    ));
}

#[test]
fn the_body_and_head_chosen_round_trip_and_hostile_ones_are_refused() {
    let mut game = quest_game();
    game.set_player_weight(30);
    let part = sky_records::actors::HeadPartType::Hair;
    let hair = sky_runtime::character::Feature::Part(part);
    game.choose_feature(hair, gid(0x900));
    game.choose_feature(sky_runtime::character::Feature::HairColor, gid(0x901));
    let mut save = save_of(&mut game);
    let tint = |layer, value| sky_runtime::character::TintChoice {
        layer,
        color: gid(0x902),
        value,
    };
    save.runtime.character.features.tints = vec![tint(1, 100), tint(9, 0)];
    let w = world();
    let read = |save: &SaveGame| {
        let bytes = sky_save::write(save, w.load_order());
        sky_save::read(&bytes, w.load_order()).map(|(back, _)| back.runtime.character)
    };
    assert_eq!(read(&save).expect("reads"), save.runtime.character);
    assert_eq!(save.runtime.character.features.weight, Some(30));
    // A head part saved twice, or a weight above 100.
    let mut twice = save.clone();
    twice.runtime.character.features.head_parts = vec![gid(0x900); 2];
    assert!(read(&twice).is_err());
    let mut heavy = save.clone();
    heavy.runtime.character.features.weight = Some(101);
    assert!(read(&heavy).is_err());
    // A layer chosen twice, a value above 100, or more than any menu keeps.
    for tints in [
        vec![tint(1, 100), tint(1, 5)],
        vec![tint(1, 101)],
        (0..33).map(|i| tint(i, 1)).collect(),
    ] {
        let mut bad = save.clone();
        bad.runtime.character.features.tints = tints;
        assert!(read(&bad).is_err());
    }
    // The face sliders, with and without tints before them.
    let face = |slider, value| sky_runtime::character::FaceChoice { slider, value };
    save.runtime.character.features.face = vec![face(0, -10), face(17, 10), face(20, 37)];
    assert_eq!(read(&save).expect("reads"), save.runtime.character);
    save.runtime.character.features.tints.clear();
    assert_eq!(read(&save).expect("reads"), save.runtime.character);
    // A slider twice, past its ends, or one no menu has.
    for faces in [
        vec![face(0, 1), face(0, 2)],
        vec![face(0, 11)],
        vec![face(18, -1)],
        vec![face(19, 64)],
        vec![face(21, 0)],
    ] {
        let mut bad = save.clone();
        bad.runtime.character.features.face = faces;
        assert!(read(&bad).is_err());
    }
    // The preset head, with and without the lists before it.
    save.runtime.character.features.preset = Some(gid(0x903));
    assert_eq!(read(&save).expect("reads"), save.runtime.character);
    save.runtime.character.features.face.clear();
    assert_eq!(read(&save).expect("reads"), save.runtime.character);
    // A race whose plugin is gone takes the face's choices with it.
    let mut gone = save.clone();
    gone.runtime.character.features.tints = vec![tint(1, 100)];
    gone.runtime.character.features.preset = Some(gid(0x903));
    gone.runtime.character.look = Some(sky_runtime::character::Look {
        race: GlobalFormId::new(1, 0x800),
        female: false,
    });
    let bytes = sky_save::write_with_plugins(&gone, &["Test.esm", "Gone.esp"]);
    let (back, _) = sky_save::read(&bytes, w.load_order()).expect("reads");
    let c = back.runtime.character;
    assert_eq!(c.look, None);
    assert!(c.features.tints.is_empty() && c.features.face.is_empty());
    assert_eq!(c.features.preset, None);
}

#[test]
fn a_script_waiting_on_a_message_box_is_asked_again_after_a_load() {
    use sky_esp::testutil::{group, record, sub};
    let mut f = tes4(0, 0, &["Test.esm"], None);
    let mesg = sub(b"DNAM", &1u32.to_le_bytes());
    f.extend(group(*b"MESG", 0, &record(b"MESG", 0, 0x0100_0800, &mesg)));
    let world = world_of(vec![("Test.esm", plugin()), ("Msg.esp", f)]);
    let (mut rt, _) = runtime_over(world.clone());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    let message = ObjRef::new(form_handle(GlobalFormId::new(1, 0x800)), "Message");
    let id = rt.vm_mut().call_method(message, "Show", Vec::new());
    rt.run_ops(1000);
    let mut save = save_of(&mut rt);
    let bytes = sky_save::write(&save, world.load_order());
    let (back, _) = sky_save::read(&bytes, world.load_order()).expect("read");
    let (mut copy, _) = runtime_over(world.clone());
    copy.restore(&back.runtime);
    let asked = copy.take_questions();
    assert!(copy.answer_message(asked[0].ticket, Some(0)));
    copy.run_ops(1000);
    assert!(matches!(copy.vm_mut().take_result(id), Some(Value::Int(0))));
    // One stack waits on one box.
    let twice = save.runtime.questions[0];
    save.runtime.questions.push(twice);
    let bytes = sky_save::write(&save, world.load_order());
    assert!(sky_save::read(&bytes, world.load_order()).is_err());
}

#[test]
fn ranks_and_dressing_round_trip_and_an_older_save_has_the_records_ranks() {
    let mut rt = social_game();
    let world = common::social::world();
    let guard = gid(common::social::GUARD);
    let me = rt.player();
    let rank = |rt: &mut Runtime| {
        let other = Value::Object(ObjRef::new(form_handle(me), "Actor"));
        call(
            rt,
            obj(common::social::GUARD, "Actor"),
            "GetRelationshipRank",
            vec![other],
        )
        .to_int()
    };
    let set = |rt: &mut Runtime, n: i32| {
        let other = Value::Object(ObjRef::new(form_handle(me), "Actor"));
        let args = vec![other, Value::Int(n)];
        call(
            rt,
            obj(common::social::GUARD, "Actor"),
            "SetRelationshipRank",
            args,
        );
    };
    let before = rank(&mut rt);
    set(&mut rt, 99);
    assert_eq!(rank(&mut rt), 4, "clamped");
    set(&mut rt, 3);
    // Only a teammate's inventory opens unless forced.
    let open = |rt: &mut Runtime, force: bool| {
        let args = vec![Value::Bool(force)];
        call(
            rt,
            obj(common::social::GUARD, "Actor"),
            "OpenInventory",
            args,
        );
        rt.take_inventory_requests()
    };
    assert!(open(&mut rt, false).is_empty());
    assert_eq!(open(&mut rt, true), [guard]);
    rt.set_player_teammate(guard, true);
    assert_eq!(open(&mut rt, false), [guard]);
    rt.set_dressed(guard);

    let mut save = save_of(&mut rt);
    let names: Vec<&str> = world
        .load_order()
        .plugins()
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    let bytes = sky_save::write(&save, world.load_order());
    let (back, _) = sky_save::read(&bytes, world.load_order()).expect("read");
    let (mut copy, _) = runtime_over(world.clone());
    copy.restore(&back.runtime);
    assert_eq!(rank(&mut copy), 3);
    assert_eq!(copy.dressed_actors(), [guard]);
    // A save without the section, loaded over that game.
    let without = sky_save::write_without(&save, &names, &[*b"FLWR"]);
    let (older, _) = sky_save::read(&without, world.load_order()).expect("read");
    copy.restore(&older.runtime);
    assert_eq!(rank(&mut copy), before);
    assert!(copy.dressed_actors().is_empty());

    let ranks = save.runtime.followers.ranks.clone();
    for hostile in [
        [ranks.clone(), ranks.clone()].concat(),
        ranks.iter().map(|r| (r.0, r.1, 5)).collect(),
    ] {
        save.runtime.followers.ranks = hostile;
        let bytes = sky_save::write(&save, world.load_order());
        assert!(matches!(
            sky_save::read(&bytes, world.load_order()),
            Err(sky_save::Error::Corrupt(_))
        ));
    }
}

#[test]
fn a_teammate_without_favours_round_trips_and_a_load_ends_the_favour_state() {
    use sky_runtime::favor::FavorOrder;
    let mut rt = social_game();
    let world = common::social::world();
    let guard = gid(common::social::GUARD);
    let native = |rt: &mut Runtime, name: &str, args: Vec<Value>| {
        call(rt, obj(common::social::GUARD, "Actor"), name, args)
    };
    let doing =
        |rt: &mut Runtime| matches!(native(rt, "IsDoingFavor", Vec::new()), Value::Bool(true));
    let team = |rt: &mut Runtime, favors: bool| {
        let args = vec![Value::Bool(true), Value::Bool(favors)];
        native(rt, "SetPlayerTeammate", args);
    };
    // No teammate, no favours.
    native(&mut rt, "SetDoingFavor", vec![Value::Bool(true)]);
    assert!(!doing(&mut rt));
    team(&mut rt, false);
    native(&mut rt, "SetDoingFavor", vec![Value::Bool(true)]);
    assert!(!doing(&mut rt), "takes no orders");

    let save = save_of(&mut rt);
    assert_eq!(save.runtime.followers.no_favor, [guard]);
    let bytes = sky_save::write(&save, world.load_order());
    let (back, _) = sky_save::read(&bytes, world.load_order()).expect("read");

    // Over a game where it takes them and awaits one.
    team(&mut rt, true);
    native(&mut rt, "SetDoingFavor", vec![Value::Bool(true)]);
    assert!(doing(&mut rt));
    rt.order_favor(FavorOrder::Go([1.0, 2.0, 3.0]));
    rt.order_favor(FavorOrder::Go([9.0, 9.0, 9.0]));
    let order = rt.favor().and_then(|f| f.order);
    assert_eq!(order, Some(FavorOrder::Go([1.0, 2.0, 3.0])), "the first");
    // A dismissal ends it.
    native(&mut rt, "SetPlayerTeammate", vec![Value::Bool(false)]);
    assert!(rt.favor().is_none());
    team(&mut rt, true);
    native(&mut rt, "SetDoingFavor", vec![Value::Bool(true)]);
    rt.restore(&back.runtime);
    assert!(rt.favor().is_none(), "the load ends it");
    native(&mut rt, "SetDoingFavor", vec![Value::Bool(true)]);
    assert!(!doing(&mut rt), "and keeps who takes none");

    // A save from before: everyone takes orders.
    let names: Vec<&str> = world
        .load_order()
        .plugins()
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    let without = sky_save::write_without(&save, &names, &[*b"FLWR"]);
    let (older, _) = sky_save::read(&without, world.load_order()).expect("read");
    assert!(older.runtime.followers.no_favor.is_empty());

    // A script's outfit, and one whose outfit was not the game's to keep.
    let mut dressed = save.clone();
    dressed.runtime.followers.outfits = vec![sky_runtime::outfits::OutfitSnapshot {
        actor: guard,
        outfit: Some(guard),
        sleep: None,
        pieces: vec![(guard, 2)],
    }];
    let bytes = sky_save::write(&dressed, world.load_order());
    let (back, _) = sky_save::read(&bytes, world.load_order()).expect("read");
    assert_eq!(
        back.runtime.followers.outfits,
        dressed.runtime.followers.outfits
    );
    for n in [0, u32::MAX] {
        let mut hostile = dressed.clone();
        hostile.runtime.followers.outfits[0].pieces[0].1 = n;
        let bytes = sky_save::write(&hostile, world.load_order());
        assert!(sky_save::read(&bytes, world.load_order()).is_err(), "{n}");
    }

    let mut hostile = save;
    hostile.runtime.followers.no_favor = vec![guard, guard];
    let bytes = sky_save::write(&hostile, world.load_order());
    assert!(matches!(
        sky_save::read(&bytes, world.load_order()),
        Err(sky_save::Error::Corrupt(_))
    ));
}

#[test]
fn script_effects_round_trip_and_bad_ones_are_refused() {
    use sky_runtime::script_effects::ScriptEffect;
    let mut game = quest_game();
    let world = common::social::world();
    let mut save = save_of(&mut game);
    let names: Vec<&str> = world
        .load_order()
        .plugins()
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    let guard = gid(common::social::GUARD);
    let endless = ScriptEffect {
        target: guard,
        form: guard,
        facing: None,
        elapsed: 3.0,
        duration: None,
    };
    save.runtime.script_effects = vec![endless];
    let bytes = sky_save::write(&save, world.load_order());
    let (back, _) = sky_save::read(&bytes, world.load_order()).expect("read");
    assert_eq!(back.runtime.script_effects, vec![endless]);
    let without = sky_save::write_without(&save, &names, &[*b"SCFX"]);
    let (old, _) = sky_save::read(&without, world.load_order()).expect("read");
    assert!(old.runtime.script_effects.is_empty());
    let (mut copy, _) = runtime_over(world.clone());
    copy.restore(&back.runtime);
    assert_eq!(copy.script_effects(), vec![endless]);
    let nan = ScriptEffect {
        elapsed: f32::NAN,
        ..endless
    };
    let negative = ScriptEffect {
        duration: Some(-1.0),
        ..endless
    };
    for bad in [vec![endless, endless], vec![nan], vec![negative]] {
        save.runtime.script_effects = bad;
        let bytes = sky_save::write(&save, world.load_order());
        assert!(matches!(
            sky_save::read(&bytes, world.load_order()),
            Err(sky_save::Error::Corrupt(_))
        ));
    }
}

/// A pending `Activate` keeps the block it was called under; one from a
/// save made before that was kept (no byte for it) reads as unknown.
#[test]
fn a_pending_activate_keeps_its_block() {
    use sky_runtime::CommandSnapshot;
    let mut save = save_of(&mut quest_game());
    save.runtime.commands = [Some(true), Some(false), None]
        .map(|blocked| CommandSnapshot::Activate {
            target: gid(LEVER),
            activator: None,
            default_only: true,
            blocked,
        })
        .into();
    let bytes = sky_save::write(&save, world().load_order());
    let (back, _) = sky_save::read(&bytes, world().load_order()).expect("read");
    assert_eq!(back.runtime.commands, save.runtime.commands);
}

#[test]
fn waiting_activations_and_object_states_round_trip_and_hostile_ones_are_refused() {
    let world = world();
    let mut save = save_of(&mut quest_game());
    save.runtime.delayed_activations = vec![(gid(LEVER), gid(0x900), 2.5)];
    save.runtime.object_states = vec![(gid(LEVER), vec![(1 << 32 | 4, -1)])];
    let read = |save: &SaveGame| {
        let bytes = sky_save::write(save, world.load_order());
        sky_save::read(&bytes, world.load_order()).map(|(back, _)| back.runtime)
    };
    let back = read(&save).expect("read");
    assert_eq!(back.delayed_activations, save.runtime.delayed_activations);
    assert_eq!(back.object_states, save.runtime.object_states);
    for bad in [f32::NAN, f32::INFINITY, -1.0] {
        let mut s = save.clone();
        s.runtime.delayed_activations[0].2 = bad;
        assert!(read(&s).is_err(), "{bad}");
    }
    let mut s = save.clone();
    s.runtime
        .object_states
        .push(s.runtime.object_states[0].clone());
    assert!(read(&s).is_err(), "an object twice");
    let mut s = save.clone();
    s.runtime.object_states[0].1.push((1 << 32 | 4, 0));
    assert!(read(&s).is_err(), "a machine twice");
}

#[test]
fn damaged_objects_round_trip_and_hostile_ones_are_refused() {
    let world = world();
    let mut save = save_of(&mut quest_game());
    let wreck = |health| sky_runtime::destruction::Wreck { health, reached: 1 };
    save.runtime.wrecks = vec![(gid(LEVER), wreck(9.9))];
    save.runtime.causes = vec![(gid(LEVER), gid(0x900))];
    let read = |save: &SaveGame| {
        let bytes = sky_save::write(save, world.load_order());
        sky_save::read(&bytes, world.load_order()).map(|(back, _)| back.runtime)
    };
    let back = read(&save).expect("read");
    assert_eq!(back.wrecks, save.runtime.wrecks);
    assert_eq!(back.causes, save.runtime.causes);
    for bad in [f32::NAN, f32::INFINITY, -1.0] {
        let mut s = save.clone();
        s.runtime.wrecks[0].1 = wreck(bad);
        assert!(read(&s).is_err(), "{bad}");
    }
    let mut s = save.clone();
    s.runtime.wrecks.push(s.runtime.wrecks[0]);
    assert!(read(&s).is_err(), "an object twice");
}
