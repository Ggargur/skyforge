//! Looking at a leveled actor against deciding it (#326): an alias search
//! over every persistent reference keeps no level and fixes no zone, the
//! zone is fixed when the player enters it, and a reference's level is
//! kept when it is loaded or a script changes it.

use std::sync::Arc;

use crate::common::{call, game_scripts, library, world_of};
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_runtime::{Runtime, form_handle};
use sky_world::World;
use sky_world::leveling_fixture::*;

/// The quest in `Search.esp` (plugin 1).
const QUEST: u32 = 0x100;

/// A quest of one alias: any persistent reference in the bandits'
/// faction, so every candidate actor is looked at.
fn search_plugin() -> Vec<u8> {
    let mut f = tes4(0, 0, &["Leveling.esm"], None);
    // `GetInFaction(BanditFaction) == 1`.
    let mut ctda = vec![0u8; 4];
    ctda.extend(1.0f32.to_le_bytes());
    ctda.extend(71u16.to_le_bytes());
    ctda.extend([0, 0]);
    ctda.extend(BANDIT_FACTION.to_le_bytes());
    ctda.extend([0u8; 16]);
    let quest = [
        sub(b"EDID", &zstr("Search")),
        sub(b"DNAM", &[0u8; 12]),
        sub(b"ALST", &0u32.to_le_bytes()),
        sub(b"ALID", &zstr("Bandit")),
        sub(b"FNAM", &0u32.to_le_bytes()),
        sub(b"CTDA", &ctda),
        sub(b"ALED", &[]),
    ]
    .concat();
    f.extend(group(
        *b"QUST",
        0,
        &record(b"QUST", 0, 0x0100_0000 | QUEST, &quest),
    ));
    f
}

fn world() -> Arc<World<'static>> {
    world_of(vec![
        ("Leveling.esm", leveling_plugin()),
        ("Search.esp", search_plugin()),
    ])
}

fn quest() -> GlobalFormId {
    GlobalFormId::new(1, QUEST)
}

fn runtime_on(world: Arc<World<'static>>) -> Runtime {
    let mut src = MemorySource::default();
    for s in library().iter().chain(game_scripts().iter()) {
        src.insert(s.name(), s.build());
    }
    let mut rt = Runtime::new(world, src, MemoryLog::default());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt.attach_leveling();
    rt
}

fn search(rt: &mut Runtime) {
    assert!(rt.start_quest(quest()), "the search finds a bandit");
    rt.run_ops(1_000_000);
    assert!(rt.alias_ref(quest(), 0).is_some());
}

fn untouched(w: &World<'_>) {
    let locks = w.leveling().locks();
    assert!(locks.zones.is_empty(), "{:?}", locks.zones);
    assert!(locks.references.is_empty(), "{:?}", locks.references);
}

fn zone_level(w: &World<'_>, zone: u32) -> Option<u16> {
    w.leveling().locks().zones.get(&lid(zone)).copied()
}

fn actor(id: u32) -> ObjRef {
    ObjRef {
        class: "Actor".into(),
        handle: form_handle(lid(id)),
    }
}

#[test]
fn a_search_keeps_nothing_and_the_zone_is_fixed_at_the_entry() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    rt.set_player_level(3);
    search(&mut rt);
    untouched(&w);

    rt.set_player_level(20);
    rt.cell_shown(lid(WILDS_HOME));
    assert_eq!(zone_level(&w, ZONE_OPEN), Some(20));
    rt.reference_loaded(lid(WILDS_WOLF));
    assert_eq!(w.leveling().kept(lid(WILDS_WOLF)), Some(20));
    assert_eq!(rt.actor_level(lid(WILDS_WOLF)), Some(20));
    // Others were only looked at.
    assert_eq!(w.leveling().kept(lid(WILDS_STELE)), None);
}

#[test]
fn a_look_agrees_with_the_decision_at_the_same_levels() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    rt.set_player_level(12);
    let level = rt.actor_level(lid(CAVE_HARD));
    let spells = rt.actor_spells(lid(CAVE_HARD));
    let health = rt.actor_values(lid(CAVE_HARD)).map(|v| v.get("health"));
    assert_eq!(rt.actor_spells(lid(CAVE_HARD)), spells, "the same again");
    untouched(&w);

    rt.cell_shown(lid(CAVE));
    rt.reference_loaded(lid(CAVE_HARD));
    assert_eq!(rt.actor_level(lid(CAVE_HARD)), level);
    assert_eq!(rt.actor_spells(lid(CAVE_HARD)), spells);
    assert_eq!(
        rt.actor_values(lid(CAVE_HARD)).map(|v| v.get("health")),
        health
    );
    // Kept from here on.
    rt.set_player_level(40);
    assert_eq!(rt.actor_level(lid(CAVE_HARD)), level);
    assert_eq!(rt.actor_spells(lid(CAVE_HARD)), spells);
}

#[test]
fn a_look_follows_the_player_until_something_decides() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    rt.set_player_level(3);
    assert_eq!(rt.actor_spells(lid(CAVE_PLAIN)), [lid(SPELL_LOW)]);
    rt.set_player_level(25);
    assert_eq!(rt.actor_spells(lid(CAVE_PLAIN)), [lid(SPELL_HIGH)]);
    assert_eq!(rt.actor_level(lid(CAVE_PLAIN)), Some(25));
    untouched(&w);
}

#[test]
fn a_script_that_gives_keeps_the_actors_level_and_no_zone() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    rt.set_player_level(12);
    let chest = actor(WILDS_WOLF);
    // Reading what it carries moves nothing in.
    let loot = Value::Object(ObjRef {
        class: "Form".into(),
        handle: form_handle(lid(LOOT_LOW)),
    });
    let n = call(&mut rt, chest.clone(), "GetItemCount", vec![loot.clone()]);
    assert!(matches!(n, Value::Int(1)), "{n:?}");
    assert!(!rt.is_filled(lid(WILDS_WOLF)));
    untouched(&w);

    call(
        &mut rt,
        chest,
        "AddItem",
        vec![loot, Value::Int(1), Value::Bool(true)],
    );
    assert_eq!(rt.item_count(lid(WILDS_WOLF), lid(LOOT_LOW)), 2);
    assert_eq!(w.leveling().kept(lid(WILDS_WOLF)), Some(12));
    assert_eq!(zone_level(&w, ZONE_OPEN), None);

    // The zone is still the entry's to fix.
    rt.set_player_level(30);
    rt.cell_shown(lid(WILDS_HOME));
    assert_eq!(zone_level(&w, ZONE_OPEN), Some(30));
    assert_eq!(rt.actor_level(lid(WILDS_WOLF)), Some(12));
}

#[test]
fn a_save_between_the_look_and_the_entry_decides_nothing() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    rt.set_player_level(3);
    search(&mut rt);
    let snap = rt.snapshot();
    assert!(snap.progression.locks.zones.is_empty());
    assert!(snap.progression.locks.references.is_empty());

    let w2 = world();
    let mut back = runtime_on(w2.clone());
    back.restore(&snap);
    back.set_player_level(20);
    back.cell_shown(lid(WILDS_HOME));
    back.reference_loaded(lid(WILDS_WOLF));
    assert_eq!(zone_level(&w2, ZONE_OPEN), Some(20));
    assert_eq!(back.actor_level(lid(WILDS_WOLF)), Some(20));
}

/// A save written before #326 holds the zones and references a search
/// kept: they stay as saved.
#[test]
fn zones_an_older_save_kept_stay_kept() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    let mut snap = rt.snapshot();
    snap.progression.locks.zones.insert(lid(ZONE_OPEN), 4);
    snap.progression.locks.references.insert(lid(WILDS_WOLF), 4);
    rt.restore(&snap);
    rt.set_player_level(20);
    rt.cell_shown(lid(WILDS_HOME));
    rt.reference_loaded(lid(WILDS_WOLF));
    assert_eq!(zone_level(&w, ZONE_OPEN), Some(4));
    assert_eq!(rt.actor_level(lid(WILDS_WOLF)), Some(4));
}
