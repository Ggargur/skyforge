//! Cells resetting over `sky_world::leveling_fixture`: leveled spells
//! are picked at the actor's level, the level modifier scales it, a cell
//! the player left resets after the respawn hours (what the runtime
//! worked out from the old level goes with it), and the timers survive a
//! save.
use crate::common;

use std::sync::Arc;
use std::time::Duration;

use common::{call, game_scripts, library, world_of};
use sky_papyrus::{MemoryLog, MemorySource, ObjRef};
use sky_runtime::{Runtime, form_handle};
use sky_world::World;
use sky_world::leveling_fixture::*;

fn world() -> Arc<World<'static>> {
    world_of(vec![("Leveling.esm", leveling_plugin())])
}

fn runtime_on(world: Arc<World<'static>>) -> Runtime {
    let mut src = MemorySource::default();
    for s in library().iter().chain(game_scripts().iter()) {
        src.insert(s.name(), s.build());
    }
    let mut rt = Runtime::new(world, src, MemoryLog::default());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt.take_messages();
    rt
}

/// Lets `hours` of game time pass (the runtime sets the world's clock
/// and follows its resets).
fn pass(rt: &mut Runtime, hours: f64) {
    rt.advance_time(Duration::from_millis(16), false, hours);
}

const CAVE_ACTORS: [u32; 4] = [CAVE_PLAIN, CAVE_EASY, CAVE_HARD, CAVE_PINNED];

fn cave_refs() -> Vec<sky_loadorder::GlobalFormId> {
    CAVE_ACTORS.iter().map(|&r| lid(r)).collect()
}

#[test]
fn leveled_spells_follow_the_actors_level_and_its_modifier() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    rt.set_player_level(15);
    // 15: the plain bandit is level 15, the easy one 7, the hard one 22.
    assert_eq!(rt.actor_level(lid(CAVE_PLAIN)), Some(15));
    assert_eq!(rt.actor_level(lid(CAVE_EASY)), Some(7));
    assert_eq!(rt.actor_level(lid(CAVE_HARD)), Some(22));
    assert_eq!(rt.actor_spells(lid(CAVE_PLAIN)), [lid(SPELL_MID)]);
    assert_eq!(rt.actor_spells(lid(CAVE_EASY)), [lid(SPELL_LOW)]);
    assert_eq!(rt.actor_spells(lid(CAVE_HARD)), [lid(SPELL_HIGH)]);
}

#[test]
fn a_reset_levels_the_actors_anew_and_drops_what_came_of_the_old_level() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    rt.set_player_level(15);
    rt.cell_shown(lid(CAVE));
    for r in CAVE_ACTORS {
        rt.reference_loaded(lid(r));
    }
    assert_eq!(rt.actor_spells(lid(CAVE_PLAIN)), [lid(SPELL_MID)]);
    assert_eq!(rt.actor_spells(lid(CAVE_PINNED)), [lid(SPELL_MID)]);
    // The player levels up and leaves; the cave is hostile-free, so it
    // is no cleared cell: it resets after 100 hours here.
    rt.set_player_level(25);
    rt.cell_hidden(lid(CAVE), &cave_refs());
    pass(&mut rt, 99.0);
    w.cell_assembled(lid(CAVE));
    pass(&mut rt, 0.0);
    assert_eq!(
        rt.actor_spells(lid(CAVE_PLAIN)),
        [lid(SPELL_MID)],
        "too soon"
    );
    pass(&mut rt, 1.0);
    w.cell_assembled(lid(CAVE));
    // The next frame follows the reset.
    pass(&mut rt, 0.0);
    assert_eq!(rt.actor_level(lid(CAVE_PLAIN)), Some(25));
    assert_eq!(rt.actor_spells(lid(CAVE_PLAIN)), [lid(SPELL_HIGH)]);
    assert_eq!(rt.actor_level(lid(CAVE_HARD)), Some(37));
    // Its own zone never resets: that actor is as it was.
    assert_eq!(rt.actor_level(lid(CAVE_PINNED)), Some(15));
    assert_eq!(rt.actor_spells(lid(CAVE_PINNED)), [lid(SPELL_MID)]);
}

#[test]
fn a_reset_takes_back_what_objects_were_left_in() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    rt.cell_shown(lid(CAVE));
    // Any reference of the cell; the pinned one's own zone never resets.
    rt.keep_object_state(lid(CAVE_PLAIN), vec![(1, 2)]);
    rt.keep_object_state(lid(CAVE_PINNED), vec![(1, 2)]);
    rt.cell_hidden(lid(CAVE), &cave_refs());
    pass(&mut rt, 101.0);
    assert!(rt.object_state(lid(CAVE_PLAIN)).is_some(), "not seen again");
    w.cell_assembled(lid(CAVE));
    assert_eq!(rt.object_state(lid(CAVE_PLAIN)), None);
    assert!(rt.object_state(lid(CAVE_PINNED)).is_some());
}

#[test]
fn a_cell_with_hostile_actors_all_dead_is_cleared_and_waits_longer() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    rt.set_player_level(10);
    rt.cell_shown(lid(CAVE));
    for r in CAVE_ACTORS {
        // The runtime has seen them (the host loads them).
        rt.reference_loaded(lid(r));
        w.reference_level(lid(r));
    }
    // One alive: not cleared.
    for r in [CAVE_PLAIN, CAVE_EASY, CAVE_HARD] {
        assert!(rt.kill(lid(r), None));
    }
    rt.cell_hidden(lid(CAVE), &cave_refs());
    assert!(!w.leveling().cells()[&lid(CAVE)].cleared);
    // All dead: cleared, 300 hours instead of 100.
    rt.cell_shown(lid(CAVE));
    assert!(rt.kill(lid(CAVE_PINNED), None));
    rt.cell_hidden(lid(CAVE), &cave_refs());
    assert!(w.leveling().cells()[&lid(CAVE)].cleared);
    rt.set_player_level(20);
    pass(&mut rt, 299.0);
    w.cell_assembled(lid(CAVE));
    assert_eq!(w.reference_level(lid(CAVE_PLAIN)), 10);
    pass(&mut rt, 1.0);
    w.cell_assembled(lid(CAVE));
    assert_eq!(w.reference_level(lid(CAVE_PLAIN)), 20);
}

#[test]
fn a_location_set_cleared_keeps_its_cells_cleared_and_is_saved() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    let cave = || ObjRef::new(form_handle(lid(CAVE_LOCATION)), "Location");
    let set = |rt: &mut Runtime, on| {
        call(rt, cave(), "SetCleared", vec![sky_papyrus::Value::Bool(on)]);
    };
    let cleared = |w: &World<'_>| w.leveling().cells()[&lid(CAVE)].cleared;
    // Left with its actors alive, then marked: the longer wait.
    rt.cell_shown(lid(CAVE));
    rt.cell_hidden(lid(CAVE), &cave_refs());
    set(&mut rt, true);
    assert!(cleared(&w));
    assert!(call(&mut rt, cave(), "IsCleared", vec![]).truthy());
    // Left while marked, as cleared as one whose hostiles are dead.
    rt.cell_shown(lid(CAVE));
    rt.cell_hidden(lid(CAVE), &cave_refs());
    assert!(cleared(&w));
    // Saved with the cell on screen: cleared by the mark there too.
    rt.cell_shown(lid(CAVE));
    let snapshot = rt.snapshot();
    let other = world();
    let mut copy = runtime_on(other.clone());
    copy.restore(&snapshot);
    assert!(call(&mut copy, cave(), "IsCleared", vec![]).truthy());
    assert!(
        snapshot
            .resets
            .left
            .iter()
            .any(|&(c, _, k)| c == lid(CAVE) && k)
    );
    set(&mut copy, false);
    assert!(!cleared(&other));
    assert!(!call(&mut copy, cave(), "IsCleared", vec![]).truthy());
}

#[test]
fn the_timers_and_the_zones_levels_survive_a_save() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    rt.set_player_level(10);
    pass(&mut rt, 40.0);
    rt.cell_shown(lid(CRYPT));
    rt.cell_shown(lid(CAVE));
    w.reference_level(lid(CAVE_PLAIN));
    rt.cell_hidden(lid(CAVE), &cave_refs());
    pass(&mut rt, 10.0);
    // The crypt is shown at the save: it counts as left then.
    let snap = rt.snapshot();
    let left: Vec<_> = snap.resets.left.iter().map(|&(c, h, _)| (c, h)).collect();
    assert_eq!(left, [(lid(CAVE), 40.0), (lid(CRYPT), 50.0)]);
    assert_eq!(snap.progression.locks.zones.get(&lid(ZONE_OPEN)), Some(&10));
    assert_eq!(
        snap.progression.locks.references.get(&lid(CAVE_PLAIN)),
        Some(&10)
    );

    let w2 = world();
    let mut back = runtime_on(w2.clone());
    back.restore(&snap);
    assert_eq!(back.snapshot().resets, snap.resets);
    // Held until the game takes the world over.
    assert_eq!(w2.leveling().clock(), 0.0);
    assert!(w2.leveling().cells().is_empty());
    back.attach_leveling();
    assert_eq!(w2.leveling().clock(), 50.0);
    assert!(w2.leveling().shown_cells().is_empty(), "nothing shown yet");
    // 100 hours after the cave was left, in the loaded game: it resets.
    w2.leveling().set_player_level(30);
    pass(&mut back, 89.0);
    w2.cell_assembled(lid(CAVE));
    assert_eq!(w2.reference_level(lid(CAVE_PLAIN)), 10);
    pass(&mut back, 1.0);
    w2.cell_assembled(lid(CAVE));
    assert_eq!(w2.reference_level(lid(CAVE_PLAIN)), 30);
}

#[test]
fn a_new_game_forgets_the_timers() {
    let w = world();
    let rt = runtime_on(w.clone());
    w.cell_hidden(lid(CAVE), false);
    assert_eq!(w.leveling().cells().len(), 1);
    drop(rt);
    let fresh = runtime_on(w.clone());
    fresh.attach_leveling();
    assert!(w.leveling().cells().is_empty());
}

/// A game restored in the background shares the world with the game still
/// running: the restore leaves the running game's timers, clock and kept
/// levels alone, and the swap puts the loaded game's in whole.
#[test]
fn a_background_load_leaves_the_running_games_timers_alone() {
    // The save: the cave's actors leveled at 10, left at hour 40, the
    // crypt shown at hour 50.
    let src = world();
    let mut a = runtime_on(src.clone());
    a.set_player_level(10);
    pass(&mut a, 40.0);
    a.cell_shown(lid(CRYPT));
    a.cell_shown(lid(CAVE));
    src.reference_level(lid(CAVE_PLAIN));
    a.cell_hidden(lid(CAVE), &cave_refs());
    pass(&mut a, 10.0);
    let snap = a.snapshot();

    // One world: the game running and the one loading from the save.
    let w = world();
    let mut old = runtime_on(w.clone());
    old.set_player_level(3);
    pass(&mut old, 7.0);
    w.reference_level(lid(CAVE_PLAIN));
    old.cell_shown(lid(SHRINE));
    let loaded = {
        let mut l = runtime_on(w.clone());
        l.restore(&snap);
        l
    };
    // The old game goes on while the load waits to be swapped in.
    pass(&mut old, 1.0);
    w.cell_assembled(lid(CAVE));
    assert_eq!(w.leveling().clock(), 8.0, "the old clock");
    assert_eq!(w.leveling().kept(lid(CAVE_PLAIN)), Some(3));
    assert_eq!(w.leveling().shown_cells(), [lid(SHRINE)]);
    assert!(w.leveling().cells().is_empty());

    // The swap: the old one gives the world back, the loaded one's go in.
    old.detach_leveling();
    loaded.attach_leveling();
    assert_eq!(w.leveling().clock(), 50.0);
    assert_eq!(w.leveling().kept(lid(CAVE_PLAIN)), Some(10));
    assert_eq!(w.leveling().player_level(), 10);
    assert_eq!(
        w.leveling().cells().keys().copied().collect::<Vec<_>>(),
        [lid(CAVE), lid(CRYPT)]
    );
    assert!(w.leveling().shown_cells().is_empty());
    // The old one, replaced, still saves its own game.
    assert_eq!(old.snapshot().progression.level, 3);
    assert_eq!(old.snapshot().progression.locks.references.len(), 1);
    // Nothing the old game does afterwards reaches the new one's timers.
    let mut loaded = loaded;
    pass(&mut loaded, 1.0);
    w.cell_assembled(lid(CAVE));
    assert_eq!(w.leveling().kept(lid(CAVE_PLAIN)), Some(10));
    assert_eq!(loaded.snapshot().resets.left.len(), 2);
}

/// A save restored into a game already attached to the world puts its
/// clock in with its timers: a cell assembled before the next frame is
/// not read against the old clock.
#[test]
fn restoring_into_an_attached_game_sets_the_worlds_clock_too() {
    let src = world();
    let mut a = runtime_on(src.clone());
    pass(&mut a, 40.0);
    a.cell_shown(lid(CAVE));
    a.cell_hidden(lid(CAVE), &cave_refs());
    pass(&mut a, 70.0);
    let snap = a.snapshot();

    let w = world();
    let mut b = runtime_on(w.clone());
    pass(&mut b, 5.0);
    assert_eq!(w.leveling().clock(), 5.0, "attached by its frame");
    b.restore(&snap);
    assert_eq!(w.leveling().clock(), 110.0);
    assert_eq!(w.leveling().cells().len(), 1);
}

/// A game that gave the world back never attaches again: its frames and
/// cell events leave the game swapped in alone.
#[test]
fn a_detached_game_does_not_reattach() {
    let w = world();
    let mut old = runtime_on(w.clone());
    pass(&mut old, 3.0);
    old.detach_leveling();
    let new = runtime_on(w.clone());
    new.attach_leveling();
    w.leveling().set_clock(50.0);
    pass(&mut old, 1.0);
    old.cell_shown(lid(SHRINE));
    old.cell_hidden(lid(CAVE), &cave_refs());
    old.set_player_level(40);
    assert_eq!(w.leveling().clock(), 50.0);
    assert!(w.leveling().shown_cells().is_empty());
    assert!(w.leveling().cells().is_empty());
    assert_ne!(w.leveling().player_level(), 40);
    // A runtime that never attached and was replaced stays out as well.
    let never = runtime_on(w.clone());
    never.detach_leveling();
    never.cell_shown(lid(CRYPT));
    assert!(w.leveling().shown_cells().is_empty());
}

// ---------------------------------------------------------------- respawn

const LAIR_ACTORS: [u32; 4] = [LAIR_BANDIT, LAIR_BOSS, LAIR_HERMIT, LAIR_WARDEN];

fn lair_refs() -> Vec<sky_loadorder::GlobalFormId> {
    [
        LAIR_BANDIT,
        LAIR_BOSS,
        LAIR_HERMIT,
        LAIR_WARDEN,
        LAIR_CHEST,
        LAIR_BOX,
    ]
    .iter()
    .map(|&r| lid(r))
    .collect()
}

/// The lair's references seen by the runtime, the player there; then the
/// four actors die (the essential warden by force) and the player leaves.
fn lair_cleared(rt: &mut Runtime) {
    rt.cell_shown(lid(LAIR));
    for r in lair_refs() {
        rt.reference_loaded(r);
    }
    for r in LAIR_ACTORS {
        assert!(rt.kill_outright(lid(r), None));
    }
    rt.cell_hidden(lid(LAIR), &lair_refs());
}

/// The player comes back after `hours`: the cell is assembled, the
/// runtime follows on its next frame.
fn come_back(rt: &mut Runtime, w: &World<'_>, hours: f64) {
    pass(rt, hours);
    w.cell_assembled(lid(LAIR));
    pass(rt, 0.0);
}

#[test]
fn a_dead_actor_respawns_by_its_bases_flags() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    rt.set_player_level(15);
    lair_cleared(&mut rt);
    // A ghost by script is none once it comes back as new.
    rt.set_ghost(lid(LAIR_BANDIT), true);
    // A body the physics moved.
    rt.set_reference_placement(lid(LAIR_BANDIT), [500.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    // The lair is cleared (all four dead): 300 hours, not 100.
    come_back(&mut rt, &w, 299.0);
    assert!(LAIR_ACTORS.iter().all(|&a| rt.is_dead(lid(a))), "too soon");
    come_back(&mut rt, &w, 1.0);
    // The Respawn flag alone: back, where it was placed, whole again.
    assert!(!rt.is_dead(lid(LAIR_BANDIT)));
    assert_eq!(rt.placement(lid(LAIR_BANDIT)).unwrap().position, LAIR_AT);
    assert_eq!(rt.placement(lid(LAIR_BANDIT)).unwrap().angle, [0.0; 3]);
    let health = rt.actor_value(lid(LAIR_BANDIT), "health").unwrap();
    assert!(health > 0.0, "alive again with health: {health}");
    assert!(!rt.is_ghost(lid(LAIR_BANDIT)));
    // Unique, essential and without the flag stay dead.
    assert!(rt.is_dead(lid(LAIR_BOSS)), "unique");
    assert!(rt.is_dead(lid(LAIR_WARDEN)), "essential");
    assert!(rt.is_dead(lid(LAIR_HERMIT)), "no respawn flag");
    // The game is told to draw it alive again.
    assert!(rt.take_changed_references().contains(&lid(LAIR_BANDIT)));
}

#[test]
fn a_respawn_lowers_the_dead_count() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    lair_cleared(&mut rt);
    let base = rt.base_of(lid(LAIR_BANDIT)).unwrap();
    let dead = |rt: &mut Runtime| {
        let this = ObjRef::new(form_handle(base), "ActorBase");
        call(rt, this, "GetDeadCount", Vec::new())
    };
    let before = dead(&mut rt);
    come_back(&mut rt, &w, 300.0);
    assert!(!rt.is_dead(lid(LAIR_BANDIT)));
    let after = dead(&mut rt);
    assert_eq!(
        before.to_float() - after.to_float(),
        1.0,
        "{before:?} {after:?}"
    );
}

/// A follower away from home is still one when its home cell resets, and
/// still waits when told to; a dead one that respawns is and does neither.
#[test]
fn a_reset_ends_a_teammate_only_when_it_respawns() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    for r in lair_refs() {
        rt.reference_loaded(r);
        rt.actor_level(r);
    }
    for a in [LAIR_BOSS, LAIR_HERMIT, LAIR_BANDIT] {
        rt.set_player_teammate(lid(a), true);
    }
    for a in [LAIR_BOSS, LAIR_HERMIT] {
        rt.set_reference_location(lid(a), [0.0; 3], [0.0; 3], lid(CAVE));
    }
    for a in [LAIR_BOSS, LAIR_BANDIT] {
        rt.set_actor_value(lid(a), "WaitingForPlayer", 1.0);
    }
    assert!(rt.kill(lid(LAIR_BANDIT), None));
    rt.cell_hidden(lid(LAIR), &lair_refs());
    come_back(&mut rt, &w, 100.0);
    assert!(rt.is_player_teammate(lid(LAIR_BOSS)), "away, alive");
    assert!(rt.is_waiting_for_player(lid(LAIR_BOSS)), "told to wait");
    assert!(!rt.is_waiting_for_player(lid(LAIR_HERMIT)));
    assert!(rt.is_player_teammate(lid(LAIR_HERMIT)), "away, alive");
    assert!(!rt.is_dead(lid(LAIR_BANDIT)));
    assert!(!rt.is_player_teammate(lid(LAIR_BANDIT)), "respawned");
    assert!(!rt.is_waiting_for_player(lid(LAIR_BANDIT)), "respawned");
}

/// What the player gave a follower, and that it was dressed by the trade,
/// outlasts a reset of the cell it stands in at home.
#[test]
fn a_teammate_at_home_keeps_what_it_was_given_through_a_reset() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    rt.set_player_level(10);
    rt.cell_shown(lid(LAIR));
    for r in lair_refs() {
        rt.reference_loaded(r);
    }
    let bandit = lid(LAIR_BANDIT);
    rt.set_player_teammate(bandit, true);
    rt.fill_inventory(bandit);
    rt.add_item(bandit, lid(LOOT_HIGH), 5);
    rt.set_dressed(bandit);
    rt.set_player_level(25);
    rt.cell_hidden(lid(LAIR), &lair_refs());
    come_back(&mut rt, &w, 100.0);
    assert_eq!(rt.item_count(bandit, lid(LOOT_HIGH)), 5);
    assert_eq!(rt.dressed_actors(), [bandit]);
    // Dead, it respawns a stranger: undressed.
    assert!(rt.kill(bandit, None));
    rt.cell_shown(lid(LAIR));
    rt.cell_hidden(lid(LAIR), &lair_refs());
    come_back(&mut rt, &w, 100.0);
    assert!(!rt.is_dead(bandit));
    assert!(rt.dressed_actors().is_empty());
}

#[test]
fn a_horse_that_respawns_is_no_longer_tied_to_its_cart() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    // The bandit respawns, the hermit does not.
    for (cart, horse) in [(LAIR_BOX, LAIR_BANDIT), (LAIR_CHEST, LAIR_HERMIT)] {
        let [cart, horse] =
            [cart, horse].map(|r| ObjRef::new(form_handle(lid(r)), "ObjectReference"));
        call(
            &mut rt,
            cart,
            "TetherToHorse",
            vec![sky_papyrus::Value::Object(horse)],
        );
    }
    assert_eq!(rt.tethers().len(), 2);
    lair_cleared(&mut rt);
    come_back(&mut rt, &w, 300.0);
    let left: Vec<_> = rt.tethers().iter().map(|(c, t)| (*c, t.horse)).collect();
    assert_eq!(left, [(lid(LAIR_CHEST), lid(LAIR_HERMIT))]);
}

#[test]
fn nothing_comes_back_while_the_cell_is_shown() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    lair_cleared(&mut rt);
    // Back in the cell: shown, its timer stopped, so no reset.
    rt.cell_shown(lid(LAIR));
    come_back(&mut rt, &w, 1000.0);
    assert!(rt.is_dead(lid(LAIR_BANDIT)));
}

#[test]
fn a_disabled_actor_is_not_brought_back() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    lair_cleared(&mut rt);
    rt.set_disabled(lid(LAIR_BANDIT), true);
    come_back(&mut rt, &w, 300.0);
    assert!(rt.is_dead(lid(LAIR_BANDIT)));
}

#[test]
fn a_container_with_the_respawn_flag_refills_and_one_without_keeps_its_contents() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    rt.set_player_level(10);
    rt.cell_shown(lid(LAIR));
    // Filled at level 10: the low loot. The player empties the chest and
    // leaves a coin of its own in the box.
    for c in [LAIR_CHEST, LAIR_BOX] {
        rt.fill_inventory(lid(c));
        assert_eq!(rt.item_count(lid(c), lid(LOOT_LOW)), 1);
        assert_eq!(rt.remove_item(lid(c), lid(LOOT_LOW), 1), 1);
    }
    rt.add_item(lid(LAIR_BOX), lid(LOOT_HIGH), 3);
    rt.set_player_level(25);
    rt.cell_hidden(lid(LAIR), &lair_refs());
    // A script plays on what resets and on the player.
    let effect = |target| sky_runtime::script_effects::ScriptEffect {
        target,
        form: lid(LOOT_LOW),
        facing: None,
        elapsed: 0.0,
        duration: None,
    };
    let mut snap = rt.snapshot();
    snap.script_effects = vec![effect(lid(LAIR_CHEST)), effect(rt.player())];
    rt.restore(&snap);
    // Not due: as the player left them.
    come_back(&mut rt, &w, 99.0);
    assert_eq!(rt.item_count(lid(LAIR_CHEST), lid(LOOT_LOW)), 0);
    assert_eq!(rt.script_effects().len(), 2);
    come_back(&mut rt, &w, 1.0);
    assert_eq!(rt.script_effects(), [effect(rt.player())]);
    // The chest rolled anew at level 25; the box is as it was left.
    assert_eq!(rt.item_count(lid(LAIR_CHEST), lid(LOOT_LOW)), 0);
    assert_eq!(rt.item_count(lid(LAIR_CHEST), lid(LOOT_HIGH)), 1);
    assert_eq!(rt.item_count(lid(LAIR_BOX), lid(LOOT_LOW)), 0);
    assert_eq!(rt.item_count(lid(LAIR_BOX), lid(LOOT_HIGH)), 3);
    // Asking again does not fill it twice.
    rt.fill_inventory(lid(LAIR_CHEST));
    assert_eq!(rt.item_count(lid(LAIR_CHEST), lid(LOOT_HIGH)), 1);
}

#[test]
fn a_leveled_actor_that_levels_anew_rolls_its_inventory_again() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    rt.set_player_level(10);
    rt.cell_shown(lid(LAIR));
    rt.reference_loaded(lid(LAIR_BANDIT));
    rt.reference_loaded(lid(LAIR_HERMIT));
    rt.fill_inventory(lid(LAIR_BANDIT));
    assert_eq!(rt.item_count(lid(LAIR_BANDIT), lid(LOOT_LOW)), 1);
    // What it was given since goes with the old roll.
    rt.add_item(lid(LAIR_BANDIT), lid(LOOT_HIGH), 2);
    rt.set_player_level(25);
    rt.cell_hidden(lid(LAIR), &lair_refs());
    come_back(&mut rt, &w, 100.0);
    rt.fill_inventory(lid(LAIR_BANDIT));
    assert_eq!(rt.item_count(lid(LAIR_BANDIT), lid(LOOT_LOW)), 0);
    assert_eq!(rt.item_count(lid(LAIR_BANDIT), lid(LOOT_HIGH)), 1);
}

#[test]
fn a_respawned_actor_carries_its_loot_anew() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    rt.set_player_level(10);
    rt.cell_shown(lid(LAIR));
    for r in lair_refs() {
        rt.reference_loaded(r);
    }
    rt.fill_inventory(lid(LAIR_BANDIT));
    // The player loots the corpse.
    assert!(rt.kill(lid(LAIR_BANDIT), None));
    assert_eq!(rt.remove_item(lid(LAIR_BANDIT), lid(LOOT_LOW), 1), 1);
    rt.set_player_level(25);
    rt.cell_hidden(lid(LAIR), &lair_refs());
    // Only the bandit died, so the lair is not cleared: 100 hours.
    come_back(&mut rt, &w, 100.0);
    assert!(!rt.is_dead(lid(LAIR_BANDIT)));
    rt.fill_inventory(lid(LAIR_BANDIT));
    assert_eq!(rt.item_count(lid(LAIR_BANDIT), lid(LOOT_HIGH)), 1);
    assert_eq!(rt.item_count(lid(LAIR_BANDIT), lid(LOOT_LOW)), 0);
}

#[test]
fn the_dead_and_the_emptied_stay_that_way_through_a_save_and_come_back_after_the_load() {
    let src = world();
    let mut a = runtime_on(src.clone());
    a.set_player_level(10);
    pass(&mut a, 20.0);
    a.cell_shown(lid(LAIR));
    for r in lair_refs() {
        a.reference_loaded(r);
    }
    a.fill_inventory(lid(LAIR_CHEST));
    a.remove_item(lid(LAIR_CHEST), lid(LOOT_LOW), 1);
    assert!(a.kill(lid(LAIR_BANDIT), None));
    a.cell_hidden(lid(LAIR), &lair_refs());
    pass(&mut a, 30.0);
    let snap = a.snapshot();

    // The loaded game: still dead and empty, with the timer running.
    let w = world();
    let mut b = runtime_on(w.clone());
    b.restore(&snap);
    b.attach_leveling();
    assert!(b.is_dead(lid(LAIR_BANDIT)));
    assert_eq!(b.item_count(lid(LAIR_CHEST), lid(LOOT_LOW)), 0);
    assert_eq!(b.snapshot().resets, snap.resets);
    w.leveling().set_player_level(25);
    // Left at hour 20; due at 120 (not cleared: the others live).
    pass(&mut b, 69.0);
    w.cell_assembled(lid(LAIR));
    pass(&mut b, 0.0);
    assert!(b.is_dead(lid(LAIR_BANDIT)), "too soon");
    pass(&mut b, 1.0);
    w.cell_assembled(lid(LAIR));
    pass(&mut b, 0.0);
    assert!(!b.is_dead(lid(LAIR_BANDIT)));
    assert_eq!(b.item_count(lid(LAIR_CHEST), lid(LOOT_HIGH)), 1);

    // And a save after that holds them alive and filled, for a game
    // from before the change as for one after it.
    let after = b.snapshot();
    let mut c = runtime_on(world());
    c.restore(&after);
    assert!(!c.is_dead(lid(LAIR_BANDIT)));
    assert_eq!(c.item_count(lid(LAIR_CHEST), lid(LOOT_HIGH)), 1);
}

#[test]
fn a_living_actor_that_stays_keeps_what_it_carries_through_a_reset() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    rt.set_player_level(10);
    rt.cell_shown(lid(LAIR));
    for r in lair_refs() {
        rt.reference_loaded(r);
    }
    // The unique boss (a quest gave it gear), the hermit (no respawn
    // flag) and a bandit a follower script sent to another cell.
    for a in [LAIR_BOSS, LAIR_HERMIT, LAIR_BANDIT] {
        rt.fill_inventory(lid(a));
        rt.add_item(lid(a), lid(LOOT_HIGH), 5);
    }
    rt.set_reference_location(lid(LAIR_BANDIT), [0.0; 3], [0.0; 3], lid(CAVE));
    rt.set_player_level(25);
    rt.cell_hidden(lid(LAIR), &lair_refs());
    come_back(&mut rt, &w, 100.0);
    for a in [LAIR_BOSS, LAIR_HERMIT, LAIR_BANDIT] {
        assert_eq!(rt.item_count(lid(a), lid(LOOT_HIGH)), 5, "{a:#x}");
    }
}

#[test]
fn a_dead_actor_whose_own_zone_never_resets_stays_dead() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    rt.cell_shown(lid(LAIR));
    let refs = [lair_refs(), vec![lid(LAIR_PINNED)]].concat();
    for &r in &refs {
        rt.reference_loaded(r);
    }
    assert!(rt.kill(lid(LAIR_BANDIT), None));
    assert!(rt.kill(lid(LAIR_PINNED), None));
    rt.cell_hidden(lid(LAIR), &refs);
    come_back(&mut rt, &w, 1000.0);
    // The cell reset, as the plain bandit shows; the pinned one's own
    // zone holds it.
    assert!(!rt.is_dead(lid(LAIR_BANDIT)));
    assert!(rt.is_dead(lid(LAIR_PINNED)));
}

#[test]
fn an_actor_placed_dead_that_a_script_raised_and_killed_again_stays_dead() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    rt.cell_shown(lid(LAIR));
    let refs = [lair_refs(), vec![lid(LAIR_CORPSE)]].concat();
    for &r in &refs {
        rt.reference_loaded(r);
    }
    assert!(rt.is_dead(lid(LAIR_CORPSE)), "placed dead");
    let corpse = ObjRef::new(form_handle(lid(LAIR_CORPSE)), "Actor");
    call(&mut rt, corpse, "Resurrect", vec![]);
    assert!(!rt.is_dead(lid(LAIR_CORPSE)));
    assert!(rt.kill(lid(LAIR_CORPSE), None));
    assert!(rt.kill(lid(LAIR_BANDIT), None));
    rt.cell_hidden(lid(LAIR), &refs);
    come_back(&mut rt, &w, 1000.0);
    assert!(!rt.is_dead(lid(LAIR_BANDIT)));
    assert!(rt.is_dead(lid(LAIR_CORPSE)), "it starts dead");
}

#[test]
fn a_save_taken_before_the_runtime_followed_a_reset_holds_what_it_brought_back() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    rt.cell_shown(lid(LAIR));
    for r in lair_refs() {
        rt.reference_loaded(r);
    }
    assert!(rt.kill(lid(LAIR_BANDIT), None));
    rt.cell_hidden(lid(LAIR), &lair_refs());
    pass(&mut rt, 100.0);
    // The world resets the cell; the runtime has not had its frame.
    w.cell_assembled(lid(LAIR));
    let snap = rt.snapshot();
    let mut copy = runtime_on(world());
    copy.restore(&snap);
    assert!(!copy.is_dead(lid(LAIR_BANDIT)));
}

fn wilds_cleared(rt: &mut Runtime) -> Vec<sky_loadorder::GlobalFormId> {
    let refs: Vec<_> = [WILDS_CAMPER, WILDS_WOLF].iter().map(|&r| lid(r)).collect();
    rt.cell_shown(lid(WILDS_HOME));
    for &r in &refs {
        rt.reference_loaded(r);
    }
    refs
}

#[test]
fn a_persistent_actor_respawns_with_the_cell_it_stands_in() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    rt.set_player_level(15);
    let refs = wilds_cleared(&mut rt);
    for &r in &refs {
        assert!(rt.kill(r, None));
    }
    rt.set_reference_placement(lid(WILDS_WOLF), [500.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    rt.cell_hidden(lid(WILDS_HOME), &refs);
    // Both are dead and hostile: cleared, 300 hours, not 100.
    pass(&mut rt, 299.0);
    w.cell_assembled(lid(WILDS_HOME));
    pass(&mut rt, 0.0);
    assert!(refs.iter().all(|&r| rt.is_dead(r)), "too soon");
    pass(&mut rt, 1.0);
    w.cell_assembled(lid(WILDS_HOME));
    pass(&mut rt, 0.0);
    // The persistent wolf of the worldspace's persistent cell is back
    // where it was placed, with the camper of the cell itself.
    for &r in &refs {
        assert!(!rt.is_dead(r), "{r:?}");
    }
    assert_eq!(rt.placement(lid(WILDS_WOLF)).unwrap().position, LAIR_AT);
    assert!(rt.actor_value(lid(WILDS_WOLF), "health").unwrap() > 0.0);
    assert!(rt.take_changed_references().contains(&lid(WILDS_WOLF)));
}

#[test]
fn a_persistent_actor_with_no_cell_to_reset_stays_dead() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    // Standing in no cell a plugin defines: nothing resets it. One in a
    // cell of a zone that never resets stays too.
    for r in [WILDS_LOST, WILDS_STELE] {
        rt.reference_loaded(lid(r));
        assert!(rt.kill(lid(r), None));
    }
    rt.cell_shown(lid(WILDS_WARD));
    rt.cell_hidden(lid(WILDS_WARD), &[lid(WILDS_STELE)]);
    pass(&mut rt, 1000.0);
    for cell in [WILDS_WARD, WILDS_HOME, WILDS_PERSISTENT] {
        w.cell_assembled(lid(cell));
    }
    pass(&mut rt, 0.0);
    assert!(rt.is_dead(lid(WILDS_LOST)));
    assert!(rt.is_dead(lid(WILDS_STELE)));
}

#[test]
fn a_persistent_actor_in_a_cells_persistent_group_respawns_with_the_cell() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    rt.cell_shown(lid(LAIR));
    let refs = [lair_refs(), vec![lid(LAIR_GUARD)]].concat();
    for &r in &refs {
        rt.reference_loaded(r);
    }
    assert!(rt.kill(lid(LAIR_GUARD), None));
    rt.cell_hidden(lid(LAIR), &refs);
    come_back(&mut rt, &w, 100.0);
    assert!(!rt.is_dead(lid(LAIR_GUARD)));
}

#[test]
fn a_cell_is_cleared_only_when_its_persistent_hostiles_are_dead_too() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    wilds_cleared(&mut rt);
    // The camper is dead; the wolf, a persistent actor standing in the
    // cell, is not: a save made now has the cell shown, not cleared.
    assert!(rt.kill(lid(WILDS_CAMPER), None));
    let snap = rt.snapshot();
    assert_eq!(snap.resets.left, [(lid(WILDS_HOME), 0.0, false)]);
    assert!(rt.kill(lid(WILDS_WOLF), None));
    let snap = rt.snapshot();
    assert_eq!(snap.resets.left, [(lid(WILDS_HOME), 0.0, true)]);
}

#[test]
fn an_actor_that_stands_in_its_record_cell_levels_anew_with_its_inventory() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    rt.set_player_level(10);
    rt.cell_shown(lid(WILDS_HOME));
    let refs = [lid(WILDS_CAMPER), lid(WILDS_WOLF)];
    for &r in &refs {
        rt.reference_loaded(r);
        rt.fill_inventory(r);
        rt.add_item(r, lid(LOOT_HIGH), 5);
    }
    // Moved into the very cell it stands in (the AI walked it out and
    // back): not away from home. A persistent actor stands in a grid
    // cell, not its record's persistent cell.
    rt.set_reference_location(lid(WILDS_CAMPER), [0.0; 3], [0.0; 3], lid(WILDS_HOME));
    rt.set_reference_location(lid(WILDS_WOLF), [0.0; 3], [0.0; 3], lid(WILDS_HOME));
    rt.set_player_level(25);
    rt.cell_hidden(lid(WILDS_HOME), &refs);
    pass(&mut rt, 100.0);
    w.cell_assembled(lid(WILDS_HOME));
    pass(&mut rt, 0.0);
    for &r in &refs {
        rt.fill_inventory(r);
        assert_eq!(rt.item_count(r, lid(LOOT_HIGH)), 1, "{r:?} rolled again");
        assert_eq!(rt.item_count(r, lid(LOOT_LOW)), 0);
    }
}

#[test]
fn a_reset_chest_forgets_its_items_improvements_and_charge() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    lair_cleared(&mut rt);
    let chest = lid(LAIR_CHEST);
    let form = lid(LAIR_BOX);
    rt.add_item(chest, form, 1);
    let mut snap = rt.snapshot();
    snap.crafting.tempered.push((chest, form, vec![4]));
    snap.magic.charges.push((chest, form, 5.0));
    rt.restore(&snap);
    come_back(&mut rt, &w, 24.0 * 40.0);
    assert!(rt.tempered(chest, form).is_empty());
    assert_eq!(rt.weapon_charge(chest, form, 100.0), 100.0);
}

#[test]
fn a_reset_gives_a_body_back_to_the_dead_who_respawn() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    lair_cleared(&mut rt);
    let mut snap = rt.snapshot();
    snap.bodies = vec![sky_runtime::actor_bodies::Body {
        actor: lid(LAIR_BANDIT),
        alpha: 0.0,
        target: 0.0,
        stage: 4,
        pile: None,
    }];
    rt.restore(&snap);
    assert!(!rt.is_shown(lid(LAIR_BANDIT)));
    come_back(&mut rt, &w, 1000.0);
    assert!(rt.bodies().is_empty() && rt.is_shown(lid(LAIR_BANDIT)));
}

/// The living keep what a script did to them, those who would respawn
/// were they dead (the bandit, the guard) as well.
#[test]
fn a_reset_leaves_the_bodies_of_the_living() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    rt.cell_shown(lid(LAIR));
    let faded = [LAIR_BANDIT, LAIR_BOSS, LAIR_HERMIT, LAIR_GUARD];
    for a in faded {
        rt.reference_loaded(lid(a));
        let actor = ObjRef::new(form_handle(lid(a)), "Actor");
        call(
            &mut rt,
            actor,
            "SetAlpha",
            vec![sky_papyrus::Value::Float(0.0)],
        );
    }
    rt.cell_hidden(lid(LAIR), &lair_refs());
    come_back(&mut rt, &w, 1000.0);
    let left: Vec<_> = rt.bodies().iter().map(|b| b.actor).collect();
    assert_eq!(left, faded.map(lid));
}
