//! Shouts: the `SHOU` records, words of power, the voice slot, the
//! hold of the shout key and the voice's recovery, over the synthetic
//! magic plugin of `sky_world::magic_fixture`.
use crate::common;

use std::sync::Arc;
use std::time::Duration;

use common::social::*;
use common::*;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource, Value};
use sky_runtime::shouts::{NoShout, ShoutSettings};
use sky_runtime::{Runtime, form_handle, summarize_log};
use sky_world::World;
use sky_world::magic_fixture as fx;

fn mg(local: u32) -> GlobalFormId {
    GlobalFormId::new(1, local)
}

fn magic_world() -> Arc<World<'static>> {
    world_of(vec![
        ("Social.esm", common::social::plugin()),
        ("Magic.esp", fx::magic_plugin(None)),
    ])
}

fn booted() -> (Runtime, MemoryLog) {
    let mut src = MemorySource::default();
    for s in library().iter().chain(game_scripts().iter()) {
        src.insert(s.name(), s.build());
    }
    let log = MemoryLog::default();
    let mut rt = Runtime::new(magic_world(), src, log.clone());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    (rt, log)
}

fn errors(log: &MemoryLog) -> usize {
    summarize_log(&log.entries()).errors
}

fn form(id: GlobalFormId, class: &str) -> Value {
    Value::Object(sky_papyrus::ObjRef::new(form_handle(id), class))
}

fn actor(id: GlobalFormId) -> sky_papyrus::ObjRef {
    sky_papyrus::ObjRef::new(form_handle(id), "Actor")
}

#[test]
fn the_shout_key_shouts_one_two_or_three_words_by_how_long_it_is_held() {
    let s = ShoutSettings::default();
    assert_eq!((s.second_word, s.third_word), (0.2, 0.9));
    assert_eq!(s.words_held(0.0, 3), 1);
    assert_eq!(s.words_held(0.19, 3), 1);
    assert_eq!(s.words_held(0.2, 3), 2);
    assert_eq!(s.words_held(0.89, 3), 2);
    assert_eq!(s.words_held(0.9, 3), 3);
    assert_eq!(s.words_held(5.0, 3), 3);
    // No more than the shouter can use.
    assert_eq!(s.words_held(5.0, 1), 1);
    assert_eq!(s.words_held(0.5, 0), 0);
    assert_eq!(s.hold_for(1), 0.0);
    assert_eq!(s.hold_for(2), 0.2);
    assert_eq!(s.hold_for(3), 0.9);
}

#[test]
fn a_shout_reads_its_words_spells_and_recovery() {
    let (rt, _) = booted();
    let d = rt.shout_def(mg(fx::UNRELENTING_FORCE)).expect("the shout");
    assert_eq!(d.edid, "UnrelentingForceShout");
    let words: Vec<_> = d
        .words
        .iter()
        .map(|w| (w.word, w.spell, w.recovery))
        .collect();
    assert_eq!(
        words,
        vec![
            (Some(mg(fx::WORD_FUS)), Some(mg(fx::PUSH_1)), 15.0),
            (Some(mg(fx::WORD_RO)), Some(mg(fx::PUSH_2)), 20.0),
            (Some(mg(fx::WORD_DAH)), Some(mg(fx::PUSH_3)), 45.0),
        ]
    );
    assert!(rt.shout_def(mg(fx::PUSH_1)).is_none());
    assert_eq!(
        rt.find_shout("unrelentingforceshout").map(|d| d.id),
        Some(mg(fx::UNRELENTING_FORCE))
    );
}

#[test]
fn the_player_shouts_the_words_it_learned_and_unlocked_in_order() {
    let (mut rt, _) = booted();
    let (p, uf) = (rt.player(), mg(fx::UNRELENTING_FORCE));
    // Not its shout yet.
    assert_eq!(rt.shout(p, uf, 1), Err(NoShout::NoShout));
    assert!(rt.equip_shout(p, uf));
    assert_eq!(rt.shout(p, uf, 1), Err(NoShout::NoWords));
    assert_eq!(rt.equipped_shout(p), Some(uf));
    assert!(rt.actor_shouts(p).contains(&uf));
    // Learned but not unlocked: not usable.
    rt.teach_word(mg(fx::WORD_FUS));
    assert_eq!(rt.shout_words(p, uf), 0);
    rt.unlock_word(mg(fx::WORD_FUS));
    assert_eq!(rt.shout_words(p, uf), 1);
    // Dah without Ro: only Fus.
    rt.unlock_word(mg(fx::WORD_DAH));
    assert_eq!(rt.shout_words(p, uf), 1);
    rt.unlock_word(mg(fx::WORD_RO));
    assert_eq!(rt.shout_words(p, uf), 3);
    // Not a word.
    assert!(!rt.unlock_word(mg(fx::PUSH_1)));
}

#[test]
fn a_shout_casts_its_words_spell_and_the_voice_recovers_for_its_time() {
    let (mut rt, _) = booted();
    let (p, uf) = (rt.player(), mg(fx::UNRELENTING_FORCE));
    rt.equip_shout(p, uf);
    for w in [fx::WORD_FUS, fx::WORD_RO] {
        rt.unlock_word(mg(w));
    }
    // Three asked, two known: Fus Ro, 20 seconds.
    let s = rt.shout(p, uf, 3).expect("shouted");
    assert_eq!((s.words, s.spell, s.recovery), (2, mg(fx::PUSH_2), 20.0));
    assert_eq!(rt.voice_recovery(p), 20.0);
    assert_eq!(rt.shout(p, uf, 1), Err(NoShout::Recovering));
    rt.tick_shouts(19.5);
    assert_eq!(rt.shout(p, uf, 1), Err(NoShout::Recovering));
    rt.tick_shouts(0.5);
    assert_eq!(rt.voice_recovery(p), 0.0);
    let s = rt.shout(p, uf, 1).expect("shouted");
    assert_eq!((s.words, s.spell, s.recovery), (1, mg(fx::PUSH_1), 15.0));
    // `ShoutRecoveryMult` (the Blessing of Talos: 0.8).
    rt.set_voice_recovery(p, 0.0);
    rt.set_actor_value(p, "ShoutRecoveryMult", 0.8);
    let s = rt.shout(p, uf, 2).expect("shouted");
    assert!((s.recovery - 16.0).abs() < 1e-4, "{}", s.recovery);
}

#[test]
fn an_npc_shouts_every_word_of_its_shouts() {
    let (mut rt, _) = booted();
    let (npc, uf) = (gid(GUARD), mg(fx::UNRELENTING_FORCE));
    assert_eq!(rt.shout(npc, uf, 3), Err(NoShout::NoShout));
    assert!(rt.add_shout(npc, uf));
    assert!(!rt.add_shout(npc, uf));
    assert!(!rt.add_shout(npc, mg(fx::PUSH_1)));
    assert_eq!(rt.shout_words(npc, uf), 3);
    let s = rt.shout(npc, uf, 3).expect("shouted");
    assert_eq!((s.spell, s.recovery), (mg(fx::PUSH_3), 45.0));
    // Its voice is its own.
    assert_eq!(rt.voice_recovery(rt.player()), 0.0);
}

#[test]
fn scripts_teach_unlock_equip_and_time_the_voice() {
    let (mut rt, log) = booted();
    let p = rt.player();
    let uf = mg(fx::UNRELENTING_FORCE);
    let fus = form(mg(fx::WORD_FUS), "WordOfPower");
    call_static(&mut rt, "Game", "TeachWord", vec![fus.clone()]);
    assert!(matches!(
        call_static(&mut rt, "Game", "IsWordUnlocked", vec![fus.clone()]),
        Value::Bool(false)
    ));
    call_static(&mut rt, "Game", "UnlockWord", vec![fus.clone()]);
    assert!(matches!(
        call_static(&mut rt, "Game", "IsWordUnlocked", vec![fus]),
        Value::Bool(true)
    ));
    let shout = form(uf, "Shout");
    // Had since the word was taught.
    assert!(matches!(
        call(&mut rt, actor(p), "AddShout", vec![shout.clone()]),
        Value::Bool(false)
    ));
    call(&mut rt, actor(p), "EquipShout", vec![shout.clone()]);
    assert_eq!(rt.equipped_shout(p), Some(uf));
    let got = call(&mut rt, actor(p), "GetEquippedShout", vec![]);
    assert!(matches!(got, Value::Object(_)), "{got:?}");
    call(
        &mut rt,
        actor(p),
        "SetVoiceRecoveryTime",
        vec![Value::Float(7.5)],
    );
    assert!(matches!(
        call(&mut rt, actor(p), "GetVoiceRecoveryTime", vec![]),
        Value::Float(f) if f == 7.5
    ));
    assert!(matches!(
        call(&mut rt, actor(p), "RemoveShout", vec![shout]),
        Value::Bool(true)
    ));
    assert_eq!(rt.equipped_shout(p), None);
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn shouting_survives_a_snapshot() {
    let (mut rt, log) = booted();
    let (p, npc, uf) = (rt.player(), gid(GUARD), mg(fx::UNRELENTING_FORCE));
    rt.unlock_word(mg(fx::WORD_FUS));
    rt.teach_word(mg(fx::WORD_RO));
    rt.equip_shout(p, uf);
    rt.add_shout(npc, uf);
    rt.shout(npc, uf, 3).expect("shouted");
    rt.tick_shouts(5.0);
    let snap = rt.snapshot();
    assert_eq!(snap.shouts.recovery, vec![(npc, 40.0)]);
    let mut src = MemorySource::default();
    for s in library().iter().chain(game_scripts().iter()) {
        src.insert(s.name(), s.build());
    }
    let mut copy = Runtime::new(magic_world(), src, log.clone());
    copy.restore(&snap);
    assert!(copy.is_word_unlocked(mg(fx::WORD_FUS)));
    assert!(!copy.is_word_unlocked(mg(fx::WORD_RO)));
    assert_eq!(copy.equipped_shout(p), Some(uf));
    assert_eq!(copy.shout_words(p, uf), 1);
    assert_eq!(copy.voice_recovery(npc), 40.0);
    assert_eq!(copy.snapshot().shouts, snap.shouts);
    // A word known or unlocked already counts once; the guard's shout
    // is not the player's.
    copy.unlock_word(mg(fx::WORD_FUS));
    assert_eq!(copy.query_stat("Words Of Power Learned"), 2);
    assert_eq!(copy.query_stat("Words Of Power Unlocked"), 1);
    assert_eq!(copy.query_stat("Times Shouted"), 0);
}

#[test]
fn a_greater_power_is_ready_once_a_day_and_a_lesser_one_always() {
    let (mut rt, log) = booted();
    let (day, lesser) = (mg(fx::DAILY_POWER), mg(fx::BATTLE_CRY));
    let hours = |rt: &mut Runtime, h: f64| rt.advance_time(Duration::ZERO, false, h);
    assert!(rt.power_ready(day));
    for p in [day, lesser] {
        rt.use_power(p);
    }
    assert!(!rt.power_ready(day));
    assert!(rt.power_ready(lesser));
    hours(&mut rt, 23.5);
    assert!(!rt.power_ready(day));

    // The use is saved, and a save without it has every power ready.
    let snap = rt.snapshot();
    assert_eq!(snap.powers_used, [(day, 0.0)]);
    let (mut copy, _) = booted();
    copy.restore(&snap);
    assert!(!copy.power_ready(day));
    hours(&mut copy, 0.5);
    assert!(copy.power_ready(day));
    copy.restore(&Default::default());
    assert!(copy.power_ready(day));

    // A clock behind the use (a hand-made save) does not lock it, and
    // what a save cannot hold is dropped.
    let mut odd = snap.clone();
    for at in [1e30, f64::NAN, f64::INFINITY, -5.0] {
        odd.powers_used = vec![(day, at)];
        copy.restore(&odd);
        assert!(copy.power_ready(day), "{at}");
    }

    // Uses that are over are not kept.
    hours(&mut rt, 1.0);
    assert!(rt.power_ready(day));
    rt.use_power(day);
    assert_eq!(rt.snapshot().powers_used, [(day, 24.5)]);
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn push_actor_away_asks_the_game_to_push() {
    use sky_runtime::magic::MagicEvent;
    let (mut rt, log) = booted();
    let p = rt.player();
    let npc = gid(GUARD);
    rt.take_magic_events();
    call(
        &mut rt,
        actor(p),
        "PushActorAway",
        vec![Value::Object(actor(npc)), Value::Float(15.0)],
    );
    // No force, no push.
    call(
        &mut rt,
        actor(p),
        "PushActorAway",
        vec![Value::Object(actor(npc)), Value::Float(0.0)],
    );
    assert_eq!(
        rt.take_magic_events(),
        vec![MagicEvent::Push {
            source: p,
            target: npc,
            force: 15.0
        }]
    );
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn knock_area_effect_asks_the_game_to_knock_around() {
    use sky_runtime::magic::MagicEvent;
    let (mut rt, log) = booted();
    let p = rt.player();
    rt.take_magic_events();
    for (magnitude, radius) in [
        (3.0, 500.0),
        // Nothing to knock with, or nobody within reach.
        (0.0, 500.0),
        (-1.0, 500.0),
        (f32::NAN, 500.0),
        (1.0, 0.0),
        (1.0, f32::INFINITY),
    ] {
        let args = vec![Value::Float(magnitude), Value::Float(radius)];
        call(&mut rt, actor(p), "KnockAreaEffect", args);
    }
    assert_eq!(
        rt.take_magic_events(),
        vec![MagicEvent::Knock {
            source: p,
            magnitude: 1.0,
            radius: 500.0
        }]
    );
    assert_eq!(errors(&log), 0, "{}", log.text());
}

/// CK wiki "SetForcedLandingMarker - Actor" and "GetForcedLandingMarker -
/// Actor": kept until set to None, through a save.
#[test]
fn a_forced_landing_marker_is_kept_until_cleared_and_saved() {
    let (mut rt, log) = booted();
    let (p, dragon) = (rt.player(), gid(GUARD));
    let set = |rt: &mut Runtime, to: Value| {
        call(rt, actor(dragon), "SetForcedLandingMarker", vec![to]);
    };
    set(&mut rt, Value::Object(actor(p)));
    assert_eq!(rt.forced_landing_marker(dragon), Some(p));
    let got = call(&mut rt, actor(dragon), "GetForcedLandingMarker", vec![]);
    assert!(matches!(got, Value::Object(o) if o.handle == actor(p).handle));
    let snap = rt.snapshot();
    assert_eq!(snap.forced_landing, [(dragon, p)]);
    set(&mut rt, Value::None);
    assert_eq!(rt.forced_landing_marker(dragon), None);
    let got = call(&mut rt, actor(dragon), "GetForcedLandingMarker", vec![]);
    assert!(matches!(got, Value::None));
    rt.restore(&snap);
    assert_eq!(rt.forced_landing_marker(dragon), Some(p));
    // A save from before has none, over a running game too.
    let mut old = snap.clone();
    old.forced_landing.clear();
    rt.restore(&old);
    assert_eq!(rt.forced_landing_marker(dragon), None);
    assert_eq!(errors(&log), 0, "{}", log.text());
}
