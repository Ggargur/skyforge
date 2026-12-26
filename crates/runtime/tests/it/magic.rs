//! Magic: spell records, cost, the effects on actors, resistance,
//! abilities, scripts and the save, over the social plugin and the
//! synthetic magic plugin of `sky_world::magic_fixture`.
use crate::common;

use std::sync::Arc;
use std::time::Duration;

use common::social::*;
use common::*;

use sky_esp::testutil::{group, record, sub, tes4};
use sky_loadorder::GlobalFormId;
use sky_papyrus::testutil::{Func, Script};
use sky_papyrus::{MemoryLog, MemorySource, Value};
use sky_runtime::magic::{
    ActiveEffect, Applied, CONCENTRATION_LINGER, Cast, CastRequest, HAND_LEFT, HAND_RIGHT,
    MAX_EFFECTS, MagicItem, MagicKind,
};
use sky_runtime::{Runtime, form_handle, summarize_log};
use sky_world::World;
use sky_world::magic_fixture as fx;

/// A form of the magic plugin (the second one loaded).
fn mg(local: u32) -> GlobalFormId {
    GlobalFormId::new(1, local)
}

fn magic_world() -> Arc<World<'static>> {
    let script = vmad(&[("MagicProbe", vec![])]);
    world_of(vec![
        ("Social.esm", common::social::plugin()),
        ("Magic.esp", fx::magic_plugin(Some(&script))),
    ])
}

/// The script on the scripted effect: says when it starts and ends, and
/// what its natives answer.
fn probe() -> Script {
    let actors = [("t", "Actor"), ("c", "Actor")];
    Script::new("MagicProbe")
        .extends("ActiveMagicEffect")
        .func(
            "",
            "OnEffectStart",
            Func::new("None")
                .params(&actors)
                .locals(&[
                    ("::NoneVar", "None"),
                    ("a", "Actor"),
                    ("e", "MagicEffect"),
                    ("id", "Int"),
                    ("s", "String"),
                ])
                .code(
                    "CallMethod GetFormID t id\nCast s id\nStrCat s \"start on \" s\n\
                     CallStatic Debug Trace ::NoneVar s 0\n\
                     CallMethod GetTargetActor self a\nCallMethod GetFormID a id\n\
                     Cast s id\nStrCat s \"target \" s\nCallStatic Debug Trace ::NoneVar s 0\n\
                     CallMethod GetCasterActor self a\nCallMethod GetFormID a id\n\
                     Cast s id\nStrCat s \"caster \" s\nCallStatic Debug Trace ::NoneVar s 0\n\
                     CallMethod GetBaseObject self e\nCallMethod GetFormID e id\n\
                     Cast s id\nStrCat s \"effect \" s\nCallStatic Debug Trace ::NoneVar s 0\n\
                     CallMethod RegisterForSingleUpdate self ::NoneVar 1.0",
                ),
        )
        .func("", "OnUpdate", event(&trace("effect update")))
        .func(
            "",
            "OnLocationChange",
            event(&trace("effect moved")).params(&[("a", "Location"), ("b", "Location")]),
        )
        .func(
            "",
            "OnObjectEquipped",
            event(&trace("effect equipped")).params(&[("a", "Form"), ("b", "ObjectReference")]),
        )
        .func(
            "",
            "OnObjectUnequipped",
            event(&trace("effect unequipped")).params(&[("a", "Form"), ("b", "ObjectReference")]),
        )
        .func(
            "",
            "OnEffectFinish",
            event(&trace("effect finish")).params(&actors),
        )
        .func("", "EndIt", event("CallMethod Dispel self ::NoneVar"))
}

fn booted() -> (Runtime, MemoryLog) {
    booted_on(magic_world())
}

fn booted_on(at: Arc<World<'static>>) -> (Runtime, MemoryLog) {
    let mut src = MemorySource::default();
    for s in library().iter().chain(game_scripts().iter()) {
        src.insert(s.name(), s.build());
    }
    let p = probe();
    src.insert(p.name(), p.build());
    let log = MemoryLog::default();
    let mut rt = Runtime::new(at, src, log.clone());
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    (rt, log)
}

fn item(rt: &Runtime, local: u32) -> Arc<MagicItem> {
    rt.magic_item(mg(local)).expect("a magic item")
}

/// `caster` puts `spell` on `target`, all at once.
fn apply(rt: &mut Runtime, spell: u32, target: GlobalFormId, caster: GlobalFormId) -> Applied {
    let it = item(rt, spell);
    rt.apply_magic(Cast {
        item: &it,
        target,
        caster: Some(caster),
        seconds: None,
        splash: false,
    })
}

/// A concentration spell reaching `target` for `seconds`.
fn stream(
    rt: &mut Runtime,
    spell: u32,
    target: GlobalFormId,
    caster: GlobalFormId,
    seconds: f32,
) -> Applied {
    let it = item(rt, spell);
    rt.apply_magic(Cast {
        item: &it,
        target,
        caster: Some(caster),
        seconds: Some(seconds),
        splash: false,
    })
}

fn health(rt: &Runtime, id: GlobalFormId) -> f32 {
    rt.actor_value(id, "Health").expect("an actor")
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

fn obj(id: GlobalFormId, class: &str) -> sky_papyrus::ObjRef {
    sky_papyrus::ObjRef::new(form_handle(id), class)
}

fn form_value(id: GlobalFormId, class: &str) -> Value {
    Value::Object(sky_papyrus::ObjRef::new(form_handle(id), class))
}

// ---------------------------------------------------------------- records

#[test]
fn spells_are_read_with_their_effects_and_found_by_name() {
    let (rt, _) = booted();
    let flames = item(&rt, fx::FLAMES);
    assert_eq!(flames.kind, MagicKind::Spell);
    assert!(flames.concentration() && flames.hostile());
    assert_eq!(flames.delivery, sky_records::magic::delivery::AIMED);
    assert_eq!(flames.effects.len(), 1);
    let e = &flames.effects[0];
    assert_eq!((e.magnitude, e.area, e.duration), (8.0, 0, 1));
    assert_eq!(e.def.actor_value, Some("health"));
    assert_eq!(e.def.resist, Some("fireresist"));
    assert_eq!(e.def.skill, Some("destruction"));
    assert_eq!(flames.projectile(), Some(mg(fx::FLAME_PROJECTILE)));
    assert_eq!(flames.skill(), Some("destruction"));

    let bolt = item(&rt, fx::FIREBOLT);
    assert!(!bolt.concentration());
    assert_eq!(bolt.charge_time, 0.5);
    assert_eq!(bolt.projectile(), Some(mg(fx::BOLT_PROJECTILE)));
    assert_eq!(item(&rt, fx::FIREBALL).area(), 15);

    let ench = item(&rt, fx::FIRE_ENCHANTMENT);
    assert_eq!(ench.kind, MagicKind::Enchantment);
    assert_eq!(
        (ench.base_cost(), ench.charge, ench.staff),
        (10.0, 100.0, false)
    );
    assert!(item(&rt, fx::STAFF_ENCHANTMENT).staff);
    assert_eq!(item(&rt, fx::FIREBALL_SCROLL).kind, MagicKind::Scroll);
    assert_eq!(item(&rt, fx::PARALYSIS_POISON).kind, MagicKind::Poison);
    assert_eq!(item(&rt, fx::HEALTH_POTION).kind, MagicKind::Potion);

    assert_eq!(
        rt.find_magic_item("fireBOLT").map(|i| i.id),
        Some(mg(fx::FIREBOLT))
    );
    assert_eq!(rt.find_magic_item("NoSuchSpell"), None);
    // Not magic: a keyword, an effect.
    assert_eq!(rt.magic_item(mg(fx::KEYWORD)), None);
    assert_eq!(rt.magic_item(mg(fx::FIRE_EFFECT)), None);
    assert!(rt.magic_effect(mg(fx::FIRE_EFFECT)).is_some());
    assert_eq!(rt.magic_effect(mg(fx::FLAMES)), None);
    assert_eq!(rt.data_errors(), Vec::<String>::new());
}

// ------------------------------------------------------------------- cost

#[test]
fn cost_follows_the_effects_and_the_casters_skill() {
    let (mut rt, _) = booted();
    let player = rt.player();
    // floor(base cost x (magnitude x duration / 10)^1.1), 0 as 1.
    assert_eq!(item(&rt, fx::FLAMES).base_cost(), 14.0);
    assert_eq!(item(&rt, fx::FIREBOLT).base_cost(), 41.0);
    assert_eq!(item(&rt, fx::HEALING).base_cost(), 12.0);
    // A manual cost is the cost.
    assert_eq!(item(&rt, fx::MANUAL).base_cost(), 99.0);

    // The player: 1 - (skill x 0.0025)^0.65.
    for skill in [0.0f32, 15.0, 50.0, 100.0] {
        rt.set_actor_value(player, "Destruction", skill);
        let want = 41.0 * (1.0 - (skill * 0.0025).powf(0.65));
        let got = rt.spell_cost(player, &item(&rt, fx::FIREBOLT));
        assert!(near(got, want), "skill {skill}: {got} vs {want}");
    }
    // Another school's skill does not matter.
    rt.set_actor_value(player, "Restoration", 0.0);
    assert!(near(rt.spell_cost(player, &item(&rt, fx::HEALING)), 12.0));
    // Scrolls, enchantments and abilities cost no magicka.
    for free in [fx::FIREBALL_SCROLL, fx::FIRE_ENCHANTMENT, fx::FROST_ABILITY] {
        assert_eq!(rt.spell_cost(player, &item(&rt, free)), 0.0);
    }
    // An NPC pays less with skill too, never less than nothing.
    let npc = gid(GUARD);
    rt.set_actor_value(npc, "Destruction", 0.0);
    assert!(near(rt.spell_cost(npc, &item(&rt, fx::FIREBOLT)), 41.0));
    rt.set_actor_value(npc, "Destruction", 100.0);
    let c = rt.spell_cost(npc, &item(&rt, fx::FIREBOLT));
    assert!(c > 0.0 && c < 41.0, "{c}");
}

#[test]
fn magicka_is_spent_only_when_there_is_enough_and_waits_to_come_back() {
    let (mut rt, _) = booted();
    let player = rt.player();
    assert_eq!(rt.actor_value(player, "Magicka"), Some(100.0));
    assert!(!rt.spend_magicka(player, 150.0));
    assert_eq!(rt.actor_value(player, "Magicka"), Some(100.0));
    rt.set_actor_value(player, "MagickaRate", 3.0);
    assert!(rt.spend_magicka(player, 41.0));
    assert_eq!(rt.actor_value(player, "Magicka"), Some(59.0));
    // fDamagedMagickaRegenDelay (0.5 s): nothing comes back before.
    rt.tick_magic(0.3);
    rt.regenerate(0.3);
    assert_eq!(rt.actor_value(player, "Magicka"), Some(59.0));
    rt.tick_magic(0.3);
    rt.regenerate(1.0);
    assert!(rt.actor_value(player, "Magicka").unwrap() > 59.0);
    assert!(rt.spend_magicka(player, 0.0));
}

// ----------------------------------------------------- damage, resistance

#[test]
fn a_firebolt_takes_health_once_and_resistances_lower_it() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    let full = f32::from(GUARD_HEALTH);
    let a = apply(&mut rt, fx::FIREBOLT, npc, player);
    assert_eq!((a.effects, a.kept_off, a.hostile), (1, 0, true));
    assert!(near(a.damage, 25.0) && near(a.raw, 25.0));
    assert!(near(health(&rt, npc), full - 25.0));
    // Nothing more over time.
    rt.tick_magic(1.0);
    assert!(near(health(&rt, npc), full - 25.0));
    assert!(rt.active_effects(npc).is_empty());

    // 50% fire resistance halves it; 20% magic resistance on top.
    rt.set_actor_value(npc, "FireResist", 50.0);
    let a = apply(&mut rt, fx::FIREBOLT, npc, player);
    assert!(near(a.damage, 12.5), "{a:?}");
    rt.set_actor_value(npc, "MagicResist", 20.0);
    let a = apply(&mut rt, fx::FIREBOLT, npc, player);
    assert!(near(a.damage, 10.0), "{a:?}");
    // Frost resistance is no help against fire.
    rt.set_actor_value(npc, "MagicResist", 0.0);
    rt.set_actor_value(npc, "FireResist", 0.0);
    rt.set_actor_value(npc, "FrostResist", 90.0);
    assert!(near(apply(&mut rt, fx::FIREBOLT, npc, player).damage, 25.0));
    // An NPC can be immune.
    rt.set_actor_value(npc, "FireResist", 100.0);
    let before = health(&rt, npc);
    let a = apply(&mut rt, fx::FIREBOLT, npc, player);
    assert_eq!((a.effects, a.kept_off, a.damage), (0, 1, 0.0));
    assert_eq!(health(&rt, npc), before);
}

#[test]
fn the_players_resistance_counts_for_at_most_85_percent() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    rt.set_actor_value(player, "FireResist", 100.0);
    let a = apply(&mut rt, fx::FIREBOLT, player, npc);
    assert!(near(a.damage, 25.0 * 0.15), "{a:?}");
    // Both capped: 0.15 x 0.15.
    rt.set_actor_value(player, "MagicResist", 300.0);
    let a = apply(&mut rt, fx::FIREBOLT, player, npc);
    assert!(near(a.damage, 25.0 * 0.15 * 0.15), "{a:?}");
    // A helpful spell is never resisted.
    rt.damage_actor_value(player, "Health", 60.0);
    let before = health(&rt, player);
    apply(&mut rt, fx::FAST_HEALING, player, player);
    assert!(near(health(&rt, player), before + 50.0));
}

#[test]
fn a_weakness_raises_what_fire_does_while_it_lasts() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    let a = apply(&mut rt, fx::WEAKNESS, npc, player);
    assert_eq!(a.effects, 1);
    assert_eq!(rt.actor_value(npc, "FireResist"), Some(-50.0));
    assert!(near(apply(&mut rt, fx::FIREBOLT, npc, player).damage, 37.5));
    // Cast again: it replaces itself, it does not stack.
    apply(&mut rt, fx::WEAKNESS, npc, player);
    assert_eq!(rt.actor_value(npc, "FireResist"), Some(-50.0));
    rt.tick_magic(0.0001);
    assert_eq!(rt.active_effects(npc).len(), 1);
    rt.tick_magic(29.0);
    assert_eq!(rt.actor_value(npc, "FireResist"), Some(-50.0));
    rt.tick_magic(1.5);
    assert_eq!(rt.actor_value(npc, "FireResist"), Some(0.0));
    assert!(rt.active_effects(npc).is_empty());
}

#[test]
fn hours_passing_at_once_end_effects_and_regenerate() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    apply(&mut rt, fx::WEAKNESS, npc, player);
    rt.set_actor_value(player, "HealRate", 0.7);
    let full = health(&rt, player);
    rt.damage_actor_value(player, "Health", full - 10.0);
    assert!(health(&rt, player) < full);
    // One hour at the default TimeScale is 180 seconds.
    rt.pass_effects(180.0);
    assert!(rt.active_effects(npc).is_empty());
    assert!(near(health(&rt, player), full));
}

#[test]
fn damage_over_time_is_dealt_as_time_passes() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    let full = f32::from(GUARD_HEALTH);
    let a = apply(&mut rt, fx::BURNING, npc, player);
    assert_eq!(a.damage, 0.0, "nothing at once");
    assert_eq!(health(&rt, npc), full);
    rt.tick_magic(1.0);
    assert!(near(health(&rt, npc), full - 5.0));
    rt.tick_magic(0.5);
    assert!(near(health(&rt, npc), full - 7.5));
    // The rest, and no more than its four seconds.
    rt.tick_magic(10.0);
    assert!(near(health(&rt, npc), full - 20.0));
    assert!(rt.active_effects(npc).is_empty());
}

#[test]
fn a_concentration_spell_deals_by_the_second_it_reaches_its_target() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    let full = f32::from(GUARD_HEALTH);
    let mut total = 0.0;
    for _ in 0..30 {
        let a = stream(&mut rt, fx::FLAMES, npc, player, 1.0 / 60.0);
        total += a.damage;
        rt.tick_magic(1.0 / 60.0);
    }
    // 8 a second for half a second, and time alone adds nothing.
    assert!(near(total, 4.0), "{total}");
    assert!((health(&rt, npc) - (full - 4.0)).abs() < 1e-2);
    // One effect while it goes on, with one id.
    let fx_list = rt.active_effects(npc);
    assert_eq!(fx_list.len(), 1);
    assert!(fx_list[0].concentration);
    let id = fx_list[0].id;
    stream(&mut rt, fx::FLAMES, npc, player, 1.0 / 60.0);
    assert_eq!(rt.active_effects(npc)[0].id, id);
    // It ends a moment after the spell stops.
    rt.tick_magic(CONCENTRATION_LINGER + 0.05);
    assert!(rt.active_effects(npc).is_empty());
    assert!((health(&rt, npc) - (full - 4.0 - 8.0 / 60.0)).abs() < 1e-2);
}

#[test]
fn healing_restores_health_up_to_the_maximum() {
    let (mut rt, _) = booted();
    let npc = gid(GUARD);
    let full = f32::from(GUARD_HEALTH);
    rt.damage_actor_value(npc, "Health", 70.0);
    let a = apply(&mut rt, fx::FAST_HEALING, npc, npc);
    assert!(!a.hostile);
    assert!(near(health(&rt, npc), full - 20.0));
    apply(&mut rt, fx::FAST_HEALING, npc, npc);
    assert_eq!(health(&rt, npc), full);
    rt.damage_actor_value(npc, "Health", 70.0);
    for _ in 0..60 {
        stream(&mut rt, fx::HEALING, npc, npc, 1.0 / 60.0);
        rt.tick_magic(1.0 / 60.0);
    }
    assert!((health(&rt, npc) - (full - 60.0)).abs() < 1e-2);
}

#[test]
fn a_dual_value_modifier_and_an_absorb_reach_both_sides() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    let full = f32::from(GUARD_HEALTH);
    let magicka = rt.actor_value(npc, "Magicka").unwrap();
    stream(&mut rt, fx::SPARKS, npc, player, 1.0);
    assert!(near(health(&rt, npc), full - 8.0));
    assert!(near(rt.actor_value(npc, "Magicka").unwrap(), magicka - 4.0));
    // Magicka never goes below none.
    stream(&mut rt, fx::SPARKS, npc, player, 1000.0);
    assert_eq!(rt.actor_value(npc, "Magicka"), Some(0.0));

    let (mut rt, _) = booted();
    rt.damage_actor_value(player, "Health", 30.0);
    stream(&mut rt, fx::DRAIN, npc, player, 2.0);
    assert!(near(health(&rt, npc), full - 10.0));
    assert!(near(health(&rt, player), 80.0));
}

// ------------------------------------------------- modifiers that recover

#[test]
fn of_two_armor_spells_only_the_stronger_counts() {
    let (mut rt, _) = booted();
    let player = rt.player();
    apply(&mut rt, fx::OAKFLESH, player, player);
    assert_eq!(rt.actor_value(player, "DamageResist"), Some(40.0));
    apply(&mut rt, fx::STONEFLESH, player, player);
    assert_eq!(rt.actor_value(player, "DamageResist"), Some(60.0));
    assert!(rt.dispel_spell(player, mg(fx::STONEFLESH)));
    assert_eq!(rt.actor_value(player, "DamageResist"), Some(40.0));
    assert!(!rt.dispel_spell(player, mg(fx::STONEFLESH)));
    rt.tick_magic(61.0);
    assert_eq!(rt.actor_value(player, "DamageResist"), Some(0.0));
}

#[test]
fn a_fortification_that_ends_does_not_kill() {
    let (mut rt, _) = booted();
    let player = rt.player();
    apply(&mut rt, fx::FORTIFY, player, player);
    assert_eq!(rt.actor_value_max(player, "Health"), Some(150.0));
    assert_eq!(health(&rt, player), 150.0);
    rt.damage_actor_value(player, "Health", 140.0);
    assert_eq!(health(&rt, player), 10.0);
    rt.tick_magic(11.0);
    assert_eq!(rt.actor_value_max(player, "Health"), Some(100.0));
    assert!(health(&rt, player) >= 1.0, "{}", health(&rt, player));
    assert!(!rt.is_dead(player));
}

#[test]
fn an_ability_works_while_the_actor_has_it() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    assert!(rt.add_spell(npc, mg(fx::FROST_ABILITY)));
    assert_eq!(rt.actor_value(npc, "FrostResist"), Some(50.0));
    // It does not run out, and DispelAllSpells leaves it.
    rt.tick_magic(10_000.0);
    assert_eq!(rt.actor_value(npc, "FrostResist"), Some(50.0));
    let a = apply(&mut rt, fx::ICE_SPIKE, npc, player);
    // Half the frost damage; the second effect's own condition (on its
    // MGEF) keeps it off.
    assert_eq!((a.effects, a.kept_off), (1, 1));
    assert!(near(a.damage, 10.0), "{a:?}");
    let r = call(&mut rt, obj(npc, "Actor"), "DispelAllSpells", vec![]);
    assert!(matches!(r, Value::None));
    assert_eq!(rt.actor_value(npc, "FrostResist"), Some(50.0));
    let r = call(
        &mut rt,
        obj(npc, "Actor"),
        "RemoveSpell",
        vec![form_value(mg(fx::FROST_ABILITY), "Spell")],
    );
    assert!(matches!(r, Value::Bool(true)));
    assert_eq!(rt.actor_value(npc, "FrostResist"), Some(0.0));
    assert!(rt.active_effects(npc).is_empty());
}

// ------------------------------------------------------- mind, paralysis

#[test]
fn paralysis_calm_fear_frenzy_and_light_show_in_the_flags() {
    let (mut rt, _) = booted();
    let (player, npc, low) = (rt.player(), gid(GUARD), gid(HERO));
    assert_eq!(rt.magic_flags(npc), Default::default());
    apply(&mut rt, fx::PARALYZE, npc, player);
    assert!(rt.magic_flags(npc).paralyzed);
    rt.tick_magic(9.0);
    assert!(rt.magic_flags(npc).paralyzed);
    rt.tick_magic(1.5);
    assert!(!rt.magic_flags(npc).paralyzed);
    // Resisted, an effect without a magnitude is shorter.
    rt.set_actor_value(npc, "PoisonResist", 50.0);
    apply(&mut rt, fx::PARALYZE, npc, player);
    assert_eq!(rt.active_effects(npc)[0].duration, Some(5.0));
    rt.dispel_spell(npc, mg(fx::PARALYZE));

    // Calm reaches level 6: the hero (5), not the guard (7).
    let a = apply(&mut rt, fx::CALM, npc, player);
    assert_eq!((a.effects, a.kept_off), (0, 1));
    assert!(!rt.magic_flags(npc).calmed);
    apply(&mut rt, fx::CALM, low, player);
    assert!(rt.magic_flags(low).calmed);
    apply(&mut rt, fx::FEAR, npc, player);
    apply(&mut rt, fx::FRENZY, npc, player);
    let f = rt.magic_flags(npc);
    assert!(f.afraid && f.frenzied && !f.calmed && !f.light);
    apply(&mut rt, fx::CANDLELIGHT, player, player);
    assert!(rt.magic_flags(player).light);
    rt.tick_magic(61.0);
    assert_eq!(rt.magic_flags(player), Default::default());
    assert_eq!(rt.magic_flags(npc), Default::default());
}

#[test]
fn a_cloak_names_its_spell_and_reach() {
    let (mut rt, _) = booted();
    let player = rt.player();
    assert!(rt.cloaks().is_empty());
    apply(&mut rt, fx::FLAME_CLOAK, player, player);
    let cloaks = rt.cloaks();
    assert_eq!(cloaks.len(), 1);
    assert_eq!((cloaks[0].0, cloaks[0].1), (player, mg(fx::CLOAK_BURN)));
    assert!(near(cloaks[0].2, 10.0 * sky_runtime::magic::FEET));
    rt.tick_magic(61.0);
    assert!(rt.cloaks().is_empty());
}

#[test]
fn a_poison_is_resisted_by_poison_resistance_alone() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    assert!(
        !rt.poison_weapon(player, mg(fx::HEALTH_POTION)),
        "not a poison"
    );
    assert!(rt.poison_weapon(player, mg(fx::PARALYSIS_POISON)));
    assert_eq!(rt.take_poison(player), Some(mg(fx::PARALYSIS_POISON)));
    assert_eq!(rt.take_poison(player), None, "one hit's worth");
    rt.set_actor_value(npc, "MagicResist", 100.0);
    apply(&mut rt, fx::PARALYSIS_POISON, npc, player);
    assert!(rt.magic_flags(npc).paralyzed, "magic resistance is no help");
    rt.dispel_spell(npc, mg(fx::PARALYSIS_POISON));
    rt.set_actor_value(npc, "PoisonResist", 100.0);
    let a = apply(&mut rt, fx::PARALYSIS_POISON, npc, player);
    assert_eq!((a.effects, a.kept_off), (0, 1));
    assert!(!rt.magic_flags(npc).paralyzed);
}

// ------------------------------------------------------------------ death

#[test]
fn magic_kills_and_the_dead_lose_their_effects() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    apply(&mut rt, fx::WEAKNESS, npc, player);
    apply(&mut rt, fx::BURNING, npc, player);
    rt.damage_actor_value(npc, "Health", f32::from(GUARD_HEALTH) - 3.0);
    assert!(!rt.is_dead(npc));
    rt.tick_magic(1.0);
    assert!(rt.is_dead(npc), "burned to death");
    rt.tick_magic(0.1);
    assert!(rt.active_effects(npc).is_empty());
    assert_eq!(rt.actor_value(npc, "FireResist"), Some(0.0));
    // Nothing lands on the dead.
    let a = apply(&mut rt, fx::FIREBOLT, npc, player);
    assert_eq!(a, Applied::default());
    // Nor on something that is not an actor.
    let a = apply(&mut rt, fx::FIREBOLT, gid(CHEST), player);
    assert_eq!(a, Applied::default());
}

#[test]
fn the_difficulty_scales_health_taken_by_magic() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    rt.set_magic_difficulty(0.5, 2.0);
    assert!(near(apply(&mut rt, fx::FIREBOLT, npc, player).damage, 12.5));
    assert!(near(apply(&mut rt, fx::FIREBOLT, player, npc).damage, 50.0));
    assert!(near(
        apply(&mut rt, fx::FIREBOLT, npc, gid(HERO)).damage,
        25.0
    ));
}

// ---------------------------------------------------------------- charges

#[test]
fn a_weapons_charge_runs_out() {
    let (mut rt, _) = booted();
    let player = rt.player();
    let sword = mg(0x999);
    rt.add_item(player, sword, 1);
    assert_eq!(rt.weapon_charge(player, sword, 25.0), 25.0);
    assert!(rt.use_charge(player, sword, 25.0, 10.0));
    assert!(rt.use_charge(player, sword, 25.0, 10.0));
    assert_eq!(rt.weapon_charge(player, sword, 25.0), 5.0);
    assert!(!rt.use_charge(player, sword, 25.0, 10.0), "5 left");
    assert_eq!(rt.weapon_charge(player, sword, 25.0), 5.0);
    // Another holder's is its own.
    assert_eq!(rt.weapon_charge(gid(GUARD), sword, 25.0), 25.0);
}

// ---------------------------------------------------------------- scripts

/// Adds what scripts traced since the last call to `said`; returns all.
fn hear(rt: &mut Runtime, said: &mut String) -> String {
    for m in rt.take_messages() {
        if let sky_runtime::Message::Trace { text, .. } = m {
            said.push_str(&text);
            said.push('\n');
        }
    }
    said.clone()
}

fn errors(log: &MemoryLog) -> usize {
    summarize_log(&log.entries()).errors
}

#[test]
fn an_effects_scripts_start_and_finish_with_it() {
    let (mut rt, log) = booted();
    let mut said = String::new();
    rt.take_messages();
    let (player, npc) = (rt.player(), gid(GUARD));
    let a = apply(&mut rt, fx::SCRIPTED, npc, player);
    assert_eq!(a.effects, 1);
    rt.run_ops(1_000_000);
    let text = hear(&mut rt, &mut said);
    let dec = |id: GlobalFormId| id.local_id();
    assert!(text.contains(&format!("start on {}", dec(npc))), "{text}");
    assert!(text.contains(&format!("target {}", dec(npc))), "{text}");
    assert!(text.contains(&format!("caster {}", dec(player))), "{text}");
    assert!(
        text.contains(&format!("effect {}", (1 << 24) | fx::SCRIPT_EFFECT)),
        "{text}"
    );
    assert!(!text.contains("effect finish"));
    // Its update registration works like any other.
    rt.advance_time(Duration::from_secs_f32(1.5), false, 0.0);
    rt.tick_magic(1.5);
    rt.run_ops(1_000_000);
    assert!(hear(&mut rt, &mut said).contains("effect update"), "{said}");
    assert!(rt.has_magic_effect(npc, mg(fx::SCRIPT_EFFECT)));
    // Five seconds: over.
    rt.advance_time(Duration::from_secs_f32(4.0), false, 0.0);
    rt.tick_magic(4.0);
    rt.run_ops(1_000_000);
    assert!(hear(&mut rt, &mut said).contains("effect finish"), "{said}");
    assert!(!rt.has_magic_effect(npc, mg(fx::SCRIPT_EFFECT)));
    assert_eq!(errors(&log), 0, "{}", log.text());

    // Its object goes a while after: the scripts are detached.
    let attached = rt.attached_handles().len();
    rt.advance_time(Duration::from_secs(60), false, 0.0);
    rt.run_ops(1_000_000);
    assert_eq!(rt.attached_handles().len(), attached - 1);
}

#[test]
fn an_effect_hears_that_its_target_is_in_another_location() {
    // An interior with a location, over the magic world.
    let mut town = tes4(1, 0, &[], None);
    town.extend(group(*b"LCTN", 0, &record(b"LCTN", 0, 0x901, &[])));
    let mut cell = record(b"CELL", 0, 0x902, &sub(b"XLCN", &u32s(0x901)));
    let label = 0x902u32.to_le_bytes();
    cell.extend(group(label, 6, &group(label, 8, &[])));
    let block = group(0i32.to_le_bytes(), 3, &cell);
    town.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &block)));
    let script = vmad(&[("MagicProbe", vec![])]);
    let (mut rt, log) = booted_on(world_of(vec![
        ("Social.esm", common::social::plugin()),
        ("Magic.esp", fx::magic_plugin(Some(&script))),
        ("Town.esp", town),
    ]));
    let (player, npc) = (rt.player(), gid(GUARD));
    apply(&mut rt, fx::SCRIPTED, npc, player);
    rt.run_ops(1_000_000);
    rt.take_messages();
    let inside = GlobalFormId::new(2, 0x902);
    assert!(rt.set_reference_location(npc, [0.0; 3], [0.0; 3], inside));
    rt.run_ops(1_000_000);
    let mut said = String::new();
    assert!(hear(&mut rt, &mut said).contains("effect moved"), "{said}");
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn an_effect_hears_what_its_target_takes_in_hand_and_puts_away() {
    let (mut rt, log) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    apply(&mut rt, fx::SCRIPTED, npc, player);
    rt.run_ops(1_000_000);
    rt.take_messages();
    let hand = sky_runtime::magic::HAND_LEFT;
    let mut said = String::new();
    assert!(rt.equip_spell(npc, hand, Some(mg(fx::SCRIPTED))));
    rt.update(Duration::from_millis(5));
    rt.run_ops(1_000_000);
    assert_eq!(hear(&mut rt, &mut said), "effect equipped\n");
    assert!(rt.equip_spell(npc, hand, None));
    rt.update(Duration::from_millis(5));
    rt.run_ops(1_000_000);
    assert_eq!(
        hear(&mut rt, &mut said),
        "effect equipped\neffect unequipped\n"
    );
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn a_script_can_dispel_its_own_effect() {
    let (mut rt, log) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    apply(&mut rt, fx::SCRIPTED, npc, player);
    rt.run_ops(1_000_000);
    let id = rt.active_effects(npc)[0].id;
    let me = sky_papyrus::ObjRef::new(sky_runtime::effect_handle(id), "MagicProbe");
    call(&mut rt, me, "EndIt", vec![]);
    assert!(rt.active_effects(npc).is_empty());
    rt.run_ops(1_000_000);
    let mut said = String::new();
    assert!(hear(&mut rt, &mut said).contains("effect finish"), "{said}");
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn the_spell_natives_cast_dispel_and_equip() {
    let (mut rt, log) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    let spell = |id: u32| form_value(mg(id), "Spell");
    let actor = |id| obj(id, "Actor");
    let spell_obj = |id: u32| sky_papyrus::ObjRef::new(form_handle(mg(id)), "Spell");

    // Cast on oneself happens at once.
    rt.damage_actor_value(npc, "Health", 80.0);
    let before = health(&rt, npc);
    call(
        &mut rt,
        spell_obj(fx::FAST_HEALING),
        "Cast",
        vec![form_value(npc, "Actor"), Value::None],
    );
    assert!(near(health(&rt, npc), before + 50.0));
    assert!(rt.take_cast_requests().is_empty());
    // Anything else is the game's to send.
    call(
        &mut rt,
        spell_obj(fx::FIREBOLT),
        "Cast",
        vec![form_value(npc, "Actor"), form_value(player, "Actor")],
    );
    rt.reference_loaded(gid(CHEST));
    call(
        &mut rt,
        spell_obj(fx::FIREBOLT),
        "RemoteCast",
        vec![
            form_value(gid(CHEST), "ObjectReference"),
            form_value(npc, "Actor"),
            form_value(player, "Actor"),
        ],
    );
    assert_eq!(
        rt.take_cast_requests(),
        vec![CastRequest {
            item: mg(fx::FIREBOLT),
            source: npc,
            caster: Some(npc),
            target: Some(player),
        },]
    );
    // An object's goes its own way.
    let casts = rt.take_object_magic().casts;
    assert_eq!(
        (casts[0].source, casts[0].blame, casts[0].target),
        (gid(CHEST), Some(npc), Some(player))
    );
    assert!(matches!(
        call(&mut rt, spell_obj(fx::FIREBOLT), "IsHostile", vec![]),
        Value::Bool(true)
    ));
    assert!(matches!(
        call(&mut rt, spell_obj(fx::HEALING), "IsHostile", vec![]),
        Value::Bool(false)
    ));

    // DoCombatSpellApply, HasMagicEffect, DispelSpell.
    call(
        &mut rt,
        actor(player),
        "DoCombatSpellApply",
        vec![spell(fx::WEAKNESS), form_value(npc, "Actor")],
    );
    assert_eq!(rt.actor_value(npc, "FireResist"), Some(-50.0));
    let has = |rt: &mut Runtime, e: u32| {
        let a = actor(npc);
        call(
            rt,
            a,
            "HasMagicEffect",
            vec![form_value(mg(e), "MagicEffect")],
        )
    };
    assert!(matches!(
        has(&mut rt, fx::WEAKNESS_FIRE_EFFECT),
        Value::Bool(true)
    ));
    assert!(matches!(has(&mut rt, fx::FIRE_EFFECT), Value::Bool(false)));
    let a = actor(npc);
    assert!(matches!(
        call(
            &mut rt,
            a,
            "HasMagicEffectWithKeyword",
            vec![form_value(mg(fx::KEYWORD), "Keyword")]
        ),
        Value::Bool(true)
    ));
    let a = actor(npc);
    assert!(matches!(
        call(&mut rt, a, "DispelSpell", vec![spell(fx::WEAKNESS)]),
        Value::Bool(true)
    ));
    assert_eq!(rt.actor_value(npc, "FireResist"), Some(0.0));

    // The player's hands.
    let p = actor(player);
    assert!(matches!(
        call(
            &mut rt,
            p.clone(),
            "AddSpell",
            vec![spell(fx::FLAMES), Value::Bool(false)]
        ),
        Value::Bool(true)
    ));
    call(
        &mut rt,
        p.clone(),
        "EquipSpell",
        vec![spell(fx::FLAMES), Value::Int(1)],
    );
    call(
        &mut rt,
        p.clone(),
        "EquipSpell",
        vec![spell(fx::HEALING), Value::Int(0)],
    );
    assert_eq!(rt.equipped_spell(player, HAND_RIGHT), Some(mg(fx::FLAMES)));
    assert_eq!(rt.equipped_spell(player, HAND_LEFT), Some(mg(fx::HEALING)));
    let r = call(&mut rt, p.clone(), "GetEquippedSpell", vec![Value::Int(1)]);
    assert!(matches!(r, Value::Object(o) if o.handle == form_handle(mg(fx::FLAMES))));
    // Not a spell, not a hand.
    assert!(!rt.equip_spell(player, HAND_RIGHT, Some(mg(fx::KEYWORD))));
    assert!(!rt.equip_spell(player, 7, Some(mg(fx::FLAMES))));
    call(
        &mut rt,
        p.clone(),
        "UnequipSpell",
        vec![spell(fx::HEALING), Value::Int(0)],
    );
    assert_eq!(rt.equipped_spell(player, HAND_LEFT), None);
    // A spell taken away leaves the hand.
    call(&mut rt, p, "RemoveSpell", vec![spell(fx::FLAMES)]);
    assert_eq!(rt.equipped_spell(player, HAND_RIGHT), None);
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn a_power_taken_away_leaves_the_voice_and_is_not_a_shout_while_there() {
    let (mut rt, log) = booted();
    let player = rt.player();
    let p = obj(player, "Actor");
    assert!(rt.add_spell(player, mg(fx::BATTLE_CRY)));
    assert!(rt.equip_voice_power(player, mg(fx::BATTLE_CRY)));
    assert_eq!(rt.voice_power(player), Some(mg(fx::BATTLE_CRY)));
    let r = call(&mut rt, p.clone(), "GetEquippedShout", vec![]);
    assert!(matches!(r, Value::None), "{r:?}");
    let r = call(&mut rt, p.clone(), "GetEquippedSpell", vec![Value::Int(2)]);
    assert!(matches!(r, Value::Object(o) if o.handle == form_handle(mg(fx::BATTLE_CRY))));
    let cry = form_value(mg(fx::BATTLE_CRY), "Spell");
    call(&mut rt, p, "RemoveSpell", vec![cry]);
    assert_eq!(rt.voice_power(player), None);
    assert_eq!(rt.equipped_shout(player), None);
    assert_eq!(errors(&log), 0, "{}", log.text());
}

// ------------------------------------------------------------------- save

#[test]
fn effects_hands_and_charges_survive_a_snapshot() {
    let (mut rt, log) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    apply(&mut rt, fx::WEAKNESS, npc, player);
    apply(&mut rt, fx::BURNING, npc, player);
    apply(&mut rt, fx::SCRIPTED, npc, player);
    apply(&mut rt, fx::OAKFLESH, player, player);
    rt.add_spell(npc, mg(fx::FROST_ABILITY));
    rt.add_spell(player, mg(fx::FLAMES));
    rt.equip_spell(player, HAND_RIGHT, Some(mg(fx::FLAMES)));
    rt.add_item(player, mg(0x999), 1);
    rt.use_charge(player, mg(0x999), 100.0, 30.0);
    rt.poison_weapon(player, mg(fx::PARALYSIS_POISON));
    rt.tick_magic(1.0);
    rt.run_ops(1_000_000);
    let snap = rt.snapshot();
    assert_eq!(snap.magic.effects.len(), 2);

    let fresh = || {
        let mut src = MemorySource::default();
        for s in library().iter().chain(game_scripts().iter()) {
            src.insert(s.name(), s.build());
        }
        let p = probe();
        src.insert(p.name(), p.build());
        Runtime::new(magic_world(), src, log.clone())
    };
    let mut copy = fresh();
    copy.restore(&snap);
    assert_eq!(copy.active_effects(npc), rt.active_effects(npc));
    assert_eq!(copy.active_effects(player), rt.active_effects(player));
    assert_eq!(copy.actor_value(npc, "FireResist"), Some(-50.0));
    assert_eq!(copy.actor_value(npc, "FrostResist"), Some(50.0));
    assert_eq!(copy.actor_value(player, "DamageResist"), Some(40.0));
    assert_eq!(
        copy.equipped_spell(player, HAND_RIGHT),
        Some(mg(fx::FLAMES))
    );
    assert_eq!(copy.weapon_charge(player, mg(0x999), 100.0), 70.0);
    assert_eq!(copy.take_poison(player), Some(mg(fx::PARALYSIS_POISON)));
    copy.poison_weapon(player, mg(fx::PARALYSIS_POISON));
    assert_eq!(copy.snapshot().magic, snap.magic);
    // The burning goes on where it was, and the script still ends.
    let before = health(&copy, npc);
    copy.tick_magic(1.0);
    // (5 a second, half as much again with the weakness.)
    assert!(near(health(&copy, npc), before - 7.5));
    copy.tick_magic(10.0);
    copy.run_ops(1_000_000);
    let mut said = String::new();
    assert!(
        hear(&mut copy, &mut said).contains("effect finish"),
        "{said}"
    );
    // New effects get new ids.
    let ids: Vec<u32> = snap
        .magic
        .effects
        .iter()
        .flat_map(|(_, l)| l.iter().map(|e| e.id))
        .collect();
    apply(&mut copy, fx::PARALYZE, npc, player);
    let new = copy.active_effects(npc).last().unwrap().id;
    assert!(ids.iter().all(|&i| i < new), "{ids:?} {new}");
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn a_hostile_snapshot_is_put_right() {
    let (mut rt, log) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    apply(&mut rt, fx::WEAKNESS, npc, player);
    for weapon in 1..=3 {
        rt.add_item(player, mg(weapon), 1);
    }
    let snap = rt.snapshot();
    let good = snap.magic.effects[0].1[0].clone();
    let with = |f: &dyn Fn(&mut ActiveEffect)| {
        let mut e = good.clone();
        f(&mut e);
        e
    };
    let mut bad = snap.clone();
    let mut list = vec![
        good.clone(),
        // The same id again.
        good.clone(),
        with(&|e| {
            e.id = 50;
            e.magnitude = f32::NAN;
        }),
        with(&|e| {
            e.id = 51;
            e.duration = Some(f32::INFINITY);
        }),
        with(&|e| {
            e.id = 52;
            e.elapsed = -1.0;
        }),
        with(&|e| e.id = 0),
        // Not a magic effect.
        with(&|e| {
            e.id = 53;
            e.effect = mg(fx::FLAMES);
        }),
    ];
    // Far too many.
    for i in 0..MAX_EFFECTS as u32 * 2 {
        list.push(with(&|e| {
            e.id = 1000 + i;
            e.index = 1 + i as u16;
            e.magnitude = 0.0;
        }));
    }
    bad.magic.effects = vec![
        (npc, list),
        // The same actor twice, and something that is not an actor.
        (npc, vec![with(&|e| e.id = 60)]),
        (gid(CHEST), vec![with(&|e| e.id = 61)]),
    ];
    bad.magic.next_id = 0;
    bad.magic.hands = vec![
        (player, [Some(mg(fx::KEYWORD)), Some(mg(fx::FLAMES))]),
        (npc, [Some(mg(fx::FIRE_ENCHANTMENT)), None]),
    ];
    bad.magic.charges = vec![
        (player, mg(1), f32::NAN),
        (player, mg(2), -5.0),
        (player, mg(3), 7.0),
    ];
    bad.magic.poisons = vec![(player, mg(fx::HEALTH_POTION))];
    let mut src = MemorySource::default();
    for s in library().iter().chain(game_scripts().iter()) {
        src.insert(s.name(), s.build());
    }
    let mut copy = Runtime::new(magic_world(), src, log.clone());
    copy.restore(&bad);
    let kept = copy.active_effects(npc);
    assert_eq!(kept.len(), MAX_EFFECTS.min(kept.len()));
    assert!(kept.len() <= MAX_EFFECTS);
    assert_eq!(kept.iter().filter(|e| e.id == good.id).count(), 1);
    assert!(kept.iter().all(|e| e.magnitude.is_finite() && e.id != 0));
    assert!(kept.iter().all(|e| ![50, 51, 52, 53, 60].contains(&e.id)));
    assert!(copy.active_effects(gid(CHEST)).is_empty());
    // The one good weakness, once.
    assert_eq!(copy.actor_value(npc, "FireResist"), Some(-50.0));
    assert_eq!(copy.equipped_spell(player, HAND_LEFT), None);
    assert_eq!(
        copy.equipped_spell(player, HAND_RIGHT),
        Some(mg(fx::FLAMES))
    );
    assert_eq!(copy.equipped_spell(npc, HAND_LEFT), None);
    assert_eq!(copy.weapon_charge(player, mg(1), 10.0), 10.0);
    assert_eq!(copy.weapon_charge(player, mg(2), 10.0), 10.0);
    assert_eq!(copy.weapon_charge(player, mg(3), 10.0), 3.0);
    assert_eq!(copy.take_poison(player), None);
    // Ids go on past the largest one read.
    apply(&mut copy, fx::PARALYZE, npc, player);
    let top = kept.iter().map(|e| e.id).max().unwrap();
    assert!(copy.active_effects(npc).iter().any(|e| e.id > top) || kept.len() == MAX_EFFECTS);
}

// ------------------------------------------------- conditions, abilities

#[test]
fn conditions_are_checked_again_as_time_passes() {
    let (mut rt, _) = booted();
    let npc = gid(GUARD);
    rt.set_actor_value(npc, "Health", 100.0);
    assert_eq!(apply(&mut rt, fx::STEADFAST, npc, npc).effects, 1);
    assert_eq!(rt.actor_value(npc, "DamageResist"), Some(30.0));
    rt.tick_magic(2.5);
    assert_eq!(rt.actor_value(npc, "DamageResist"), Some(30.0));
    // Under 50 health its condition fails: within the interval it ends.
    rt.damage_actor_value(npc, "Health", 60.0);
    rt.tick_magic(0.01);
    rt.tick_magic(sky_runtime::magic::CONDITION_RECHECK);
    assert_eq!(rt.actor_value(npc, "DamageResist"), Some(0.0));
    assert!(rt.active_effects(npc).is_empty());
    // And it is kept off when cast then.
    assert_eq!(apply(&mut rt, fx::STEADFAST, npc, npc).kept_off, 1);

    // An ability's effect comes and goes with its condition.
    assert!(rt.add_spell(npc, mg(fx::LAST_STAND)));
    rt.tick_magic(1.01);
    assert_eq!(rt.actor_value(npc, "FrostResist"), Some(0.0), "40 health");
    rt.damage_actor_value(npc, "Health", 10.0);
    rt.tick_magic(1.01);
    assert_eq!(rt.actor_value(npc, "FrostResist"), Some(25.0));
    let id = rt.active_effects(npc)[0].id;
    rt.tick_magic(3.5);
    assert_eq!(rt.active_effects(npc)[0].id, id, "the same effect goes on");
    rt.restore_actor_value(npc, "Health", 50.0);
    rt.tick_magic(1.01);
    assert_eq!(rt.actor_value(npc, "FrostResist"), Some(0.0));
}

#[test]
fn abilities_show_to_scripts_at_once_and_come_back_with_a_resurrection() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    assert!(rt.add_spell(npc, mg(fx::FROST_ABILITY)));
    let has = |rt: &mut Runtime| {
        matches!(
            call(
                rt,
                obj(npc, "Actor"),
                "HasMagicEffect",
                vec![form_value(mg(fx::RESIST_FROST_EFFECT), "MagicEffect")],
            ),
            Value::Bool(true)
        )
    };
    assert!(has(&mut rt));
    // Dead, its effects are gone.
    call(
        &mut rt,
        obj(npc, "Actor"),
        "Kill",
        vec![form_value(player, "Actor")],
    );
    rt.tick_magic(0.1);
    assert!(rt.active_effects(npc).is_empty());
    assert_eq!(rt.actor_value(npc, "FrostResist"), Some(0.0));
    rt.tick_magic(5.0);
    assert!(rt.active_effects(npc).is_empty(), "the dead get none back");
    // Alive again, it resists frost again.
    call(&mut rt, obj(npc, "Actor"), "Resurrect", vec![]);
    assert_eq!(rt.actor_value(npc, "FrostResist"), Some(50.0));
    assert!(has(&mut rt));
}

#[test]
fn a_reset_ends_an_actors_effects_for_their_scripts_and_keeps_its_abilities() {
    let (mut rt, log) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    assert!(rt.add_spell(npc, mg(fx::FROST_ABILITY)));
    rt.take_messages();
    let attached = rt.attached_handles().len();
    apply(&mut rt, fx::SCRIPTED, npc, player);
    rt.run_ops(1_000_000);
    assert_eq!(rt.actor_value(npc, "FrostResist"), Some(50.0));
    assert_eq!(rt.attached_handles().len(), attached + 1);
    let reset = |rt: &mut Runtime| {
        call(rt, obj(npc, "Actor"), "Reset", vec![Value::None]);
        rt.run_ops(1_000_000);
    };
    reset(&mut rt);
    let mut said = String::new();
    assert!(hear(&mut rt, &mut said).contains("effect finish"), "{said}");
    assert!(!rt.has_magic_effect(npc, mg(fx::SCRIPT_EFFECT)));
    assert_eq!(rt.actor_value(npc, "FrostResist"), Some(50.0));
    // Its update, due after a second, does not come, and its object goes.
    for _ in 0..60 {
        rt.advance_time(Duration::from_secs(1), false, 0.0);
        rt.tick_magic(1.0);
        rt.run_ops(1_000_000);
    }
    let text = hear(&mut rt, &mut said);
    assert!(!text.contains("effect update"), "{text}");
    assert_eq!(rt.attached_handles().len(), attached);
    // One brought back from the dead has its abilities too.
    assert!(rt.kill(npc, Some(player)));
    rt.tick_magic(0.1);
    assert_eq!(rt.actor_value(npc, "FrostResist"), Some(0.0));
    reset(&mut rt);
    assert_eq!(rt.actor_value(npc, "FrostResist"), Some(50.0));
    assert_eq!(errors(&log), 0, "{}", log.text());
}

/// An actor that levels anew with its cell has its effects ended too.
#[test]
fn a_cell_reset_ends_an_actors_effects_for_their_scripts() {
    let (mut rt, log) = booted_on(magic_world());
    let (player, npc) = (rt.player(), gid(GUARD));
    let w = rt.world();
    let cell = gid(0x900);
    rt.cell_shown(cell);
    rt.take_messages();
    let attached = rt.attached_handles().len();
    apply(&mut rt, fx::SCRIPTED, npc, player);
    rt.run_ops(1_000_000);
    assert_eq!(rt.attached_handles().len(), attached + 1);
    w.keep_level(npc);
    rt.cell_hidden(cell, &[npc]);
    rt.advance_time(Duration::from_millis(16), false, 1000.0);
    w.cell_assembled(cell);
    rt.follow_cell_resets();
    rt.run_ops(1_000_000);
    let mut said = String::new();
    assert!(hear(&mut rt, &mut said).contains("effect finish"), "{said}");
    assert!(!rt.has_magic_effect(npc, mg(fx::SCRIPT_EFFECT)));
    // Its update does not come, and its object goes.
    for _ in 0..60 {
        rt.advance_time(Duration::from_secs(1), false, 0.0);
        rt.tick_magic(1.0);
        rt.run_ops(1_000_000);
    }
    let text = hear(&mut rt, &mut said);
    assert!(!text.contains("effect update"), "{text}");
    assert_eq!(rt.attached_handles().len(), attached);
    assert_eq!(errors(&log), 0, "{}", log.text());
}

// --------------------------------------------------- saves and updates

/// A save made in the frame a scripted effect starts or ends has its
/// event: the copy's script starts, updates and finishes like the
/// original's.
#[test]
fn a_snapshot_in_the_frame_an_effect_starts_or_ends_keeps_its_events() {
    let (mut rt, log) = booted();
    let (mut copy, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    rt.take_messages();
    copy.take_messages();
    apply(&mut rt, fx::SCRIPTED, npc, player);
    // Before any script ran.
    let snap = rt.snapshot();
    copy.restore(&snap);
    let mut said = (String::new(), String::new());
    for x in [&mut rt, &mut copy] {
        x.run_ops(1_000_000);
    }
    assert!(
        hear(&mut rt, &mut said.0).contains("start on"),
        "{}",
        said.0
    );
    assert!(
        hear(&mut copy, &mut said.1).contains("start on"),
        "{}",
        said.1
    );
    for x in [&mut rt, &mut copy] {
        x.advance_time(Duration::from_secs_f32(1.5), false, 0.0);
        x.tick_magic(1.5);
        x.run_ops(1_000_000);
    }
    assert!(hear(&mut copy, &mut said.1).contains("effect update"));
    // It ends, and the save comes before the scripts hear of it.
    rt.advance_time(Duration::from_secs_f32(4.0), false, 0.0);
    rt.tick_magic(4.0);
    let snap = rt.snapshot();
    let (mut copy, _) = booted();
    copy.take_messages();
    copy.restore(&snap);
    let mut said = String::new();
    copy.run_ops(1_000_000);
    assert!(
        hear(&mut copy, &mut said).contains("effect finish"),
        "{said}"
    );
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn an_effect_that_ended_gets_no_more_updates() {
    let (mut rt, log) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    rt.take_messages();
    apply(&mut rt, fx::SCRIPTED, npc, player);
    rt.run_ops(1_000_000);
    let id = rt.active_effects(npc)[0].id;
    let me = sky_papyrus::ObjRef::new(sky_runtime::effect_handle(id), "MagicProbe");
    // Dispelled before its update (due after a second) comes.
    call(&mut rt, me.clone(), "EndIt", vec![]);
    rt.run_ops(1_000_000);
    let mut said = String::new();
    assert!(hear(&mut rt, &mut said).contains("effect finish"), "{said}");
    // Asking again after the end registers nothing.
    let id = rt
        .vm_mut()
        .call_method(me, "RegisterForSingleUpdate", vec![Value::Float(0.5)]);
    rt.run_ops(1_000_000);
    rt.vm_mut().take_result(id);
    for _ in 0..5 {
        rt.advance_time(Duration::from_secs(1), false, 0.0);
        rt.tick_magic(1.0);
        rt.run_ops(1_000_000);
    }
    let text = hear(&mut rt, &mut said);
    assert!(!text.contains("effect update"), "{text}");
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn an_effects_animation_event_registrations_end_with_it() {
    let (mut rt, log) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    rt.set_animation_graph(
        npc,
        Some(Arc::new(sky_runtime::AnimationGraph::new(["FootLeft"]))),
    );
    let foot = || vec![form_value(gid(GUARD), "Actor"), Value::from("FootLeft")];
    // Cast after cast: each effect registers on its target and ends; none
    // of them leaves a registration behind.
    for _ in 0..3 {
        apply(&mut rt, fx::SCRIPTED, npc, player);
        rt.run_ops(1_000_000);
        let id = rt.active_effects(npc)[0].id;
        let me = sky_papyrus::ObjRef::new(sky_runtime::effect_handle(id), "MagicProbe");
        assert!(matches!(
            call(&mut rt, me.clone(), "RegisterForAnimationEvent", foot()),
            Value::Bool(true)
        ));
        assert!(rt.wants_animation_events(npc));
        call(&mut rt, me.clone(), "EndIt", vec![]);
        rt.run_ops(1_000_000);
        assert!(!rt.wants_animation_events(npc), "the registration ended");
        // An effect that ended registers nothing.
        assert!(matches!(
            call(&mut rt, me, "RegisterForAnimationEvent", foot()),
            Value::Bool(false)
        ));
        assert!(!rt.wants_animation_events(npc));
    }
    assert_eq!(errors(&log), 0, "{}", log.text());
}

// ------------------------------------------------------------------ wards

/// The player keeps its lesser ward up for `seconds`, a frame of `dt` at
/// a time.
fn hold_ward(rt: &mut Runtime, seconds: f32, dt: f32) {
    let p = rt.player();
    let mut t = 0.0;
    while t < seconds - 1e-4 {
        stream(rt, fx::LESSER_WARD, p, p, dt);
        rt.tick_magic(dt);
        t += dt;
    }
}

fn ward_power(rt: &Runtime) -> f32 {
    rt.actor_value(rt.player(), "WardPower").unwrap_or(0.0)
}

#[test]
fn wards_and_summons_teach_their_school_and_shouts_nothing() {
    let (mut rt, _) = booted();
    let me = rt.player();
    let npc = gid(GUARD);
    // A ward held with nothing hitting it teaches nothing.
    hold_ward(&mut rt, 1.0, 0.1);
    assert_eq!(rt.skill_xp("restoration"), 0.0);
    // A firebolt on it: Restoration learns from the damage it took.
    apply(&mut rt, fx::FIREBOLT, me, npc);
    assert!(rt.skill_xp("restoration") > 0.0);
    // Scrolls and staffs teach nothing, though their effect would.
    for free in [fx::FIREBALL_SCROLL, fx::STAFF_ENCHANTMENT] {
        assert!(apply(&mut rt, free, npc, me).effects > 0);
        assert_eq!(rt.skill_xp("destruction"), 0.0);
    }
    // The same effect in a spell does.
    apply(&mut rt, fx::FIREBOLT, npc, me);
    assert!(rt.skill_xp("destruction") > 0.0);
    // A summon: Conjuration learns its cost.
    assert_eq!(rt.skill_xp("conjuration"), 0.0);
    apply(&mut rt, fx::CONJURE_ATRONACH, me, me);
    assert!(rt.skill_xp("conjuration") > 0.0);
    // A shout's spell (a voice spell) teaches no skill.
    let before: Vec<f32> = sky_runtime::progression::SKILLS
        .iter()
        .map(|k| rt.skill_xp(k.av))
        .collect();
    assert!(apply(&mut rt, fx::PUSH_1, npc, me).effects > 0);
    let after: Vec<f32> = sky_runtime::progression::SKILLS
        .iter()
        .map(|k| rt.skill_xp(k.av))
        .collect();
    assert_eq!(before, after);
}

#[test]
fn a_ward_builds_up_to_its_strength_in_a_second() {
    let (mut rt, _) = booted();
    hold_ward(&mut rt, 0.5, 0.1);
    assert!(
        near(ward_power(&rt), fx::WARD_STRENGTH / 2.0),
        "{}",
        ward_power(&rt)
    );
    hold_ward(&mut rt, 1.0, 0.1);
    assert!(
        near(ward_power(&rt), fx::WARD_STRENGTH),
        "{}",
        ward_power(&rt)
    );
    // Let go: it fades with the stream, and what it built goes with it.
    rt.tick_magic(1.0);
    assert_eq!(ward_power(&rt), 0.0);
    assert_eq!(rt.wards_building(), 0);
}

#[test]
fn a_ward_takes_a_spells_damage_until_it_breaks() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    hold_ward(&mut rt, 1.0, 0.1);
    let before = health(&rt, player);
    // A firebolt of 25: all of it on the ward.
    apply(&mut rt, fx::FIREBOLT, player, npc);
    assert!(near(health(&rt, player), before), "{}", health(&rt, player));
    assert!(near(ward_power(&rt), fx::WARD_STRENGTH - 25.0));
    // Held on, the ward does not build again what it took.
    hold_ward(&mut rt, 0.5, 0.1);
    assert!(near(ward_power(&rt), 15.0), "{}", ward_power(&rt));
    rt.take_magic_events();
    // A second one: 15 on the ward, it breaks, 10 get through.
    apply(&mut rt, fx::FIREBOLT, player, npc);
    assert!(
        near(health(&rt, player), before - 10.0),
        "{}",
        health(&rt, player)
    );
    assert_eq!(ward_power(&rt), 0.0);
    let events = rt.take_magic_events();
    assert!(
        events.contains(&sky_runtime::magic::MagicEvent::WardBroken { target: player }),
        "{events:?}"
    );
    assert!(
        rt.active_effects(player)
            .iter()
            .all(|e| e.effect != mg(fx::WARD_EFFECT))
    );
}

/// Puts `id` at `position`, facing `degrees` clockwise from north.
fn stand(rt: &mut Runtime, id: GlobalFormId, position: [f32; 3], degrees: f32) {
    assert!(rt.set_reference_placement(id, position, [0.0, 0.0, degrees.to_radians()]));
}

#[test]
fn a_ward_stops_only_what_comes_from_the_front() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    // The player faces east (90 degrees); the caster stands round it.
    stand(&mut rt, player, [0.0, 0.0, 0.0], 90.0);
    for (off, warded) in [
        (0.0, true),
        (40.0, true),
        (-40.0, true),
        (50.0, false),
        (180.0, false),
    ] {
        let (sin, cos) = (90.0f32 + off).to_radians().sin_cos();
        stand(&mut rt, npc, [sin * 300.0, cos * 300.0, 0.0], 0.0);
        hold_ward(&mut rt, 1.0, 0.1);
        let before = health(&rt, player);
        apply(&mut rt, fx::FIREBOLT, player, npc);
        assert_eq!(health(&rt, player) == before, warded, "{off} degrees");
        // A ward taken from the front loses; one gone round keeps all.
        assert_eq!(ward_power(&rt) < fx::WARD_STRENGTH, warded, "{off} degrees");
        rt.tick_magic(1.0);
        rt.set_actor_value(player, "Health", 100.0);
    }
    // No direction to go by (no number for one): the ward takes it.
    stand(&mut rt, npc, [f32::NAN, 0.0, 0.0], 0.0);
    hold_ward(&mut rt, 1.0, 0.1);
    let before = health(&rt, player);
    apply(&mut rt, fx::FIREBOLT, player, npc);
    assert_eq!(health(&rt, player), before);
}

#[test]
fn a_ward_does_not_stop_a_poison_or_a_weapons_enchantment() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    hold_ward(&mut rt, 1.0, 0.1);
    let before = health(&rt, player);
    let fire = rt
        .magic_item(mg(fx::FIRE_ENCHANTMENT))
        .expect("enchantment");
    rt.apply_magic(Cast {
        item: &fire,
        target: player,
        caster: Some(npc),
        seconds: None,
        splash: false,
    });
    assert!(health(&rt, player) < before);
    assert!(near(ward_power(&rt), fx::WARD_STRENGTH));
}

// ------------------------------------------------- ghosts, invulnerable

use sky_runtime::actor_values::{Hit, HitOutcome};

fn native(rt: &mut Runtime, id: GlobalFormId, class: &str, name: &str, on: bool) {
    rt.vm_mut()
        .call_method(obj(id, class), name, vec![Value::Bool(on)]);
    rt.run_ops(10_000);
}

fn blow(rt: &mut Runtime, target: GlobalFormId, damage: f32) -> HitOutcome {
    let attacker = Some(rt.player());
    rt.hit(Hit {
        target,
        attacker,
        source: None,
        damage,
        power: false,
        blocked: false,
    })
}

#[test]
fn a_ghost_takes_nothing_from_others_and_is_one_after_a_load() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    let full = f32::from(GUARD_HEALTH);
    apply(&mut rt, fx::BURNING, npc, player);
    native(&mut rt, npc, "Actor", "SetGhost", true);
    assert!(rt.is_ghost(npc) && !rt.is_invulnerable(npc));
    // What was on it deals nothing, and nothing new lands.
    rt.tick_magic(1.0);
    assert_eq!(blow(&mut rt, npc, 1e30), HitOutcome::Ignored);
    rt.damage_actor_value(npc, "Health", 1e30);
    let a = apply(&mut rt, fx::FIREBOLT, npc, player);
    assert_eq!((a.effects, a.damage), (0, 0.0));
    apply(&mut rt, fx::PARALYZE, npc, player);
    assert!(!rt.magic_flags(npc).paralyzed);
    assert_eq!(health(&rt, npc), full);
    // Help still lands, and so does its own magic.
    assert!(apply(&mut rt, fx::FAST_HEALING, npc, player).effects > 0);
    assert!(apply(&mut rt, fx::BURNING, npc, npc).effects > 0);
    rt.dispel_spell(npc, mg(fx::BURNING));

    let (mut copy, _) = booted();
    copy.restore(&rt.snapshot());
    assert!(copy.is_ghost(npc));
    native(&mut copy, npc, "Actor", "SetGhost", false);
    assert!(!copy.is_ghost(npc));
    blow(&mut copy, npc, 10.0);
    assert!(near(health(&copy, npc), full - 10.0));
}

#[test]
fn one_a_script_takes_off_the_stealth_meter_stays_off_after_a_load() {
    let (mut rt, _) = booted();
    let npc = gid(GUARD);
    assert!(!rt.is_not_shown_on_stealth_meter(npc));
    native(&mut rt, npc, "Actor", "SetNotShowOnStealthMeter", true);
    assert!(rt.is_not_shown_on_stealth_meter(npc));
    let (mut copy, _) = booted();
    copy.restore(&rt.snapshot());
    assert!(copy.is_not_shown_on_stealth_meter(npc));
    native(&mut copy, npc, "Actor", "SetNotShowOnStealthMeter", false);
    assert!(!copy.is_not_shown_on_stealth_meter(npc));
}

#[test]
fn an_invulnerable_base_is_struck_and_not_hurt() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    let full = f32::from(GUARD_HEALTH);
    let base = rt.base_of(npc).expect("a base");
    native(&mut rt, base, "ActorBase", "SetInvulnerable", true);
    assert!(rt.is_invulnerable(npc) && !rt.is_ghost(npc));
    // Struck: the fight goes on as after a hit that took nothing.
    assert_eq!(blow(&mut rt, npc, 1e30), HitOutcome::Damaged(full));
    assert_eq!(apply(&mut rt, fx::FIREBOLT, npc, player).damage, 0.0);
    rt.damage_actor_value(npc, "Health", f32::INFINITY);
    assert_eq!(health(&rt, npc), full);

    let (mut copy, _) = booted();
    copy.restore(&rt.snapshot());
    assert!(copy.is_invulnerable(npc));
    native(&mut copy, base, "ActorBase", "SetInvulnerable", false);
    blow(&mut copy, npc, 10.0);
    assert!(near(health(&copy, npc), full - 10.0));
}

#[test]
fn flight_a_script_forbade_stays_forbidden_after_a_load() {
    let (mut rt, _) = booted();
    let npc = gid(GUARD);
    let allowed = |rt: &mut Runtime| {
        let id = rt
            .vm_mut()
            .call_method(obj(npc, "Actor"), "IsAllowedToFly", vec![]);
        rt.run_ops(10_000);
        rt.vm_mut().take_result(id).expect("finished").truthy()
    };
    assert!(allowed(&mut rt));
    let vm = rt.vm_mut();
    let here = vm.call_method(obj(npc, "Actor"), "CanFlyHere", vec![]);
    rt.run_ops(10_000);
    let here = rt.vm_mut().take_result(here).expect("finished");
    assert!(!here.truthy(), "in an interior");
    native(&mut rt, npc, "Actor", "SetAllowFlying", false);
    let (mut copy, _) = booted();
    copy.restore(&rt.snapshot());
    assert!(!allowed(&mut copy));
}

#[test]
fn a_spell_cast_by_an_object_leaves_along_it_until_it_is_interrupted() {
    let (mut rt, log) = booted();
    let player = rt.player();
    let object = gid(STATIC_REF);
    let spell_obj = |id: u32| sky_papyrus::ObjRef::new(form_handle(mg(id)), "Spell");
    let cast = |rt: &mut Runtime, target: Value| {
        let source = form_value(object, "ObjectReference");
        call(rt, spell_obj(fx::FLAMES), "Cast", vec![source, target]);
    };
    let interrupt = |rt: &mut Runtime| {
        let it = sky_papyrus::ObjRef::new(form_handle(object), "ObjectReference");
        call(rt, it, "InterruptCast", vec![]);
    };
    // Not loaded: it casts nothing.
    cast(&mut rt, Value::None);
    assert!(rt.take_object_magic().casts.is_empty());

    rt.reference_loaded(object);
    cast(&mut rt, Value::None);
    let asked = rt.take_object_magic();
    assert_eq!(asked.casts.len(), 1, "{}", log.text());
    let c = &asked.casts[0];
    assert_eq!(
        (c.source, c.item, c.blame, c.target),
        (object, mg(fx::FLAMES), None, None)
    );
    let length = c.forward.iter().map(|v| v * v).sum::<f32>();
    assert!(near(length, 1.0), "{c:?}");
    assert!(rt.take_cast_requests().is_empty(), "not an actor's cast");

    // At a target that is not there, nothing.
    rt.set_disabled(gid(PLAIN_DOOR), true);
    cast(&mut rt, form_value(gid(PLAIN_DOOR), "ObjectReference"));
    assert!(rt.take_object_magic().casts.is_empty());

    // `RemoteCast` blames its actor.
    let source = form_value(object, "ObjectReference");
    let args = vec![source, form_value(player, "Actor"), Value::None];
    call(&mut rt, spell_obj(fx::FLAMES), "RemoteCast", args);
    assert_eq!(rt.take_object_magic().casts[0].blame, Some(player));

    // An interrupt takes back the cast not yet sent, and tells the game.
    cast(&mut rt, Value::None);
    interrupt(&mut rt);
    let asked = rt.take_object_magic();
    assert!(asked.casts.is_empty());
    assert_eq!(asked.interrupts, [object]);
    // A cast after it goes.
    interrupt(&mut rt);
    cast(&mut rt, Value::None);
    let asked = rt.take_object_magic();
    assert_eq!((asked.interrupts.len(), asked.casts.len()), (1, 1));

    // Neither grows without end, and a loaded save has none waiting.
    for _ in 0..200 {
        cast(&mut rt, Value::None);
    }
    let snap = rt.snapshot();
    rt.restore(&snap);
    assert_eq!(rt.take_object_magic(), Default::default());
}
