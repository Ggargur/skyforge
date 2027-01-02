//! Services and speech attempts over `sky_world::barter_fixture`: the
//! hours and place of `GetOffersServicesNow`, the dialogue topics it and
//! the speech conditions gate (barter, bribe, intimidate, persuade),
//! bribe cost and intimidation, the `Actor` natives of the favor scripts
//! and the saved marks.
use crate::common;

use std::sync::Arc;

use common::{call, ctda, ctda_on, game_scripts, library, world_of};
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource, Value};
use sky_records::dialogue::BRANCH_TOP_LEVEL;
use sky_runtime::barter::SPEECH;
use sky_runtime::{DialogueText, Runtime, form_handle};
use sky_world::World;
use sky_world::barter_fixture::*;

const EQ: u8 = 0x00;
const GE: u8 = 0x60;

const GET_ACTOR_VALUE: u16 = 14;
const GET_OFFERS_SERVICES_NOW: u16 = 255;
const GET_BRIBE_SUCCESS: u16 = 654;
const GET_INTIMIDATE_SUCCESS: u16 = 655;
const IS_BRIBED_BY_PLAYER: u16 = 402;
const AV_SPEECHCRAFT: u32 = 17;

const QUEST: u32 = 0x0100_0D00;
const T_BARTER: u32 = 0x0100_1000;
const T_BRIBE: u32 = 0x0100_1001;
const T_INTIMIDATE: u32 = 0x0100_1002;
const T_PERSUADE: u32 = 0x0100_1003;
const T_THANKS: u32 = 0x0100_1004;

fn obj(id: GlobalFormId, class: &str) -> sky_papyrus::ObjRef {
    sky_papyrus::ObjRef::new(form_handle(id), class)
}

fn u32b(x: u32) -> Vec<u8> {
    x.to_le_bytes().to_vec()
}

fn info(id: u32, line: &str, conds: &[Vec<u8>]) -> Vec<u8> {
    let mut b = sub(b"ENAM", &[0, 0, 0, 0]);
    let mut t = vec![0u8; 24];
    t[12] = 1;
    b.extend(sub(b"TRDT", &t));
    b.extend(sub(b"NAM1", &zstr(line)));
    for c in conds {
        b.extend(c.clone());
    }
    record(b"INFO", 0, id, &b)
}

/// A player-list topic of the quest with one response.
fn topic(id: u32, text: &str, conds: &[Vec<u8>]) -> Vec<u8> {
    let b = [
        sub(b"EDID", &zstr(text)),
        sub(b"FULL", &zstr(text)),
        sub(b"PNAM", &50.0f32.to_le_bytes()),
        sub(b"QNAM", &u32b(QUEST)),
        sub(b"DATA", &[0, 0, 0, 0]),
        sub(b"SNAM", b"CUST"),
        sub(b"TIFC", &u32b(1)),
    ]
    .concat();
    let mut out = record(b"DIAL", 0, id, &b);
    out.extend(group(
        id.to_le_bytes(),
        7,
        &info(id + 0x1000, "A line.", conds),
    ));
    out
}

fn branch(id: u32, start: u32) -> Vec<u8> {
    let b = [
        sub(b"QNAM", &u32b(QUEST)),
        sub(b"TNAM", &u32b(0)),
        sub(b"DNAM", &u32b(BRANCH_TOP_LEVEL)),
        sub(b"SNAM", &u32b(start)),
    ]
    .concat();
    record(b"DLBR", 0, id, &b)
}

/// `Services.esp`: a started quest and four topics behind the service and
/// speech conditions of the vanilla data: barter (`GetOffersServicesNow`),
/// bribe (`GetBribeSuccess`), intimidate (`GetIntimidateSuccess`) and
/// persuade (the player's Speech against an average challenge, with
/// `GetEquipped` of nothing for the amulet's alternative left out).
fn services_plugin() -> Vec<u8> {
    let mut f = tes4(0, 0, &["Barter.esm"], None);
    let mut d = sky_records::quest::QUEST_START_GAME_ENABLED
        .to_le_bytes()
        .to_vec();
    d.extend([50, 0]);
    d.extend([0u8; 8]);
    let q = [
        sub(b"EDID", &zstr("Services")),
        sub(b"DNAM", &d),
        sub(b"NEXT", &[]),
    ]
    .concat();
    f.extend(group(*b"QUST", 0, &record(b"QUST", 0, QUEST, &q)));
    let branches = [
        branch(0x0100_3000, T_BARTER),
        branch(0x0100_3001, T_BRIBE),
        branch(0x0100_3002, T_INTIMIDATE),
        branch(0x0100_3003, T_PERSUADE),
        branch(0x0100_3004, T_THANKS),
    ]
    .concat();
    f.extend(group(*b"DLBR", 0, &branches));
    // The player's Speech against the "average" global of the vanilla data
    // (50), run on the target: the player.
    let persuade = ctda_on(GE, 50.0, GET_ACTOR_VALUE, AV_SPEECHCRAFT, 0, 1, 0, -1);
    let topics = [
        topic(
            T_BARTER,
            "Barter",
            &[ctda(EQ, 1.0, GET_OFFERS_SERVICES_NOW, 0, 0)],
        ),
        topic(T_BRIBE, "Bribe", &[ctda(EQ, 1.0, GET_BRIBE_SUCCESS, 0, 0)]),
        topic(
            T_INTIMIDATE,
            "Intimidate",
            &[ctda(EQ, 1.0, GET_INTIMIDATE_SUCCESS, 0, 0)],
        ),
        topic(T_PERSUADE, "Persuade", &[persuade]),
        topic(
            T_THANKS,
            "Thanks",
            &[ctda(EQ, 1.0, IS_BRIBED_BY_PLAYER, 0, 0)],
        ),
    ]
    .concat();
    f.extend(group(*b"DIAL", 0, &topics));
    f
}

fn world() -> Arc<World<'static>> {
    world_of(vec![
        ("Barter.esm", barter_plugin()),
        ("Services.esp", services_plugin()),
    ])
}

fn runtime() -> Runtime {
    let mut src = MemorySource::default();
    for s in library().iter().chain(game_scripts().iter()) {
        src.insert(s.name(), s.build());
    }
    let mut rt = Runtime::new(world(), src, MemoryLog::default());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    rt.take_messages();
    let me = rt.player();
    rt.set_actor_value(me, SPEECH, 15.0);
    rt
}

fn hour(rt: &mut Runtime, h: f32) {
    assert!(rt.set_global(bid(GAME_HOUR), h));
}

fn serves(rt: &mut Runtime, actor: u32) -> bool {
    rt.offers_services_now(bid(actor)).expect("a clock")
}

fn list(rt: &mut Runtime, speaker: u32) -> Vec<String> {
    rt.dialogue_topics(bid(speaker))
        .iter()
        .map(|c| match &c.text {
            Some(DialogueText::Inline(s)) => s.clone(),
            other => format!("{other:?}"),
        })
        .collect()
}

#[test]
fn a_vendor_serves_within_its_hours_and_only_there() {
    let mut rt = runtime();
    let shopkeeper = MERCHANT_REF;
    // In no vendor faction, or in one that is not a vendor's: never.
    hour(&mut rt, 12.0);
    assert!(!serves(&mut rt, shopkeeper));
    rt.add_to_faction(bid(shopkeeper), bid(OTHER_FACTION));
    assert!(!serves(&mut rt, shopkeeper));
    // 8 to 20 in the shop's cell: the end hour is out.
    rt.add_to_faction(bid(shopkeeper), bid(SHOP_FACTION));
    for (h, open) in [
        (7.9, false),
        (8.0, true),
        (12.0, true),
        (19.99, true),
        (20.0, false),
    ] {
        hour(&mut rt, h);
        assert_eq!(serves(&mut rt, shopkeeper), open, "at {h}");
    }
    // Not in the cell it names: closed whatever the hour.
    hour(&mut rt, 12.0);
    rt.add_to_faction(bid(FENCE_REF), bid(ELSEWHERE_FACTION));
    assert!(!serves(&mut rt, FENCE_REF));
    // No place: the hours alone.
    rt.add_to_faction(bid(NEARBY_REF), bid(ROAMING_FACTION));
    assert!(serves(&mut rt, NEARBY_REF));
    hour(&mut rt, 21.0);
    assert!(!serves(&mut rt, NEARBY_REF));
    // The dead serve no one.
    hour(&mut rt, 12.0);
    assert!(serves(&mut rt, shopkeeper));
    rt.kill(bid(shopkeeper), None);
    assert!(!serves(&mut rt, shopkeeper));
}

#[test]
fn hours_that_wrap_past_midnight_and_a_place_near_a_reference() {
    let mut rt = runtime();
    rt.add_to_faction(bid(NEARBY_REF), bid(NIGHT_FACTION));
    rt.add_to_faction(bid(FAR_REF), bid(NIGHT_FACTION));
    for (h, open) in [
        (21.9, false),
        (22.0, true),
        (23.5, true),
        (0.0, true),
        (5.9, true),
        (6.0, false),
        (12.0, false),
    ] {
        hour(&mut rt, h);
        assert_eq!(serves(&mut rt, NEARBY_REF), open, "nearby at {h}");
        // 500 units from the reference it must be near: never (the
        // faction's radius is 100).
        assert!(!serves(&mut rt, FAR_REF), "far at {h}");
    }
}

#[test]
fn the_barter_topic_is_offered_during_the_hours_and_not_after() {
    let mut rt = runtime();
    rt.add_to_faction(bid(MERCHANT_REF), bid(SHOP_FACTION));
    hour(&mut rt, 12.0);
    assert!(list(&mut rt, MERCHANT_REF).contains(&"Barter".to_owned()));
    hour(&mut rt, 22.0);
    assert!(!list(&mut rt, MERCHANT_REF).contains(&"Barter".to_owned()));
    // Someone who is no vendor never offers it.
    hour(&mut rt, 12.0);
    assert!(!list(&mut rt, FENCE_REF).contains(&"Barter".to_owned()));
}

/// The bribe's cost with the fixture's settings (curve 1, scale 1, Speech
/// 0.1, morality 1, level 2) for the player at level `pl` with Speech
/// `ps` and an NPC at level 1 with Speech `ns` and Morality `m`:
/// `((2 + pl) - (ps - ns - 100) * 0.1) * (1 * (m + 1))`.
fn bribe(pl: f32, ps: f32, ns: f32, m: f32) -> u32 {
    (((2.0 + pl) - (ps - ns - 100.0) * 0.1) * (m + 1.0)).round() as u32
}

#[test]
fn the_bribe_costs_what_the_formula_says_and_succeeds_with_the_gold() {
    let mut rt = runtime();
    let (me, npc) = (rt.player(), bid(MERCHANT_REF));
    rt.set_player_level(10);
    rt.set_actor_value(npc, SPEECH, 20.0);
    rt.set_actor_value(npc, "morality", 1.0);
    rt.set_actor_value(me, SPEECH, 40.0);
    // ((2 + 10) - (40 - 20 - 100) * 0.1) * 2 = (12 + 8) * 2 = 40.
    assert_eq!(bribe(10.0, 40.0, 20.0, 1.0), 40);
    assert_eq!(rt.bribe_amount(npc), 40);
    // The player's Speech and the NPC's morality move it.
    rt.set_actor_value(me, SPEECH, 100.0);
    assert_eq!(rt.bribe_amount(npc), bribe(10.0, 100.0, 20.0, 1.0));
    assert!(rt.bribe_amount(npc) < 40);
    rt.set_actor_value(npc, "morality", 3.0);
    assert_eq!(rt.bribe_amount(npc), bribe(10.0, 100.0, 20.0, 3.0));
    // The "Mod Bribe Amount" perk halves it.
    let full = rt.bribe_amount(npc);
    rt.add_perk(me, bid(BRIBER));
    assert_eq!(rt.bribe_amount(npc), (full as f32 * 0.5).round() as u32);
    // Success is carrying that much gold.
    let cost = rt.bribe_amount(npc);
    assert!(!rt.will_bribe_succeed(npc));
    rt.add_item(me, bid(GOLD), cost - 1);
    assert!(!rt.will_bribe_succeed(npc));
    rt.add_item(me, bid(GOLD), 1);
    assert!(rt.will_bribe_succeed(npc));
}

#[test]
fn intimidation_compares_levels_through_speech_and_confidence() {
    let mut rt = runtime();
    let (me, npc) = (rt.player(), bid(MERCHANT_REF));
    // Equal Speech: the player's level against the NPC's (1) times the
    // multiplier of its confidence (Average 3, Brave 4, Foolhardy 5...).
    rt.set_actor_value(me, SPEECH, 30.0);
    rt.set_actor_value(npc, SPEECH, 30.0);
    rt.set_player_level(3);
    rt.set_actor_value(npc, "confidence", 2.0);
    assert!(rt.will_intimidate_succeed(npc), "3 against 3");
    rt.set_actor_value(npc, "confidence", 3.0);
    assert!(!rt.will_intimidate_succeed(npc), "3 against 4");
    rt.set_player_level(4);
    assert!(rt.will_intimidate_succeed(npc), "4 against 4");
    rt.set_actor_value(npc, "confidence", 4.0);
    assert!(!rt.will_intimidate_succeed(npc), "4 against 5");
    // Better Speech scales the player's number: 50 more is half again.
    rt.set_actor_value(me, SPEECH, 80.0);
    assert!(rt.will_intimidate_succeed(npc), "6 against 5");
    // Worse Speech (down to nothing at 100 below) shrinks it.
    rt.set_actor_value(me, SPEECH, 30.0);
    rt.set_actor_value(npc, SPEECH, 130.0);
    assert!(!rt.will_intimidate_succeed(npc), "0 against 5");
    // The perk doubles the player's number: 8 against 5.
    rt.set_actor_value(npc, SPEECH, 30.0);
    rt.add_perk(me, bid(INTIMIDATOR));
    assert!(rt.will_intimidate_succeed(npc), "8 against 5");
    // An unknown confidence counts as Average.
    rt.set_actor_value(npc, "confidence", 9.0);
    assert!(rt.will_intimidate_succeed(npc));
}

#[test]
fn the_speech_topics_follow_the_checks() {
    let mut rt = runtime();
    let (me, npc) = (rt.player(), bid(MERCHANT_REF));
    rt.set_actor_value(npc, "morality", 0.0);
    rt.set_actor_value(npc, SPEECH, 20.0);
    rt.set_actor_value(npc, "confidence", 4.0);
    rt.set_actor_value(me, SPEECH, 15.0);
    rt.set_player_level(1);
    let shown = |rt: &mut Runtime, t: &str| list(rt, MERCHANT_REF).contains(&t.to_owned());
    // Poor, weak and unconvincing: nothing but what needs none of it.
    assert!(!shown(&mut rt, "Bribe"));
    assert!(!shown(&mut rt, "Intimidate"));
    assert!(!shown(&mut rt, "Persuade"));
    // Gold for the bribe.
    rt.add_item(me, bid(GOLD), 1000);
    assert!(shown(&mut rt, "Bribe"));
    // Speech 50 passes the average challenge; 49 does not.
    rt.set_actor_value(me, SPEECH, 49.0);
    assert!(!shown(&mut rt, "Persuade"));
    rt.set_actor_value(me, SPEECH, 50.0);
    assert!(shown(&mut rt, "Persuade"));
    // Level 30 outweighs a foolhardy NPC of level 1 (5).
    rt.set_player_level(30);
    assert!(shown(&mut rt, "Intimidate"));
    // Thanks only once bribed.
    assert!(!shown(&mut rt, "Thanks"));
    rt.set_actor_value(me, SPEECH, 15.0);
}

#[test]
fn the_favor_script_natives_work_and_the_marks_are_saved() {
    let mut rt = runtime();
    let npc = bid(MERCHANT_REF);
    let a = || obj(npc, "Actor");
    rt.set_player_level(10);
    rt.set_actor_value(npc, SPEECH, 20.0);
    rt.set_actor_value(npc, "morality", 1.0);
    let me = rt.player();
    rt.set_actor_value(me, SPEECH, 40.0);
    // GetBribeAmount is the formula's.
    assert_eq!(call(&mut rt, a(), "GetBribeAmount", vec![]).to_int(), 40);
    assert!(
        call(&mut rt, a(), "WillIntimidateSucceed", vec![]).truthy()
            == rt.will_intimidate_succeed(npc)
    );
    // The marks.
    assert!(!call(&mut rt, a(), "IsBribed", vec![]).truthy());
    call(&mut rt, a(), "SetBribed", vec![Value::Bool(true)]);
    call(&mut rt, a(), "SetIntimidated", vec![Value::Bool(true)]);
    assert!(call(&mut rt, a(), "IsBribed", vec![]).truthy());
    assert!(call(&mut rt, a(), "IsIntimidated", vec![]).truthy());
    assert!(rt.is_bribed(npc) && rt.is_intimidated(npc));
    // The condition reads them.
    hour(&mut rt, 12.0);
    assert!(list(&mut rt, MERCHANT_REF).contains(&"Thanks".to_owned()));
    // A save keeps them; a fresh game does not have them; unmarking
    // clears one.
    let snap = rt.snapshot();
    assert_eq!(snap.speech.bribed, vec![npc]);
    assert_eq!(snap.speech.intimidated, vec![npc]);
    call(&mut rt, a(), "SetBribed", vec![Value::Bool(false)]);
    assert!(!rt.is_bribed(npc) && rt.is_intimidated(npc));
    let mut other = runtime();
    assert!(!other.is_bribed(npc));
    other.restore(&snap);
    assert!(other.is_bribed(npc) && other.is_intimidated(npc));
    // A snapshot without them (a save from before) loads with no marks.
    let mut old = snap.clone();
    old.speech = Default::default();
    other.restore(&old);
    assert!(!other.is_bribed(npc) && !other.is_intimidated(npc));
}

#[test]
fn marks_past_the_bound_are_not_kept_and_hostile_lists_are_refused() {
    use sky_runtime::speech::{MAX_MARKED, SpeechSnapshot};
    let ids: Vec<GlobalFormId> = (0..=MAX_MARKED as u32)
        .map(|i| GlobalFormId::new(0, 0x10_0000 + i))
        .collect();
    let too_many = SpeechSnapshot {
        bribed: ids.clone(),
        intimidated: vec![],
    };
    assert!(too_many.check().is_err());
    let mut rt = runtime();
    let mut snap = rt.snapshot();
    snap.speech = too_many;
    rt.restore(&snap);
    let again = rt.snapshot();
    assert_eq!(again.speech.bribed.len(), MAX_MARKED);
}
