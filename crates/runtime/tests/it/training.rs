//! Trainers and legendary skills over `sky_world::barter_fixture`: what a
//! trainer's class teaches, the cost of a training and the five a level,
//! the gold paid, the topic's `Game.ShowTrainingMenu`, a skill made
//! legendary with its perks refunded, and all of it through a save.
use crate::common;

use std::sync::Arc;

use common::{call_static, game_scripts, library};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource, Value};
use sky_runtime::barter::SPEECH;
use sky_runtime::progression::Attribute;
use sky_runtime::training::{LegendaryRefusal, TRAININGS_PER_LEVEL, TrainingRefusal};
use sky_runtime::{Runtime, form_handle};
use sky_world::World;
use sky_world::barter_fixture::*;

fn world() -> Arc<World<'static>> {
    common::world_of(vec![("Barter.esm", barter_plugin())])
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

/// A new game with a player at Archery 15 and `gold` gold.
fn game(gold: u32) -> Runtime {
    let mut rt = runtime_on(world());
    let me = rt.player();
    rt.set_actor_value(me, "marksman", 15.0);
    rt.set_actor_value(me, "smithing", 15.0);
    rt.add_item(me, bid(GOLD), gold);
    rt
}

fn gold(rt: &Runtime) -> u32 {
    rt.item_count(rt.player(), bid(GOLD))
}

fn archery() -> GlobalFormId {
    bid(ARCHERY_TRAINER_REF)
}

#[test]
fn a_trainers_class_names_its_skill_and_limit() {
    let rt = game(0);
    let t = rt.trainer_of(archery()).expect("a trainer");
    assert_eq!((t.skill, t.max_level), ("marksman", 50));
    let t = rt.trainer_of(bid(SMITHING_TRAINER_REF)).expect("a trainer");
    assert_eq!((t.skill, t.max_level), ("smithing", 90));
    // A class that teaches nothing, and an actor that is none.
    assert_eq!(rt.trainer_of(bid(PLAIN_ACTOR_REF)), None);
    assert_eq!(rt.trainer_of(bid(MERCHANT_REF)), None);
    assert!(rt.training_offer(bid(PLAIN_ACTOR_REF)).is_none());
}

#[test]
fn a_training_costs_the_settings_times_the_level_and_takes_the_gold() {
    let mut rt = game(1_000);
    let offer = rt.training_offer(archery()).expect("an offer");
    // fTrainingMultCost 10 × level 15, plus 50 (UESP: 200 at 15).
    assert_eq!((offer.level, offer.cost, offer.gold), (15.0, 200, 1_000));
    assert_eq!((offer.trained, offer.allowed), (0, TRAININGS_PER_LEVEL));
    assert_eq!(offer.refusal, None);
    let paid = rt.train(archery()).expect("trains");
    assert_eq!(paid.cost, 200);
    assert_eq!(gold(&rt), 800);
    let me = rt.player();
    assert_eq!(rt.actor_value(me, "marksman"), Some(16.0));
    // The skill's level counts towards the player's level, and the HUD
    // hears of it.
    assert_eq!(rt.query_stat("Skill Increases"), 1);
    assert_eq!(rt.query_stat("Training Sessions"), 1);
    assert_eq!(rt.take_skill_ups().len(), 1);
    // The next costs more: level 16.
    let offer = rt.training_offer(archery()).expect("an offer");
    assert_eq!((offer.level, offer.cost, offer.trained), (16.0, 210, 1));
}

#[test]
fn only_five_trainings_a_level_and_a_level_up_starts_again() {
    let mut rt = game(100_000);
    let me = rt.player();
    // Any trainer counts: three Archery, two Smithing.
    for _ in 0..3 {
        rt.train(archery()).expect("trains");
    }
    for _ in 0..2 {
        rt.train(bid(SMITHING_TRAINER_REF)).expect("trains");
    }
    assert_eq!(rt.trained_this_level(), 5);
    let before = gold(&rt);
    assert_eq!(rt.train(archery()), Err(TrainingRefusal::NoneLeft));
    assert_eq!(
        rt.training_offer(archery()).and_then(|o| o.refusal),
        Some(TrainingRefusal::NoneLeft)
    );
    assert_eq!(gold(&rt), before, "nothing was paid");
    assert_eq!(rt.actor_value(me, "marksman"), Some(18.0));
    // The levels the trainings gave are not worth a level yet; one more
    // comes.
    rt.add_player_xp(10_000.0);
    assert!(rt.level_up(Attribute::Health));
    assert_eq!(rt.trained_this_level(), 0);
    rt.train(archery()).expect("a new level, new trainings");
    assert_eq!(rt.trained_this_level(), 1);
}

#[test]
fn a_trainer_stops_at_its_maximum_and_a_poor_player_cannot_train() {
    let mut rt = game(0);
    let me = rt.player();
    assert_eq!(rt.train(archery()), Err(TrainingRefusal::NoGold));
    // 1 gold short.
    rt.add_item(me, bid(GOLD), 199);
    assert_eq!(rt.train(archery()), Err(TrainingRefusal::NoGold));
    assert_eq!(rt.actor_value(me, "marksman"), Some(15.0));
    assert_eq!(rt.trained_this_level(), 0);
    rt.add_item(me, bid(GOLD), 100_000);
    // A journeyman takes the player no higher than 50.
    rt.set_actor_value(me, "marksman", 49.0);
    let offer = rt.train(archery()).expect("49 to 50");
    assert_eq!(offer.cost, 540);
    assert_eq!(rt.actor_value(me, "marksman"), Some(50.0));
    assert_eq!(rt.train(archery()), Err(TrainingRefusal::TooHigh));
    assert_eq!(rt.trained_this_level(), 1, "a refusal is not a training");
    // Above 50 the next trainer's range costs three times, above 75 five
    // times; at 50 it is still the journeyman's rate.
    rt.set_actor_value(me, "smithing", 50.0);
    assert_eq!(
        rt.training_offer(bid(SMITHING_TRAINER_REF)).unwrap().cost,
        550
    );
    rt.set_actor_value(me, "smithing", 51.0);
    assert_eq!(
        rt.training_offer(bid(SMITHING_TRAINER_REF)).unwrap().cost,
        1_580
    );
    rt.set_actor_value(me, "smithing", 89.0);
    assert_eq!(
        rt.training_offer(bid(SMITHING_TRAINER_REF)).unwrap().cost,
        4_500
    );
    rt.train(bid(SMITHING_TRAINER_REF)).expect("89 to 90");
    assert_eq!(
        rt.train(bid(SMITHING_TRAINER_REF)),
        Err(TrainingRefusal::TooHigh)
    );
}

#[test]
fn a_refused_training_is_no_session_and_the_allowance_is_the_setting() {
    // The base game has no setting: five. A plugin may set it.
    let w = common::world_of(vec![
        ("Barter.esm", barter_plugin()),
        ("Allowed.esm", training_allowed_plugin(2)),
    ]);
    assert_eq!(
        runtime_on(w.clone()).training_settings().allowed_per_level,
        2
    );
    let mut rt = runtime_on(w);
    let me = rt.player();
    rt.add_item(me, bid(GOLD), 100_000);
    rt.set_actor_value(me, "marksman", 15.0);
    assert_eq!(rt.training_offer(archery()).unwrap().allowed, 2);
    rt.train(archery()).expect("trains");
    rt.train(archery()).expect("trains");
    assert_eq!(rt.train(archery()), Err(TrainingRefusal::NoneLeft));
    assert_eq!(rt.query_stat("Training Sessions"), 2, "a refusal is none");
    assert_eq!(runtime_on(world()).training_settings().allowed_per_level, 5);
}

#[test]
fn the_topics_fragment_asks_the_game_to_open_the_menu() {
    let mut rt = game(0);
    let who = sky_papyrus::ObjRef::new(form_handle(archery()), "Actor");
    // `Game.ShowTrainingMenu(akSpeaker)`, as the trainer topics' fragments
    // call it.
    call_static(
        &mut rt,
        "Game",
        "ShowTrainingMenu",
        vec![Value::Object(who)],
    );
    assert_eq!(rt.take_training_requests(), [archery()]);
    assert!(rt.take_training_requests().is_empty());
    // No actor, nothing queued.
    call_static(&mut rt, "Game", "ShowTrainingMenu", vec![Value::None]);
    assert!(rt.take_training_requests().is_empty());
    let room = sky_papyrus::ObjRef::new(form_handle(bid(ROOM)), "Cell");
    call_static(
        &mut rt,
        "Game",
        "ShowTrainingMenu",
        vec![Value::Object(room)],
    );
    assert!(rt.take_training_requests().is_empty());
}

#[test]
fn trainings_taken_survive_a_save_and_a_load_clears_the_requests() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    let me = rt.player();
    rt.set_actor_value(me, "marksman", 15.0);
    rt.add_item(me, bid(GOLD), 10_000);
    rt.train(archery()).expect("trains");
    rt.train(archery()).expect("trains");
    let snap = rt.snapshot();
    assert_eq!(snap.progression.trained, 2);
    // A game that loads it has them.
    let mut loaded = runtime_on(w);
    let me = loaded.player();
    loaded.set_actor_value(me, "marksman", 16.0);
    loaded.add_item(me, bid(GOLD), 10_000);
    call_static(
        &mut loaded,
        "Game",
        "ShowTrainingMenu",
        vec![Value::Object(sky_papyrus::ObjRef::new(
            form_handle(archery()),
            "Actor",
        ))],
    );
    loaded.restore(&snap);
    assert_eq!(loaded.trained_this_level(), 2);
    assert!(
        loaded.take_training_requests().is_empty(),
        "a request of the old game does not open a menu in the new one"
    );
    for _ in 0..3 {
        loaded.train(archery()).expect("trains");
    }
    assert_eq!(loaded.train(archery()), Err(TrainingRefusal::NoneLeft));
}

fn speechcraft_tree(rt: &Runtime) -> (u32, u32) {
    let tree = rt.perk_tree(SPEECH).expect("the Speech tree");
    let at = |perk: u32| {
        tree.perk_nodes()
            .find(|n| n.perk == Some(bid(perk)))
            .map(|n| n.index)
            .expect("a node")
    };
    (at(HAGGLING), at(CHARMER))
}

#[test]
fn a_skill_at_100_goes_back_to_15_with_its_perks_refunded() {
    let mut rt = game(0);
    let me = rt.player();
    let (haggling, charmer) = speechcraft_tree(&rt);
    assert_eq!(rt.make_legendary(SPEECH), Err(LegendaryRefusal::NotMaxed));
    assert_eq!(
        rt.make_legendary("health"),
        Err(LegendaryRefusal::NotASkill)
    );
    rt.set_actor_value(me, SPEECH, 100.0);
    rt.set_perk_points(2);
    rt.take_perk(SPEECH, haggling).expect("Haggling");
    rt.take_perk(SPEECH, charmer).expect("Charmer");
    assert_eq!(rt.perk_points(), 0);
    // A perk of another tree is not touched.
    assert!(rt.add_perk(me, bid(BRIBER)));
    rt.add_player_xp(7.0);
    let made = rt.make_legendary(SPEECH).expect("legendary");
    assert_eq!((made.count, made.refunded), (1, 2));
    assert_eq!(rt.actor_value(me, SPEECH), Some(15.0));
    assert_eq!(rt.perk_points(), 2);
    assert!(!rt.has_perk(me, bid(HAGGLING)) && !rt.has_perk(me, bid(CHARMER)));
    assert!(rt.has_perk(me, bid(BRIBER)));
    assert_eq!(rt.legendary_count(SPEECH), 1);
    assert_eq!(rt.legendary_count("onehanded"), 0);
    // The player's own level is untouched, and the skill is no longer
    // legendary material.
    assert_eq!(rt.player_xp(), 7.0);
    assert_eq!(rt.make_legendary(SPEECH), Err(LegendaryRefusal::NotMaxed));
    // The perks can be taken again with the points.
    rt.take_perk(SPEECH, haggling).expect("Haggling again");
    // A second time counts.
    rt.set_actor_value(me, SPEECH, 100.0);
    let made = rt.make_legendary(SPEECH).expect("legendary again");
    assert_eq!((made.count, made.refunded), (2, 1));
    assert_eq!(rt.perk_points(), 2);
}

#[test]
fn legendary_skills_survive_a_save() {
    let w = world();
    let mut rt = runtime_on(w.clone());
    let me = rt.player();
    rt.set_actor_value(me, SPEECH, 100.0);
    rt.make_legendary(SPEECH).expect("legendary");
    rt.set_actor_value(me, SPEECH, 100.0);
    rt.make_legendary(SPEECH).expect("legendary");
    let snap = rt.snapshot();
    let mut loaded = runtime_on(w);
    assert_eq!(loaded.legendary_count(SPEECH), 0);
    loaded.restore(&snap);
    assert_eq!(loaded.legendary_count(SPEECH), 2);
}
