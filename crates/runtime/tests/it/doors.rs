//! Default activation processing: doors open and close, load doors give a
//! teleport, locks and `BlockActivation` refuse, containers, actors and
//! items report what the original would do. Over the door fixture of
//! `sky_world::testutil` plus a small plugin with a scripted door.
use crate::common;

use std::sync::Arc;

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::testutil::{Func, Script};
use sky_papyrus::{MemoryLog, MemorySource, ObjRef, Value};
use sky_runtime::crime::CrimeEvent;
use sky_runtime::{DefaultAction, Message, Runtime, Target, Teleport, form_handle, handle_target};
use sky_world::World;
use sky_world::testutil::{self as doors, doors_plugin, world_of};

/// `Watch.esp`, mastered on `Doors.esm`: a room with a swing door whose
/// script traces its events.
const WATCHED_DOOR: u32 = 0x0100_0A00;

fn watch_plugin() -> Vec<u8> {
    let mut f = tes4(0, 0, &["Doors.esm"], None);
    let door = common::placed(
        b"REFR",
        WATCHED_DOOR,
        0,
        doors::SWING_DOOR_BASE,
        [0.0; 3],
        None,
        Some(common::vmad(&[("DoorWatch", vec![])])),
    );
    let label = 0x0100_0900u32.to_le_bytes();
    let mut cell = record(
        b"CELL",
        0,
        0x0100_0900,
        &[sub(b"EDID", &zstr("WatchRoom")), sub(b"DATA", &[1, 0])].concat(),
    );
    cell.extend(group(label, 6, &group(label, 9, &door)));
    let subblock = group(0i32.to_le_bytes(), 3, &cell);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    // A crime faction whose (exterior) jail marker is the town's inn door:
    // its `XTEL` leads into the inn, as vanilla's prison markers lead
    // into the jail.
    f.extend(group(
        *b"FACT",
        0,
        &sky_world::perk_fixture::crime_faction_with(
            WATCH_FACTION,
            "CrimeFactionWatch",
            0,
            Some(doors::TOWN_INN_DOOR),
            Some(STOLEN_CHEST),
            Some(EVIDENCE_CHEST),
        ),
    ));
    // A modded one whose jail marker is the inn's front door: its `XTEL`
    // leads outdoors, into the town.
    f.extend(group(
        *b"FACT",
        0,
        &sky_world::perk_fixture::crime_faction_with(
            OUTDOOR_FACTION,
            "CrimeFactionOutdoors",
            0,
            Some(doors::INN_FRONT_DOOR),
            Some(STOLEN_CHEST),
            Some(EVIDENCE_CHEST),
        ),
    ));
    f
}

/// The crime faction whose jail leads outdoors.
const OUTDOOR_FACTION: u32 = 0x0100_0B01;

/// `Watch.esp`'s crime faction.
const WATCH_FACTION: u32 = 0x0100_0B00;
/// Its stolen goods container and the evidence chest.
const STOLEN_CHEST: u32 = 0x0100_0C00;
const EVIDENCE_CHEST: u32 = 0x0100_0C01;

fn watched() -> GlobalFormId {
    GlobalFormId::new(1, 0xA00)
}

/// An event handler `(a: ObjectReference)` that traces `text`.
fn traced(text: &str) -> Func {
    Func::new("None")
        .params(&[("a", "ObjectReference")])
        .locals(&[("::NoneVar", "None")])
        .code(&common::trace(text))
}

fn runtime() -> (Runtime, MemoryLog) {
    let world: Arc<World<'static>> = world_of(vec![
        ("Doors.esm", doors_plugin()),
        ("Watch.esp", watch_plugin()),
    ])
    .expect("world");
    let mut src = MemorySource::default();
    let watch = Script::new("DoorWatch")
        .extends("ObjectReference")
        .func("", "OnActivate", traced("activate"))
        .func("", "OnOpen", traced("open"))
        .func("", "OnClose", traced("close"))
        .func("", "OnTriggerEnter", traced("enter"))
        .func("", "OnTriggerLeave", traced("leave"));
    for s in common::library()
        .iter()
        .chain(common::game_scripts().iter())
        .chain(std::iter::once(&watch))
    {
        src.insert(s.name(), s.build());
    }
    let log = MemoryLog::default();
    let mut rt = Runtime::new(world, src, log.clone());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    (rt, log)
}

fn d(local: u32) -> GlobalFormId {
    doors::gid(local)
}

fn obj(id: GlobalFormId) -> ObjRef {
    ObjRef::new(form_handle(id), "ObjectReference")
}

fn call(rt: &mut Runtime, id: GlobalFormId, name: &str, args: Vec<Value>) -> Value {
    common::call(rt, obj(id), name, args)
}

fn traces(rt: &mut Runtime) -> Vec<String> {
    rt.run_ops(1_000_000);
    rt.take_messages()
        .into_iter()
        .filter_map(|m| match m {
            Message::Trace { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

fn open_state(rt: &Runtime, id: GlobalFormId) -> i32 {
    rt.reference_info(id).expect("reference").open_state
}

fn player_value(rt: &Runtime) -> Value {
    Value::Object(obj(rt.player()))
}

#[test]
fn a_door_swings_open_and_shut_and_tells_its_scripts() {
    let (mut rt, log) = runtime();
    rt.reference_loaded(watched());
    traces(&mut rt);
    let player = rt.player();
    assert_eq!(open_state(&rt, watched()), 3, "doors start closed");
    let a = rt.activate(watched(), Some(player));
    assert_eq!(a.action, DefaultAction::Opened);
    assert_eq!(a.handlers, 1, "OnActivate");
    assert_eq!(open_state(&rt, watched()), 1);
    assert_eq!(traces(&mut rt), ["activate", "open"]);
    let a = rt.activate(watched(), Some(player));
    assert_eq!(a.action, DefaultAction::Closed);
    assert_eq!(open_state(&rt, watched()), 3);
    assert_eq!(traces(&mut rt), ["activate", "close"]);
    assert!(log.entries().is_empty(), "{}", log.text());
}

fn watch_faction() -> GlobalFormId {
    GlobalFormId::new(1, WATCH_FACTION & 0xFF_FFFF)
}

fn chest(local: u32) -> GlobalFormId {
    GlobalFormId::new(1, local & 0xFF_FFFF)
}

#[test]
fn jail_goes_through_the_jail_markers_link_into_the_jail() {
    let (mut rt, _) = runtime();
    let faction = watch_faction();
    rt.send_player_to_jail(faction, true, true);
    let (position, rotation) = doors::INN_ARRIVAL;
    assert_eq!(
        rt.take_crime_events(),
        vec![CrimeEvent::Jailed {
            faction,
            marker: Some(d(doors::TOWN_INN_DOOR)),
            arrival: Some(Teleport {
                door: d(doors::TOWN_INN_DOOR),
                destination: d(doors::INN_FRONT_DOOR),
                position,
                rotation,
            }),
        }]
    );
    assert_eq!(rt.sentence().map(|s| s.days), Some(1));
}

/// A player with a bounty of 280, a sword it stole, a potion and gold.
fn arrested() -> (Runtime, GlobalFormId, [GlobalFormId; 3]) {
    let (mut rt, _) = runtime();
    let faction = watch_faction();
    let player = rt.player();
    let [sword, potion, gold] = [
        GlobalFormId::new(0, 0x12EB7),
        GlobalFormId::new(0, 0x3EADD),
        GlobalFormId::new(0, sky_runtime::crime::GOLD),
    ];
    rt.add_item(player, potion, 3);
    rt.add_item(player, gold, 50);
    // The sword was someone else's.
    let owner = GlobalFormId::new(1, 0xDDD);
    rt.add_item(owner, sword, 1);
    rt.transfer_stolen(owner, player, sword, 1);
    rt.mod_crime_gold(faction, 250, true);
    rt.mod_crime_gold(faction, 30, false);
    (rt, faction, [sword, potion, gold])
}

#[test]
fn jail_takes_the_players_things_to_the_chests_and_sentences_by_the_bounty() {
    let (mut rt, faction, [sword, potion, gold]) = arrested();
    let player = rt.player();
    rt.send_player_to_jail(faction, true, true);
    // 280 of bounty is three days.
    let s = rt.sentence().expect("a sentence");
    assert_eq!((s.days, s.chest), (3, Some(chest(EVIDENCE_CHEST))));
    assert_eq!(s.bounty.total(), 280);
    assert_eq!(
        rt.crime_gold(faction).total(),
        0,
        "the bounty is held, not owed"
    );
    // The stolen sword is with the stolen goods; the potions in the
    // evidence chest; the gold stays.
    assert_eq!(rt.item_count(chest(STOLEN_CHEST), sword), 1);
    assert_eq!(rt.item_count(chest(EVIDENCE_CHEST), potion), 3);
    assert_eq!(rt.item_count(player, gold), 50);
    assert_eq!(
        rt.item_count(player, sword) + rt.item_count(player, potion),
        0
    );
    assert_eq!(s.taken, vec![(potion, 3)]);
}

#[test]
fn jail_gives_each_hand_back_the_copy_it_held() {
    let (mut rt, faction, [sword, ..]) = arrested();
    let player = rt.player();
    // Two of the player's own, one in each hand, used unlike.
    rt.remove_item(player, sword, 1);
    rt.add_item(player, sword, 2);
    let charges = |rt: &Runtime| [0, 1].map(|h| rt.hand_charge(player, h, sword, 100.0));
    for hand in [1, 0] {
        assert!(rt.set_hand(player, hand, Some(sword)));
    }
    assert!(rt.use_hand_charge(player, 0, sword, 100.0, 30.0));
    assert!(rt.use_hand_charge(player, 1, sword, 100.0, 90.0));
    rt.send_player_to_jail(faction, true, false);
    assert_eq!(rt.item_count(player, sword), 2, "served at once");
    assert_eq!(charges(&rt), [70.0, 10.0]);
}

#[test]
fn jail_takes_the_stolen_plain_one_and_leaves_the_improved_one() {
    let (mut rt, faction, [sword, ..]) = arrested();
    let player = rt.player();
    // An own one beside the stolen one, in the hand and used.
    rt.add_item(player, sword, 1);
    assert!(rt.set_hand(player, 1, Some(sword)));
    assert!(rt.use_hand_charge(player, 1, sword, 100.0, 30.0));
    rt.send_player_to_jail(faction, false, false);
    assert_eq!(rt.item_count(chest(STOLEN_CHEST), sword), 1);
    assert_eq!(rt.inventory(chest(STOLEN_CHEST)).stolen_count(sword), 1);
    assert_eq!(rt.item_count(player, sword), 1);
    assert_eq!(rt.inventory(player).stolen_count(sword), 0);
    assert_eq!(rt.hand_charge(player, 1, sword, 100.0), 70.0);
}

#[test]
fn a_script_that_asks_for_no_inventory_loses_only_the_stolen_goods() {
    let (mut rt, faction, [sword, potion, _]) = arrested();
    let player = rt.player();
    rt.send_player_to_jail(faction, false, true);
    assert_eq!(rt.item_count(player, sword), 0);
    assert_eq!(rt.item_count(player, potion), 3);
    assert!(rt.sentence().expect("a sentence").taken.is_empty());
}

/// `PlayerPayCrimeGold(abRemoveStolenItems)`: the guard takes the stolen
/// goods with the gold, unless the script says not to.
#[test]
fn paying_the_bounty_takes_the_stolen_goods_unless_told_not_to() {
    for (args, kept) in [(vec![], 0), (vec![Value::Bool(false)], 1)] {
        let (mut rt, faction, [sword, potion, gold]) = arrested();
        let player = rt.player();
        rt.add_item(player, gold, 500);
        let obj = ObjRef::new(form_handle(faction), "Faction");
        common::call(&mut rt, obj, "PlayerPayCrimeGold", args);
        assert_eq!(rt.crime_gold(faction).total(), 0);
        assert_eq!(rt.item_count(player, gold), 550 - 280);
        assert_eq!(rt.item_count(player, sword), kept);
        assert_eq!(rt.item_count(chest(STOLEN_CHEST), sword), 1 - kept);
        assert_eq!(rt.item_count(player, potion), 3);
    }
}

#[test]
fn sleeping_the_sentence_away_gives_things_back_and_costs_skill_progress() {
    let (mut rt, faction, [sword, potion, _]) = arrested();
    let player = rt.player();
    rt.advance_skill(player, "onehanded", 10.0);
    rt.advance_skill(player, "sneak", 10.0);
    let (xp_one, xp_sneak) = (rt.skill_xp("onehanded"), rt.skill_xp("sneak"));
    assert!(xp_one > 0.0 && xp_sneak > 0.0);
    rt.send_player_to_jail(faction, true, true);
    rt.take_crime_events();
    assert!(rt.serve_sentence());
    assert!(!rt.serve_sentence(), "served once");
    assert!(rt.sentence().is_none());
    let events = rt.take_crime_events();
    let [
        CrimeEvent::Served {
            days,
            lost,
            release,
            ..
        },
    ] = events.as_slice()
    else {
        panic!("one release");
    };
    assert_eq!(*days, 3);
    // Three days of seven clear eight of the eighteen skills.
    assert_eq!(lost.len(), 8);
    let released = release.expect("the marker is placed");
    assert_eq!(released.door, d(doors::TOWN_INN_DOOR));
    assert_eq!(released.destination, d(doors::TOWN_INN_DOOR));
    for skill in ["onehanded", "sneak"] {
        let was = if skill == "sneak" { xp_sneak } else { xp_one };
        assert_eq!(
            rt.skill_xp(skill) == 0.0,
            lost.contains(&skill),
            "{skill} {was}"
        );
    }
    // The potions are back; the stolen sword stays with the stolen goods;
    // the bounty is gone.
    assert_eq!(rt.item_count(player, potion), 3);
    assert_eq!(rt.item_count(player, sword), 0);
    assert_eq!(rt.item_count(chest(STOLEN_CHEST), sword), 1);
    assert_eq!(rt.crime_gold(faction).total(), 0);
}

#[test]
fn a_bounty_of_seven_hundred_or_more_gets_a_week_and_clears_every_skill() {
    let (mut rt, faction, _) = arrested();
    let player = rt.player();
    rt.mod_crime_gold(faction, 3500, true);
    for skill in ["onehanded", "alchemy", "enchanting"] {
        rt.advance_skill(player, skill, 20.0);
    }
    rt.send_player_to_jail(faction, true, true);
    assert_eq!(rt.sentence().map(|s| s.days), Some(7));
    rt.serve_sentence();
    for skill in ["onehanded", "alchemy", "enchanting"] {
        assert_eq!(rt.skill_xp(skill), 0.0, "{skill}");
    }
}

#[test]
fn leaving_the_jail_gives_the_bounty_back_with_the_escape_gold() {
    let (mut rt, faction, [sword, potion, _]) = arrested();
    let player = rt.player();
    rt.send_player_to_jail(faction, true, true);
    rt.take_crime_events();
    let lifetime = rt.query_stat("Total Lifetime Bounty");
    assert!(rt.escape_jail());
    assert!(!rt.escape_jail() && rt.sentence().is_none());
    let law = sky_papyrus::ObjRef::new(sky_runtime::form_handle(faction), "Faction");
    let infamy = crate::common::call(&mut rt, law, "GetInfamy", vec![]);
    assert_eq!(infamy.to_int(), 380, "counted once (#696)");
    // The escape's gold is new; the rest was counted as it came.
    assert_eq!(rt.query_stat("Total Lifetime Bounty"), lifetime + 100);
    assert_eq!(rt.query_stat("Largest Bounty"), 380);
    // 250 violent, 30 and the escape's 100 not.
    assert_eq!(
        rt.crime_gold(faction),
        sky_runtime::crime::Bounty {
            violent: 250,
            nonviolent: 130
        }
    );
    assert_eq!(
        rt.take_crime_events(),
        vec![CrimeEvent::Escaped { faction, gold: 100 }]
    );
    // Its things stay where the guards put them.
    assert_eq!(rt.item_count(player, potion), 0);
    assert_eq!(rt.item_count(chest(EVIDENCE_CHEST), potion), 3);
    assert_eq!(rt.item_count(chest(STOLEN_CHEST), sword), 1);
}

/// A jail marker whose `XTEL` leads outdoors (modded): the player is
/// never found in an interior it could be held in, so the sentence is
/// served at once instead of waiting for a cell it never gets.
#[test]
fn a_jail_that_leads_outdoors_is_served_at_once() {
    let (mut rt, _) = runtime();
    let faction = GlobalFormId::new(1, OUTDOOR_FACTION & 0xFF_FFFF);
    rt.mod_crime_gold(faction, 100, true);
    rt.send_player_to_jail(faction, true, true);
    assert!(rt.sentence().is_none(), "no sentence left waiting");
    assert!(rt.jail_destination().is_none());
    let events = rt.take_crime_events();
    assert!(
        matches!(events.as_slice(), [CrimeEvent::Served { .. }]),
        "{events:?}"
    );
}

#[test]
fn a_jail_that_is_not_real_is_served_at_once() {
    let (mut rt, faction, [_, potion, _]) = arrested();
    let player = rt.player();
    rt.send_player_to_jail(faction, true, false);
    assert!(rt.sentence().is_none());
    let events = rt.take_crime_events();
    assert!(matches!(
        events.as_slice(),
        [CrimeEvent::Served { days: 3, .. }]
    ));
    assert_eq!(rt.item_count(player, potion), 3);
}

#[test]
fn a_sentence_survives_a_save_and_a_hostile_one_is_refused() {
    let (mut rt, faction, [_, potion, _]) = arrested();
    rt.send_player_to_jail(faction, true, true);
    rt.set_jail_cell(Some(d(doors::INN_FRONT_DOOR)));
    let snap = rt.snapshot();
    let want = snap.crime.sentence.clone().expect("saved");
    assert_eq!(want.cell, Some(d(doors::INN_FRONT_DOOR)));
    assert_eq!(want.check(), Ok(()));
    let (mut fresh, _) = runtime();
    fresh.restore(&snap);
    assert_eq!(fresh.sentence(), Some(want.clone()));
    // What it took is in the chest of the loaded game, and comes back.
    assert!(fresh.serve_sentence());
    assert_eq!(fresh.item_count(fresh.player(), potion), 3);
    // A sentence a decoder would not accept is not served.
    let mut hostile = want.clone();
    hostile.days = 0;
    assert!(hostile.check().is_err());
    let mut snap2 = snap.clone();
    snap2.crime.sentence = Some(hostile);
    fresh.restore(&snap2);
    assert!(fresh.sentence().is_none());
    let mut twice = want;
    twice.taken.push(twice.taken[0]);
    assert!(twice.check().is_err());
    // An older save has none.
    let mut old = snap;
    old.crime.sentence = None;
    fresh.restore(&old);
    assert!(fresh.sentence().is_none());
}

#[test]
fn a_load_door_gives_its_teleport_and_stays_shut() {
    let (mut rt, _) = runtime();
    let player = rt.player();
    let a = rt.activate(d(doors::INN_FRONT_DOOR), Some(player));
    let (pos, rot) = doors::TOWN_ARRIVAL;
    assert_eq!(
        a.action,
        DefaultAction::Teleport(Teleport {
            door: d(doors::INN_FRONT_DOOR),
            destination: d(doors::TOWN_INN_DOOR),
            position: pos,
            rotation: rot,
        })
    );
    assert_eq!(open_state(&rt, d(doors::INN_FRONT_DOOR)), 3);
    // The key path returns the teleport; nothing is queued for later.
    assert!(rt.take_player_teleport().is_none());
}

#[test]
fn a_locked_door_refuses_until_unlocked() {
    let (mut rt, _) = runtime();
    let player = rt.player();
    let door = d(doors::INN_CELLAR_DOOR);
    let a = rt.activate(door, Some(player));
    assert_eq!(
        a.action,
        DefaultAction::Locked {
            level: doors::CELLAR_LOCK_LEVEL
        }
    );
    call(
        &mut rt,
        door,
        "Lock",
        vec![Value::Bool(false), Value::Bool(false)],
    );
    assert!(matches!(
        rt.activate(door, Some(player)).action,
        DefaultAction::Teleport(t) if t.destination == d(doors::CELLAR_DOOR)
    ));
    // Locking any door or container makes it refuse.
    call(
        &mut rt,
        d(doors::INN_CHEST),
        "Lock",
        vec![Value::Bool(true), Value::Bool(false)],
    );
    assert_eq!(
        rt.activate(d(doors::INN_CHEST), Some(player)).action,
        DefaultAction::Locked { level: 0 }
    );
}

#[test]
fn blocked_activation_only_sends_on_activate() {
    let (mut rt, _) = runtime();
    rt.reference_loaded(watched());
    traces(&mut rt);
    let player = rt.player();
    call(
        &mut rt,
        watched(),
        "BlockActivation",
        vec![Value::Bool(true)],
    );
    assert!(rt.reference_info(watched()).unwrap().activation_blocked);
    let a = rt.activate(watched(), Some(player));
    assert_eq!(a.action, DefaultAction::Blocked);
    assert_eq!(a.handlers, 1);
    assert_eq!(open_state(&rt, watched()), 3);
    assert_eq!(traces(&mut rt), ["activate"]);
    // A script doing the default processing itself bypasses the block and
    // sends no OnActivate.
    let pv = player_value(&rt);
    call(&mut rt, watched(), "Activate", vec![pv, Value::Bool(true)]);
    assert_eq!(open_state(&rt, watched()), 1);
    assert_eq!(traces(&mut rt), ["open"]);
}

#[test]
fn other_objects_report_their_default() {
    let (mut rt, _) = runtime();
    let player = rt.player();
    let mut act = |id: u32| rt.activate(d(id), Some(player)).action;
    assert_eq!(act(doors::INN_CHEST), DefaultAction::Container);
    assert_eq!(act(doors::INNKEEPER), DefaultAction::Talk);
    assert_eq!(act(doors::INN_BOTTLE), DefaultAction::PickUp);
    assert_eq!(act(doors::INN_WALL), DefaultAction::None);
    assert_eq!(act(0xFFF), DefaultAction::None, "no such reference");
}

#[test]
fn a_script_activating_a_load_door_for_the_player_queues_the_teleport() {
    let (mut rt, _) = runtime();
    let pv = player_value(&rt);
    call(
        &mut rt,
        d(doors::TOWN_INN_DOOR),
        "Activate",
        vec![pv, Value::Bool(false)],
    );
    rt.run_ops(1_000_000);
    let t = rt.take_player_teleport().expect("queued");
    assert_eq!(t.destination, d(doors::INN_FRONT_DOOR));
    assert_eq!(t.position, doors::INN_ARRIVAL.0);
    assert!(rt.take_player_teleport().is_none());
    // The door he is taken through is to be heard, once.
    assert_eq!(rt.take_heard_activations(), [d(doors::TOWN_INN_DOOR)]);
    assert!(rt.take_heard_activations().is_empty());
    // Another activator (an NPC) does not move the player.
    let npc = Value::Object(obj(d(doors::INNKEEPER)));
    call(
        &mut rt,
        d(doors::TOWN_INN_DOOR),
        "Activate",
        vec![npc, Value::Bool(false)],
    );
    rt.run_ops(1_000_000);
    assert!(rt.take_player_teleport().is_none());
}

#[test]
fn a_non_player_through_a_load_door_is_logged_as_unsupported() {
    let (mut rt, log) = runtime();
    let npc = Value::Object(obj(d(doors::INNKEEPER)));
    call(
        &mut rt,
        d(doors::TOWN_INN_DOOR),
        "Activate",
        vec![npc, Value::Bool(false)],
    );
    rt.run_ops(1_000_000);
    assert!(rt.take_player_teleport().is_none());
    assert!(
        log.text().contains("not supported"),
        "expected a warning: {}",
        log.text()
    );
}

#[test]
fn the_player_teleport_queue_is_bounded() {
    let (mut rt, _) = runtime();
    for _ in 0..(sky_runtime::MAX_QUEUED_TELEPORTS + 5) {
        let pv = player_value(&rt);
        call(
            &mut rt,
            d(doors::TOWN_INN_DOOR),
            "Activate",
            vec![pv, Value::Bool(false)],
        );
    }
    rt.run_ops(1_000_000);
    let mut n = 0;
    while rt.take_player_teleport().is_some() {
        n += 1;
    }
    assert_eq!(n, sky_runtime::MAX_QUEUED_TELEPORTS);
}

#[test]
fn open_state_changes_are_journaled_for_the_host() {
    let (mut rt, _) = runtime();
    rt.reference_loaded(watched());
    assert!(rt.take_open_changes().is_empty());
    let player = rt.player();
    rt.activate(watched(), Some(player));
    assert_eq!(rt.take_open_changes(), [(watched(), 1)]);
    assert!(rt.take_open_changes().is_empty(), "taken once");
    rt.activate(watched(), Some(player));
    assert_eq!(rt.take_open_changes(), [(watched(), 3)]);
    call(&mut rt, watched(), "SetOpen", vec![Value::Bool(true)]);
    assert_eq!(rt.take_open_changes(), [(watched(), 1)]);
    // A load door that stays shut changes nothing.
    rt.activate(d(doors::INN_FRONT_DOOR), Some(player));
    assert!(rt.take_open_changes().is_empty());
}

#[test]
fn triggers_tell_the_references_scripts_who_entered_and_left() {
    let (mut rt, _) = runtime();
    rt.reference_loaded(watched());
    traces(&mut rt);
    let player = rt.player();
    assert_eq!(rt.send_trigger(watched(), true, Some(player)), 1);
    assert_eq!(traces(&mut rt), ["enter"]);
    assert_eq!(rt.send_trigger(watched(), false, Some(player)), 1);
    assert_eq!(traces(&mut rt), ["leave"]);
    // A reference without scripts has no handlers.
    assert_eq!(
        rt.send_trigger(d(doors::INN_FRONT_DOOR), true, Some(player)),
        0
    );
}

#[test]
fn the_host_moves_simulated_references_silently() {
    let (mut rt, _) = runtime();
    rt.reference_loaded(watched());
    assert!(rt.set_reference_placement(watched(), [1.0, 2.0, 3.0], [0.1, 0.2, 0.3]));
    let p = rt.placement(watched()).expect("reference");
    assert_eq!((p.position, p.angle), ([1.0, 2.0, 3.0], [0.1, 0.2, 0.3]));
    assert_eq!(rt.position(watched()), Some([1.0, 2.0, 3.0]));
    assert!(rt.take_changed_references().is_empty());
    assert!(!rt.set_reference_placement(GlobalFormId::new(9, 9), [0.0; 3], [0.0; 3]));
}

/// A reference knows the cell it is in: its record's, then where
/// `MoveTo` takes it (the target's cell, in another space too) or the
/// host moves it (an actor its AI sent elsewhere). `GetParentCell`
/// answers.
#[test]
fn a_reference_is_in_its_records_cell_until_moved_to_another() {
    let (mut rt, log) = runtime();
    let keeper = d(doors::INNKEEPER);
    let parent = |rt: &mut Runtime| match call(rt, keeper, "GetParentCell", vec![]) {
        Value::Object(o) => Some(o.handle),
        _ => None,
    };
    assert_eq!(rt.parent_cell(keeper), Some(d(doors::INN)));
    assert_eq!(parent(&mut rt), Some(form_handle(d(doors::INN))));
    rt.take_changed_references();
    // MoveTo the town's door: into its grid cell, in the town.
    let door = Value::Object(obj(d(doors::TOWN_INN_DOOR)));
    let at = |x: f32| Value::Float(x);
    call(
        &mut rt,
        keeper,
        "MoveTo",
        vec![door, at(0.0), at(0.0), at(0.0), Value::Bool(true)],
    );
    let town = d(doors::TOWN_CELL);
    assert_eq!(rt.parent_cell(keeper), Some(town));
    assert_eq!(parent(&mut rt), Some(form_handle(town)));
    assert_eq!(rt.position(keeper), rt.position(d(doors::TOWN_INN_DOOR)));
    assert_eq!(rt.take_changed_references(), [keeper], "a script move");
    // The host moves it back into the inn, silently.
    let inn = d(doors::INN);
    assert!(rt.set_reference_location(keeper, [1.0, 2.0, 3.0], [0.0; 3], inn));
    assert_eq!(rt.parent_cell(keeper), Some(inn));
    assert_eq!(rt.position(keeper), Some([1.0, 2.0, 3.0]));
    assert!(rt.take_changed_references().is_empty());
    // Not a reference.
    assert_eq!(rt.parent_cell(inn), None);
    assert!(log.entries().is_empty(), "{}", log.text());
}

/// A persistent reference outdoors is, for a script, in the grid cell it
/// stands in: `GetParentCell().IsAttached()` is how `DeleteWhenAble` waits
/// for the player to leave.
#[test]
fn a_persistent_reference_outdoors_is_in_its_grid_cell() {
    let (mut rt, _log) = runtime();
    let gate = d(doors::TOWN_GATE);
    let town = d(doors::TOWN_CELL);
    let (x, y) = doors::TOWN_GRID;
    let middle = |n: i32| (n as f32 + 0.5) * 4096.0;
    let parent = |rt: &mut Runtime| match call(rt, gate, "GetParentCell", vec![]) {
        Value::Object(o) => o,
        v => panic!("{v:?}"),
    };
    let attached = |rt: &mut Runtime| {
        let cell = parent(rt);
        common::call(rt, cell, "IsAttached", vec![]).truthy()
    };
    assert!(rt.set_reference_placement(gate, [middle(x), middle(y), 0.0], [0.0; 3]));
    assert_eq!(parent(&mut rt).handle, form_handle(town));
    assert!(!attached(&mut rt));
    rt.cell_shown(town);
    assert!(attached(&mut rt));
    rt.cell_hidden(town, &[]);
    assert!(!attached(&mut rt));
    // Where no plugin has a cell it is in the persistent one.
    for far in [1e30, f32::NAN] {
        assert!(rt.set_reference_placement(gate, [far, far, 0.0], [0.0; 3]));
        let persistent = form_handle(d(doors::TOWN_PERSISTENT));
        assert_eq!(parent(&mut rt).handle, persistent, "{far}");
    }
}

/// The player is where the host says ([`Runtime::set_player_cell`]), for
/// whatever a script does with it as the target.
#[test]
fn the_player_as_target_gives_the_players_cell() {
    let (mut rt, _log) = runtime();
    let keeper = d(doors::INNKEEPER);
    let cellar = d(doors::CELLAR);
    rt.set_player_cell(Some(cellar));
    let player = rt.player();
    let me = Value::Object(obj(player));
    let at = |x: f32| Value::Float(x);
    call(
        &mut rt,
        keeper,
        "MoveTo",
        vec![me, at(0.0), at(0.0), at(0.0), Value::Bool(true)],
    );
    assert_eq!(rt.parent_cell(keeper), Some(cellar));
    let parent = call(&mut rt, player, "GetParentCell", vec![]);
    assert!(matches!(parent, Value::Object(o) if o.handle == form_handle(cellar)));
    let bottle = Value::Object(obj(d(doors::BOTTLE_BASE)));
    let placed = call(&mut rt, player, "PlaceAtMe", vec![bottle]);
    let Value::Object(placed) = placed else {
        panic!("placed nothing: {placed:?}");
    };
    let Target::Form(placed) = handle_target(placed.handle) else {
        panic!("not a form");
    };
    assert_eq!(rt.parent_cell(placed), Some(cellar));
}

/// CK wiki "GetDistance - ObjectReference": across two interiors or
/// worldspaces the number is very large.
#[test]
fn a_reference_in_another_space_is_very_far() {
    let (mut rt, _) = runtime();
    let inside = d(doors::INN_FRONT_DOOR);
    let outside = d(doors::TOWN_INN_DOOR);
    let mut far = |a: GlobalFormId, b: GlobalFormId| {
        let obj = ObjRef::new(form_handle(a), "ObjectReference");
        let other = Value::Object(ObjRef::new(form_handle(b), "ObjectReference"));
        match common::call(&mut rt, obj, "GetDistance", vec![other]) {
            Value::Float(d) => d,
            v => panic!("{v:?}"),
        }
    };
    assert_eq!(far(inside, outside), f32::MAX);
    assert_eq!(far(outside, inside), f32::MAX);
    assert_eq!(far(inside, inside), 0.0);
}

/// CK wiki "GetDaysInJail": the days of the sentence being served, 0 out
/// of jail, and again once it is served or escaped.
#[test]
fn days_in_jail_are_counted_only_while_in_jail() {
    for escape in [false, true] {
        let (mut rt, faction, _) = arrested();
        assert_eq!(rt.days_in_jail(), 0);
        rt.send_player_to_jail(faction, true, true);
        assert_eq!(rt.days_in_jail(), 3);
        let snap = rt.snapshot();
        let (mut loaded, _) = runtime();
        loaded.restore(&snap);
        assert_eq!(loaded.days_in_jail(), 3);
        if escape {
            assert!(rt.escape_jail());
        } else {
            assert!(rt.serve_sentence());
        }
        assert_eq!(rt.days_in_jail(), 0, "escaped: {escape}");
    }
}

/// A save made while physics could push a static holds where it was
/// pushed to: it goes back to its record's place. Anything else stays.
#[test]
fn a_pushed_static_goes_back_where_its_record_places_it() {
    let (mut rt, _) = runtime();
    let (wall, chest) = (d(doors::INN_WALL), d(doors::INN_CHEST));
    for id in [wall, chest] {
        let home = rt.placement(id).expect("placed");
        rt.set_reference_placement(id, [1.0, 2.0, 3.0], [0.5, 0.0, 0.0]);
        let put = rt.put_back_static(id);
        assert_eq!(put, id == wall);
        let now = rt.placement(id).expect("placed");
        assert_eq!(now.position == home.position, put);
        assert_eq!(now.angle == home.angle, put);
    }
}
