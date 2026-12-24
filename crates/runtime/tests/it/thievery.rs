//! Locks, lockpicking and pickpocketing in the runtime: keys, the
//! minigame's start, broken picks, experience, the perks that change
//! them, the crimes, `OnLockStateChanged`, and the save. Synthetic
//! records: `sky_world::item_fixture` with a locked, owned chest, and a
//! plugin of thief's perks.
use crate::common;

use std::sync::Arc;

use common::{call, game_scripts, library, vmad, world_of};
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::testutil::{Func, Script};
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_records::perk::entry_point as ep;
use sky_runtime::lockpicking::{LockAttempt, LockLevel, LockpickGame, PickStep};
use sky_runtime::pickpocket::{PickpocketTry, Pickpocketed};
use sky_runtime::{Message, Runtime, RuntimeSnapshot, form_handle};
use sky_world::World;
use sky_world::item_fixture::*;
use sky_world::perk_fixture as px;

/// The thief's perks (`Thief.esp`, the third plugin; the crime faction
/// is the second's). In the file their ids carry the plugin's own index
/// (1: after its one master).
const SWEET_SPOT: u32 = 0x800;
const QUICK_HANDS: u32 = 0x801;
const WAX_KEY: u32 = 0x802;
const UNBREAKABLE: u32 = 0x803;
const LIGHT_FINGERS: u32 = 0x804;
const CUTPURSE: u32 = 0x805;
const MISDIRECTION: u32 = 0x806;
const OWN: u32 = 0x0100_0000;

const LT: u8 = 0x80;
const GET_LOCK_LEVEL: u16 = 65;
const GET_IS_ID: u16 = 72;

fn thief(local: u32) -> GlobalFormId {
    GlobalFormId::new(2, local)
}

fn crime_faction() -> GlobalFormId {
    GlobalFormId::new(1, px::CRIME_FACTION)
}

/// A `CTDA` with an operator.
fn ctda(op: u8, value: f32, function: u16, p1: u32) -> Vec<u8> {
    let mut c = px::ctda(false, value, function, p1);
    // The data follows the subrecord's 6-byte header.
    c[6] = op;
    c
}

fn thief_plugin() -> Vec<u8> {
    let float = |e: u8, f: u8, v: f32, tabs: &[(u8, Vec<u8>)]| px::entry(e, f, 0, v, tabs);
    let perks = [
        px::perk(
            OWN | SWEET_SPOT,
            "NoviceLocksTest",
            true,
            &[float(
                ep::MOD_LOCKPICK_SWEET_SPOT,
                px::FN_MULTIPLY,
                2.0,
                &[(1, ctda(LT, 50.0, GET_LOCK_LEVEL, 0))],
            )],
        ),
        px::perk(
            OWN | QUICK_HANDS,
            "QuickHandsTest",
            true,
            &[float(
                ep::MOD_LOCKPICKING_CRIME_CHANCE,
                px::FN_SET,
                0.0,
                &[],
            )],
        ),
        px::perk(
            OWN | WAX_KEY,
            "WaxKeyTest",
            true,
            &[float(
                ep::MOD_LOCKPICKING_KEY_REWARD_CHANCE,
                px::FN_SET,
                100.0,
                &[],
            )],
        ),
        px::perk(
            OWN | UNBREAKABLE,
            "UnbreakableTest",
            true,
            &[float(ep::MAKE_LOCKPICKS_UNBREAKABLE, px::FN_SET, 1.0, &[])],
        ),
        px::perk(
            OWN | LIGHT_FINGERS,
            "LightFingersTest",
            true,
            &[float(ep::MOD_PICKPOCKET_CHANCE, px::FN_ADD, 20.0, &[])],
        ),
        px::perk(
            OWN | CUTPURSE,
            "CutpurseTest",
            true,
            &[float(
                ep::MOD_PICKPOCKET_CHANCE,
                px::FN_ADD,
                50.0,
                &[(2, px::ctda(false, 1.0, GET_IS_ID, COIN))],
            )],
        ),
        px::perk(
            OWN | MISDIRECTION,
            "MisdirectionTest",
            true,
            &[float(
                ep::CAN_PICKPOCKET_EQUIPPED_ITEM,
                px::FN_SET,
                1.0,
                &[],
            )],
        ),
    ]
    .concat();
    let mut f = tes4(0, 0, &["Items.esm"], None);
    f.extend(group(*b"PERK", 0, &perks));
    f
}

/// `XLOC`: level, key, flags.
fn xloc(level: u8, key: u32, flags: u8) -> Vec<u8> {
    let mut d = vec![level, 0, 0, 0];
    d.extend(key.to_le_bytes());
    d.extend([flags, 0, 0, 0]);
    d.extend([0u8; 8]);
    sub(b"XLOC", &d)
}

fn lock_script() -> Script {
    Script::new("LockScript").extends("ObjectReference").func(
        "",
        "OnLockStateChanged",
        Func::new("None")
            .locals(&[("::NoneVar", "None")])
            .code("CallStatic Debug Trace ::NoneVar \"lock changed\" 0"),
    )
}

/// The chest locked at `level` with the chest key, owned by the NPC.
fn world(level: u8, flags: u8) -> Arc<World<'static>> {
    let script = sub(
        b"VMAD",
        &vmad(&[("LockScript", Vec::<(&str, common::P)>::new())]),
    );
    let chest = [
        xloc(level, KEY, flags),
        sub(b"XOWN", &NPC.to_le_bytes()),
        script,
    ];
    world_of(vec![
        ("Items.esm", items_plugin_with(&chest)),
        ("Perks.esp", px::perk_plugin()),
        ("Thief.esp", thief_plugin()),
    ])
}

fn booted(level: u8, flags: u8) -> (Runtime, MemoryLog) {
    let mut src = MemorySource::default();
    for s in library()
        .iter()
        .chain(game_scripts().iter())
        .chain([lock_script()].iter())
    {
        src.insert(s.name(), s.build());
    }
    let log = MemoryLog::default();
    let mut rt = Runtime::new(world(level, flags), src, log.clone());
    rt.start_new_game().expect("startup");
    rt.reference_loaded(iid(ROOM_CHEST));
    rt.reference_loaded(iid(ROOM_NPC));
    rt.run_ops(1_000_000);
    rt.take_messages();
    rt.set_crime_faction(iid(ROOM_NPC), Some(crime_faction()));
    (rt, log)
}

/// `OnLockStateChanged` events the chest's script heard since the last
/// call.
fn lock_events(rt: &mut Runtime) -> usize {
    rt.run_ops(1_000_000);
    rt.take_messages()
        .iter()
        .filter(|m| matches!(m, Message::Trace { text, .. } if text == "lock changed"))
        .count()
}

fn picks(rt: &Runtime) -> u32 {
    rt.item_count(rt.player(), rt.lockpick_form())
}

/// Starts picking the chest; panics unless the menu would open.
fn begin(rt: &mut Runtime) -> LockpickGame {
    match rt.begin_lockpick(iid(ROOM_CHEST), 0.0, 0.5) {
        LockAttempt::Pick(g) => g,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_lock_opens_with_its_key_and_tells_its_scripts() {
    let (mut rt, _) = booted(50, 0);
    let chest = iid(ROOM_CHEST);
    assert_eq!(rt.lock_level_of(chest), Some(LockLevel::Adept));
    // No key, no picks.
    assert_eq!(rt.begin_lockpick(chest, 0.0, 0.5), LockAttempt::NoLockpicks);
    let me = rt.player();
    rt.add_item(me, iid(KEY), 1);
    assert_eq!(
        rt.begin_lockpick(chest, 0.0, 0.5),
        LockAttempt::OpenedWithKey(iid(KEY))
    );
    assert_eq!(rt.lock_level_of(chest), None);
    assert_eq!(rt.begin_lockpick(chest, 0.0, 0.5), LockAttempt::Unlocked);
    assert_eq!(lock_events(&mut rt), 1);
    // Locking it again is a change too; locking a locked one is not.
    assert!(rt.set_locked(chest, true));
    assert!(rt.set_locked(chest, true));
    assert_eq!(lock_events(&mut rt), 1);
}

#[test]
fn a_lock_that_needs_its_key_cannot_be_picked() {
    let (mut rt, _) = booted(255, 0);
    let me = rt.player();
    let pick = rt.lockpick_form();
    rt.add_item(me, pick, 5);
    assert_eq!(
        rt.lock_level_of(iid(ROOM_CHEST)),
        Some(LockLevel::RequiresKey)
    );
    assert_eq!(
        rt.begin_lockpick(iid(ROOM_CHEST), 0.0, 0.5),
        LockAttempt::NeedsKey
    );
}

#[test]
fn a_leveled_lock_starts_at_its_own_level() {
    // The player is level 1 until levelling exists: a leveled lock is
    // at its own band (the bands it rises through are unit-tested).
    let (rt, _) = booted(25, sky_records::world::LOCK_LEVELED);
    assert_eq!(
        rt.lock_level_of(iid(ROOM_CHEST)),
        Some(LockLevel::Apprentice)
    );
}

#[test]
fn the_skill_and_the_lock_level_perks_size_the_sweet_spot() {
    let (mut rt, _) = booted(25, 0);
    let me = rt.player();
    let pick = rt.lockpick_form();
    rt.add_item(me, pick, 5);
    rt.set_actor_value(me, "lockpicking", 15.0);
    let plain = begin(&mut rt).geometry;
    assert_eq!(plain.level, LockLevel::Apprentice);
    rt.set_actor_value(me, "lockpicking", 100.0);
    let skilled = begin(&mut rt).geometry;
    assert!(skilled.sweet > plain.sweet && skilled.partial > plain.partial);
    // The perk's tab runs on the lock: under 50, it doubles.
    assert!(rt.add_perk(me, thief(SWEET_SPOT)));
    let perked = begin(&mut rt).geometry;
    assert!((perked.sweet - 2.0 * skilled.sweet).abs() < 1e-3);
}

#[test]
fn picking_breaks_picks_gives_experience_once_and_is_a_crime_when_seen() {
    let (mut rt, _) = booted(1, 0);
    let me = rt.player();
    let chest = iid(ROOM_CHEST);
    let pick = rt.lockpick_form();
    rt.add_item(me, pick, 2);
    let faction = crime_faction();
    let npc = iid(ROOM_NPC);
    // Strain the pick off the sweet spot until it breaks.
    let mut game = begin(&mut rt);
    game.move_pick(90.0);
    game.center = -60.0;
    let mut broke = false;
    for _ in 0..1000 {
        if game.step(0.05, true) == PickStep::Broke {
            broke = true;
            break;
        }
    }
    assert!(broke);
    let xp = rt.skill_xp("lockpicking");
    let b = rt.lockpick_broke(chest, &[npc]);
    assert_eq!(b.picks_left, 1);
    assert_eq!(b.crime, Some((faction, 5)));
    assert!(
        rt.skill_xp("lockpicking") > xp,
        "a broken pick teaches a little"
    );
    // Picked: unlocked, experience, the crime again.
    let xp = rt.skill_xp("lockpicking");
    let p = rt.lockpick_succeeded(chest, &[npc]);
    assert_eq!(p.crime, Some((faction, 5)));
    assert_eq!(p.key, None, "no Wax Key");
    assert!(rt.skill_xp("lockpicking") > xp);
    assert!(rt.lock_was_picked(chest));
    assert_eq!(rt.lock_level_of(chest), None);
    assert_eq!(lock_events(&mut rt), 1);
    // Locked and picked again: no more experience; unseen, no crime.
    rt.set_locked(chest, true);
    let xp = rt.skill_xp("lockpicking");
    let p = rt.lockpick_succeeded(chest, &[]);
    assert_eq!(p.crime, None);
    assert_eq!(rt.skill_xp("lockpicking"), xp);
    assert_eq!(picks(&rt), 1);
    // Two locks picked, though one and the same.
    assert_eq!(rt.query_stat("Locks Picked"), 2);
    assert_eq!(rt.query_stat("Trespasses"), 2);
    assert_eq!(rt.query_stat("Total Lifetime Bounty"), 10);
    assert_eq!(rt.query_stat("Largest Bounty"), 10);
}

#[test]
fn quick_hands_wax_key_and_unbreakable() {
    let (mut rt, _) = booted(1, 0);
    let me = rt.player();
    let chest = iid(ROOM_CHEST);
    let pick = rt.lockpick_form();
    rt.add_item(me, pick, 1);
    for p in [QUICK_HANDS, WAX_KEY, UNBREAKABLE] {
        assert!(rt.add_perk(me, thief(p)));
    }
    let mut game = begin(&mut rt);
    assert!(game.unbreakable);
    game.center = -60.0;
    game.move_pick(90.0);
    for _ in 0..1000 {
        assert_ne!(game.step(0.05, true), PickStep::Broke);
    }
    let p = rt.lockpick_succeeded(chest, &[iid(ROOM_NPC)]);
    assert_eq!(p.crime, None, "Quick Hands");
    assert_eq!(p.key, Some(iid(KEY)), "Wax Key");
    assert_eq!(rt.item_count(me, iid(KEY)), 1);
}

#[test]
fn the_pick_in_hand_and_the_locks_picked_survive_a_save() {
    let (mut rt, _) = booted(1, 0);
    rt.set_lockpick_health(0.25);
    rt.lockpick_succeeded(iid(ROOM_CHEST), &[]);
    let snap: RuntimeSnapshot = rt.snapshot();
    assert_eq!(snap.lockpicking.picked, vec![iid(ROOM_CHEST)]);
    let (mut other, _) = booted(1, 0);
    other.restore(&snap);
    assert!((other.lockpick_health() - 0.25).abs() < 1e-6);
    assert!(other.lock_was_picked(iid(ROOM_CHEST)));
    assert_eq!(other.lock_level_of(iid(ROOM_CHEST)), None);
}

/// `Owned.esp`: the item room again, owned by the NPC (`XOWN`), so
/// coming into it uninvited is a trespass.
fn owned_room_plugin() -> Vec<u8> {
    let body = [
        sub(b"EDID", &zstr("ItemRoom")),
        sub(b"FULL", &zstr("Item Room")),
        sub(b"DATA", &[1, 0]),
        sub(b"XOWN", &NPC.to_le_bytes()),
    ]
    .concat();
    let cell = record(b"CELL", 0, ROOM, &body);
    let mut f = tes4(0, 0, &["Items.esm"], None);
    f.extend(group(
        *b"CELL",
        0,
        &group([0; 4], 2, &group([0; 4], 3, &cell)),
    ));
    f
}

/// The item room owned, its chest standing in for a locked door into it.
fn owned_room() -> Runtime {
    let chest = [xloc(1, KEY, 0), sub(b"XOWN", &NPC.to_le_bytes())];
    let world = world_of(vec![
        ("Items.esm", items_plugin_with(&chest)),
        ("Perks.esp", px::perk_plugin()),
        ("Owned.esp", owned_room_plugin()),
    ]);
    let mut src = MemorySource::default();
    for s in library().iter().chain(game_scripts().iter()) {
        src.insert(s.name(), s.build());
    }
    let mut rt = Runtime::new(world, src, MemoryLog::default());
    rt.start_new_game().expect("startup");
    rt.reference_loaded(iid(ROOM_CHEST));
    rt.run_ops(1_000_000);
    rt.take_messages();
    rt
}

#[test]
fn a_picked_door_is_a_trespass_until_its_owner_unlocks_it() {
    let mut rt = owned_room();
    let (room, door) = (iid(ROOM), iid(ROOM_CHEST));
    assert!(rt.private_cell(room));
    // Locked: coming in through it is a trespass; unlocked, it is not.
    assert!(rt.trespass_in(room, Some(door)));
    rt.set_locked(door, false);
    assert!(!rt.trespass_in(room, Some(door)));
    // Picked open: coming in through it is a trespass.
    rt.set_locked(door, true);
    rt.lockpick_succeeded(door, &[]);
    assert!(rt.lock_was_picked(door));
    assert!(rt.trespass_in(room, Some(door)));
    // Picked, then its owner unlocks it (`Lock(false)`, the door already
    // open): through it is no trespass, though the lock stays picked.
    rt.set_locked(door, true);
    rt.lockpick_succeeded(door, &[]);
    rt.set_locked(door, false);
    assert!(rt.lock_was_picked(door));
    assert!(!rt.trespass_in(room, Some(door)));
}

#[test]
fn set_public_opens_and_closes_an_owned_room_and_is_saved() {
    let mut rt = owned_room();
    let (room, door) = (iid(ROOM), iid(ROOM_CHEST));
    assert!(rt.private_cell(room));
    let set = |rt: &mut Runtime, on: bool| {
        let cell = ObjRef::new(form_handle(room), "Cell");
        call(rt, cell, "SetPublic", vec![Value::Bool(on)]);
    };
    set(&mut rt, true);
    assert!(!rt.private_cell(room) && rt.made_public(room));
    assert!(!rt.trespass_in(room, Some(door)));
    let save = rt.snapshot();
    set(&mut rt, false);
    assert!(rt.private_cell(room) && !rt.made_public(room));
    rt.restore(&save);
    assert!(!rt.private_cell(room), "the save's");
}

#[test]
fn a_picked_door_counts_for_one_entry_only() {
    let mut rt = owned_room();
    let (room, door) = (iid(ROOM), iid(ROOM_CHEST));
    rt.lockpick_succeeded(door, &[]);
    assert!(rt.trespass_in(room, Some(door)));
    // Out and back in through it, still unlocked: no trespass.
    assert!(!rt.trespass_in(room, Some(door)));
    // Picked again, then the player comes in some other way first.
    rt.set_locked(door, true);
    rt.lockpick_succeeded(door, &[]);
    assert!(!rt.trespass_in(room, None));
    assert!(!rt.trespass_in(room, Some(door)));
    // A save forgets it: a picked lock is never a trespass after a load.
    rt.set_locked(door, true);
    rt.lockpick_succeeded(door, &[]);
    let snap: RuntimeSnapshot = rt.snapshot();
    let mut other = owned_room();
    other.restore(&snap);
    assert!(!other.trespass_in(room, Some(door)));
}

fn try_take(form: u32, count: u32) -> PickpocketTry {
    PickpocketTry {
        victim: iid(ROOM_NPC),
        form: iid(form),
        count,
        placing: false,
        detected: false,
        equipped: false,
    }
}

#[test]
fn the_pickpocket_chance_follows_the_settings_and_the_perks() {
    let (mut rt, _) = booted(1, 0);
    let me = rt.player();
    rt.set_actor_value(me, "pickpocket", 15.0);
    rt.set_actor_value(iid(ROOM_NPC), "pickpocket", 15.0);
    // (20 + 15) − (20 + 15) / 4 − 4 × 9 (the sword's weight) = −9.75.
    assert_eq!(rt.pickpocket_chance(&try_take(SWORD, 1)), 0.0);
    // A potion weighs 0.5: 26.25 − 2.
    let potion = rt.pickpocket_chance(&try_take(POTION, 1));
    assert!((potion - 24.25).abs() < 1e-3, "{potion}");
    // Seen: 25 less.
    let seen = PickpocketTry {
        detected: true,
        ..try_take(POTION, 1)
    };
    assert_eq!(rt.pickpocket_chance(&seen), 0.0);
    assert!(rt.add_perk(me, thief(LIGHT_FINGERS)));
    assert!((rt.pickpocket_chance(&try_take(POTION, 1)) - 44.25).abs() < 1e-3);
    // Cutpurse's tab runs on the item; the most is 90.
    assert!(rt.add_perk(me, thief(CUTPURSE)));
    assert!((rt.pickpocket_chance(&try_take(POTION, 1)) - 44.25).abs() < 1e-3);
    assert!((rt.pickpocket_chance(&try_take(COIN, 1)) - 90.0).abs() < 1e-3);
}

#[test]
fn a_failed_pickpocket_is_a_crime_and_the_victim_refuses_for_two_days() {
    let (mut rt, _) = booted(1, 0);
    let me = rt.player();
    let npc = iid(ROOM_NPC);
    rt.fill_inventory(npc);
    rt.set_actor_value(me, "pickpocket", 0.0);
    // The sword weighs too much: no chance.
    let r = rt.pickpocket(&try_take(SWORD, 1), &[]);
    assert_eq!(
        r,
        Pickpocketed::Caught {
            crime: Some((crime_faction(), 25))
        }
    );
    assert!(rt.pickpocket_refused(npc));
    assert_eq!(
        rt.pickpocket(&try_take(SWORD, 1), &[]),
        Pickpocketed::Refused
    );
    let snap = rt.snapshot();
    assert_eq!(snap.pickpocket.caught.len(), 1);
    rt.advance_time(std::time::Duration::ZERO, false, 49.0);
    assert!(!rt.pickpocket_refused(npc));
}

#[test]
fn a_pickpocket_takes_stolen_items_and_teaches_by_their_value() {
    let (mut rt, _) = booted(1, 0);
    let me = rt.player();
    let npc = iid(ROOM_NPC);
    rt.fill_inventory(npc);
    rt.set_actor_value(me, "pickpocket", 50.0);
    rt.add_perk(me, thief(LIGHT_FINGERS));
    // The sword is worn: it stays without a perk, and while seen.
    let worn = PickpocketTry {
        equipped: true,
        ..try_take(SWORD, 1)
    };
    assert_eq!(rt.pickpocket(&worn, &[]), Pickpocketed::NotAllowed);
    assert!(rt.add_perk(me, thief(MISDIRECTION)));
    let seen = PickpocketTry {
        detected: true,
        ..worn
    };
    assert_eq!(rt.pickpocket(&seen, &[]), Pickpocketed::NotAllowed);
    // 90%: tried until it works (the victim forgets in two days).
    let mut taken = None;
    for _ in 0..50 {
        match rt.pickpocket(&worn, &[]) {
            Pickpocketed::Taken { count, .. } => {
                taken = Some(count);
                break;
            }
            Pickpocketed::Caught { .. } => {
                rt.advance_time(std::time::Duration::ZERO, false, 49.0);
            }
            other => panic!("{other:?}"),
        }
    }
    assert_eq!(taken, Some(1));
    let inv = rt.inventory(me);
    assert_eq!(inv.stolen_count(iid(SWORD)), 1);
    for stat in ["Pockets Picked", "Items Pickpocketed", "Items Stolen"] {
        assert_eq!(rt.query_stat(stat), 1, "{stat}");
    }
    assert!(rt.skill_xp("pickpocket") > 0.0);
    // Planting: the player's potion goes to the victim.
    rt.add_item(me, iid(POTION), 1);
    let plant = PickpocketTry {
        placing: true,
        ..try_take(POTION, 1)
    };
    let mut placed = false;
    for _ in 0..50 {
        match rt.pickpocket(&plant, &[]) {
            Pickpocketed::Placed { count } => {
                assert_eq!(count, 1);
                placed = true;
                break;
            }
            Pickpocketed::Caught { .. } => {
                rt.advance_time(std::time::Duration::ZERO, false, 49.0);
            }
            other => panic!("{other:?}"),
        }
    }
    assert!(placed);
    assert_eq!(rt.item_count(npc, iid(POTION)), 1);
}
