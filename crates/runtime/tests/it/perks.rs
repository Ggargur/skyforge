//! Perks and crime in the runtime: entry points with their condition
//! tabs, ability perks, the natives, bounties and their witnesses, and
//! the save. Synthetic records ([`sky_world::perk_fixture`]) over the
//! social plugin.
use crate::common;

use std::sync::Arc;

use common::social::*;
use common::*;

use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, Value};
use sky_runtime::crime::{Bounty, CrimeEvent, CrimeKind};
use sky_runtime::{Runtime, form_handle};
use sky_world::World;
use sky_world::magic_fixture as mx;
use sky_world::perk_fixture as px;

/// A form of the perk plugin (the second one loaded).
fn pk(local: u32) -> GlobalFormId {
    GlobalFormId::new(1, local)
}

fn perk_world() -> Arc<World<'static>> {
    world_of(vec![
        ("Social.esm", common::social::plugin()),
        ("Perks.esp", px::perk_plugin()),
    ])
}

fn booted() -> (Runtime, MemoryLog) {
    let (mut rt, log) = runtime_over(perk_world());
    rt.start_new_game().expect("startup");
    (rt, log)
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

fn obj(id: GlobalFormId, class: &str) -> sky_papyrus::ObjRef {
    sky_papyrus::ObjRef::new(form_handle(id), class)
}

fn form_value(id: GlobalFormId, class: &str) -> Value {
    Value::Object(obj(id, class))
}

fn truthy(v: Value) -> bool {
    v.truthy()
}

fn errors(log: &MemoryLog) -> usize {
    log.text().matches("error").count()
}

// ------------------------------------------------------------------ perks

#[test]
fn perks_are_read_and_found_by_name() {
    let (rt, _) = booted();
    assert_eq!(rt.find_perk("armsman00"), Some(pk(px::ARMSMAN)));
    assert_eq!(rt.find_perk("NoSuchPerk"), None);
    let p = rt.perk(pk(px::ARMSMAN)).expect("perk");
    assert_eq!(p.edid, "Armsman00");
    assert!(p.playable);
    assert_eq!(p.effects.len(), 1);
    assert!(rt.perk(pk(px::SWORD)).is_none(), "a weapon is not a perk");
}

#[test]
fn an_entry_point_applies_when_its_tabs_pass() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    let hit = |rt: &Runtime, who, weapon: u32| {
        rt.perk_value(
            who,
            px::EP_MOD_ATTACK_DAMAGE,
            10.0,
            [Some(pk(weapon)), Some(npc)],
        )
    };
    // No perk, no change.
    assert!(near(hit(&rt, player, px::SWORD), 10.0));
    assert!(rt.add_perk(player, pk(px::ARMSMAN)));
    assert!(!rt.add_perk(player, pk(px::ARMSMAN)), "had once");
    assert!(!rt.add_perk(player, pk(px::SWORD)), "not a perk");
    assert!(rt.has_perk(player, pk(px::ARMSMAN)));
    // Swords and daggers, not bows; and only its owner's blows.
    assert!(near(hit(&rt, player, px::SWORD), 12.0));
    assert!(near(hit(&rt, player, px::DAGGER), 12.0));
    assert!(near(hit(&rt, player, px::BOW), 10.0));
    assert!(near(hit(&rt, npc, px::SWORD), 10.0));
    // Without a weapon the weapon's tab cannot pass.
    assert!(near(
        rt.perk_value(player, px::EP_MOD_ATTACK_DAMAGE, 10.0, [None, Some(npc)]),
        10.0
    ));
    // The next rank replaces the first (its HasPerk condition).
    rt.add_perk(player, pk(px::ARMSMAN2));
    assert!(near(hit(&rt, player, px::SWORD), 14.0));
    rt.remove_perk(player, pk(px::ARMSMAN2));
    assert!(near(hit(&rt, player, px::SWORD), 12.0));
    // Overdraw is the bow's.
    rt.add_perk(player, pk(px::OVERDRAW));
    assert!(near(hit(&rt, player, px::BOW), 12.0));
    assert!(near(hit(&rt, player, px::SWORD), 12.0));
}

#[test]
fn entry_points_run_in_priority_order_with_their_functions() {
    let (mut rt, _) = booted();
    let npc = gid(GUARD);
    rt.add_perk(npc, pk(px::ODD));
    // Set to 3 (priority 1), then add 1 (priority 2).
    assert!(near(
        rt.perk_value(npc, px::EP_MOD_ATTACK_DAMAGE, 10.0, [None, None]),
        4.0
    ));
    // Add: the sneak skill against detection.
    rt.add_perk(npc, pk(px::STEALTH));
    assert!(near(
        rt.perk_value(npc, px::EP_MOD_DETECTION_SNEAK_SKILL, 15.0, [None, None]),
        35.0
    ));
}

#[test]
fn armor_block_and_sneak_perks() {
    let (mut rt, _) = booted();
    let player = rt.player();
    for p in [
        px::JUGGERNAUT,
        px::SHIELD_WALL,
        px::BACKSTAB,
        px::DEADLY_AIM,
        px::ASSASSINS_BLADE,
    ] {
        assert!(rt.add_perk(player, pk(p)));
    }
    let armor = |rt: &Runtime, piece: u32| {
        rt.perk_value(
            player,
            px::EP_MOD_ARMOR_RATING,
            40.0,
            [Some(pk(piece)), None],
        )
    };
    assert!(near(armor(&rt, px::HEAVY_CUIRASS), 48.0));
    assert!(near(armor(&rt, px::LIGHT_CUIRASS), 40.0));
    assert!(near(
        rt.perk_value(player, px::EP_MOD_PERCENT_BLOCKED, 0.5, [None, None]),
        0.55
    ));
    let sneak = |rt: &Runtime, weapon: u32, base: f32| {
        rt.perk_value(
            player,
            px::EP_MOD_SNEAK_ATTACK_MULT,
            base,
            [Some(pk(weapon)), Some(gid(GUARD))],
        )
    };
    // One-handed x3 doubles to x6; daggers reach x15; bows x2 become x3.
    assert!(near(sneak(&rt, px::SWORD, 3.0), 6.0));
    assert!(near(sneak(&rt, px::DAGGER, 3.0), 15.0));
    assert!(near(sneak(&rt, px::BOW, 2.0), 3.0));
}

#[test]
fn the_novice_perk_halves_its_spells_cost() {
    let (mut rt, _) = booted();
    let player = rt.player();
    let novice = rt.magic_item(pk(px::NOVICE_FLAMES)).expect("spell");
    let flames = rt.magic_item(pk(mx::FLAMES)).expect("spell");
    assert_eq!(novice.casting_perk, Some(pk(px::NOVICE)));
    let (a, b) = (
        rt.spell_cost(player, &novice),
        rt.spell_cost(player, &flames),
    );
    assert!(a > 0.0 && b > 0.0);
    rt.add_perk(player, pk(px::NOVICE));
    assert!(near(rt.spell_cost(player, &novice), a * 0.5));
    assert!(near(rt.spell_cost(player, &flames), b), "another spell");
}

#[test]
fn dual_casting_is_for_the_spells_of_the_perks_school() {
    let (mut rt, _) = booted();
    let player = rt.player();
    let bolt = rt.magic_item(pk(mx::FIREBOLT)).expect("spell");
    let heal = rt.magic_item(pk(mx::HEALING)).expect("spell");
    let no_dual = rt.magic_item(pk(mx::FIREBOLT_NO_DUAL)).expect("spell");
    // Without the perk nothing is dual cast.
    assert!(!rt.dual_cast_item(player, &bolt).is_some());
    rt.add_perk(player, pk(px::DESTRUCTION_DUAL_CASTING));
    let dual = rt.dual_cast_item(player, &bolt).expect("a dual cast");
    assert!(dual.dual_cast && !bolt.dual_cast);
    assert_eq!(dual.id, bolt.id, "the same spell: its effects replace");
    // Not another school's spell, a spell marked "no dual cast", nor a
    // dual cast again; and not for someone without the perk.
    assert!(rt.dual_cast_item(player, &heal).is_none());
    assert!(rt.dual_cast_item(player, &no_dual).is_none());
    assert!(rt.dual_cast_item(player, &dual).is_none());
    assert!(rt.dual_cast_item(gid(GUARD), &bolt).is_none());
    // Taking the perk away takes it away.
    rt.remove_perk(player, pk(px::DESTRUCTION_DUAL_CASTING));
    assert!(rt.dual_cast_item(player, &bolt).is_none());
}

/// The settings' values (`fMagicDualCastingEffectivenessBase` 2.2, cost
/// 2.8, time 1): magnitude, cost, what the dual cast data replaces and
/// the scale.
#[test]
fn a_dual_cast_is_stronger_costs_more_and_flies_as_its_dual_data_says() {
    let (mut rt, _) = booted();
    let player = rt.player();
    rt.add_perk(player, pk(px::DESTRUCTION_DUAL_CASTING));
    let bolt = rt.magic_item(pk(mx::FIREBOLT)).expect("spell");
    let dual = rt.dual_cast_item(player, &bolt).expect("a dual cast");
    assert!(near(
        dual.effects[0].magnitude,
        bolt.effects[0].magnitude * 2.2
    ));
    assert!(near(dual.charge_time, bolt.charge_time));
    let (one, two) = (rt.spell_cost(player, &bolt), rt.spell_cost(player, &dual));
    assert!(one > 0.0 && near(two, one * 2.8), "{one} {two}");
    // The effect's own projectile, and the dual data's.
    assert_eq!(bolt.projectile(), Some(pk(mx::BOLT_PROJECTILE)));
    assert_eq!(dual.projectile(), Some(pk(mx::DUAL_BOLT_PROJECTILE)));
    assert_eq!(bolt.effects[0].def.projectile_scale, 1.0);
    // The scale is the effect's, for what the data says inherits it (the
    // projectile, not the explosion).
    assert_eq!(dual.effects[0].def.projectile_scale, mx::DUAL_SCALE);
    assert_eq!(dual.effects[0].def.explosion_scale, 1.0);
    // The hit art too (the data names it), the plain cast's stays at 1.
    assert_eq!(dual.effects[0].def.hit_art_scale, mx::DUAL_SCALE);
    assert_eq!(bolt.effects[0].def.hit_art_scale, 1.0);
    // The variant is kept: asking again gives the same one.
    let again = rt.dual_cast_item(player, &bolt).expect("a dual cast");
    assert!(Arc::ptr_eq(&dual, &again));
}

/// `EffectWasDualCast` holds for the effects of a dual cast, at once and
/// as the conditions are checked again, and across a save; `IsDualCasting`
/// holds for the subject while the game says it dual casts.
#[test]
fn the_dual_cast_conditions_follow_the_cast() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    rt.add_perk(player, pk(px::DESTRUCTION_DUAL_CASTING));
    let plain = rt.magic_item(pk(mx::FIREBOLT_IF_DUAL)).expect("spell");
    let dual = rt.dual_cast_item(player, &plain).expect("a dual cast");
    let cast = |rt: &mut Runtime, item: &Arc<sky_runtime::magic::MagicItem>| {
        rt.apply_magic(sky_runtime::magic::Cast {
            item,
            target: npc,
            caster: Some(player),
            seconds: None,
            splash: false,
        })
    };
    // The one-handed cast is kept off; the dual cast lands.
    assert_eq!(cast(&mut rt, &plain).kept_off, 1);
    assert!(rt.active_effects(npc).is_empty());
    assert_eq!(cast(&mut rt, &dual).kept_off, 0);
    assert_eq!(rt.active_effects(npc).len(), 1);
    // Its conditions are checked again as time passes: the effect stays
    // (it remembers where it came from) ...
    for _ in 0..3 {
        rt.tick_magic(sky_runtime::magic::CONDITION_RECHECK + 0.01);
    }
    assert_eq!(rt.active_effects(npc).len(), 1, "still there");
    // ... and so after a save: the copy checks it again and keeps it.
    let snap = rt.snapshot();
    assert_eq!(snap.magic.dual_effects.len(), 1);
    let (mut fresh, _) = booted();
    fresh.restore(&snap);
    assert_eq!(fresh.active_effects(npc).len(), 1);
    for _ in 0..3 {
        fresh.tick_magic(sky_runtime::magic::CONDITION_RECHECK + 0.01);
    }
    assert_eq!(fresh.active_effects(npc).len(), 1, "kept after the load");
    // A save without the list (an older build's) loses the cast: the
    // checks end the effect, as for any effect whose conditions fail.
    let mut old = snap.clone();
    old.magic.dual_effects.clear();
    let (mut older, _) = booted();
    older.restore(&old);
    for _ in 0..3 {
        older.tick_magic(sky_runtime::magic::CONDITION_RECHECK + 0.01);
    }
    assert!(older.active_effects(npc).is_empty());
    // Dispelled, it is forgotten.
    assert!(rt.dispel_spell(npc, pk(mx::FIREBOLT_IF_DUAL)));
    assert!(rt.snapshot().magic.dual_effects.is_empty());
    // IsDualCasting is the subject's while the game says so, and no one
    // is held as casting once dead.
    let at = rt
        .magic_item(pk(mx::FIREBOLT_AT_DUAL_CASTER))
        .expect("spell");
    let at_npc = |rt: &mut Runtime| {
        rt.apply_magic(sky_runtime::magic::Cast {
            item: &at,
            target: npc,
            caster: Some(player),
            seconds: None,
            splash: false,
        })
        .kept_off
    };
    assert_eq!(at_npc(&mut rt), 1, "not casting");
    rt.set_dual_casting(npc, true);
    assert!(rt.is_dual_casting(npc));
    assert_eq!(at_npc(&mut rt), 0, "casting with both hands");
    rt.set_dual_casting(npc, false);
    assert_eq!(at_npc(&mut rt), 1);
    rt.set_dual_casting(npc, true);
    call(
        &mut rt,
        obj(npc, "Actor"),
        "Kill",
        vec![form_value(player, "Actor")],
    );
    rt.set_dual_casting(npc, true);
    assert!(!rt.is_dual_casting(npc), "the dead cast nothing");
}

#[test]
fn a_dual_cast_deals_the_stronger_magnitude() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    rt.add_perk(player, pk(px::DESTRUCTION_DUAL_CASTING));
    let bolt = rt.magic_item(pk(mx::FIREBOLT)).expect("spell");
    let dual = rt.dual_cast_item(player, &bolt).expect("a dual cast");
    let hit = |rt: &mut Runtime, item: &Arc<sky_runtime::magic::MagicItem>| {
        rt.apply_magic(sky_runtime::magic::Cast {
            item,
            target: npc,
            caster: Some(player),
            seconds: None,
            splash: false,
        })
        .raw
    };
    let (one, two) = (hit(&mut rt, &bolt), hit(&mut rt, &dual));
    assert!(one > 0.0 && near(two, one * 2.2), "{one} {two}");
}

#[test]
fn twin_souls_lets_a_conjurer_keep_a_second_summon() {
    let (mut rt, _) = booted();
    let player = rt.player();
    let (conjure, bolt) = (pk(mx::CONJURE_ATRONACH), pk(mx::FIREBOLT));
    assert_eq!(rt.summon_limit(player, conjure), 1);
    rt.add_perk(player, pk(px::TWIN_SOULS));
    assert_eq!(rt.summon_limit(player, conjure), 2);
    assert_eq!(rt.summon_limit(player, bolt), 1, "not a conjuration spell");
    assert_eq!(rt.summon_limit(gid(GUARD), conjure), 1, "not its perk");
    rt.remove_perk(player, pk(px::TWIN_SOULS));
    assert_eq!(rt.summon_limit(player, conjure), 1);
}

#[test]
fn an_ability_perk_gives_and_takes_its_spell() {
    let (mut rt, _) = booted();
    let npc = gid(GUARD);
    let before = rt.actor_value(npc, "FrostResist").expect("value");
    assert!(rt.add_perk(npc, pk(px::FROSTY)));
    assert!(near(
        rt.actor_value(npc, "FrostResist").expect("value"),
        before + 50.0
    ));
    assert!(rt.remove_perk(npc, pk(px::FROSTY)));
    assert!(!rt.remove_perk(npc, pk(px::FROSTY)));
    assert!(near(
        rt.actor_value(npc, "FrostResist").expect("value"),
        before
    ));
}

#[test]
fn the_perk_natives() {
    let (mut rt, log) = booted();
    let npc = gid(GUARD);
    let actor = || obj(npc, "Actor");
    let perk = form_value(pk(px::ARMSMAN), "Perk");
    let has = |rt: &mut Runtime| call(rt, actor(), "HasPerk", vec![perk.clone()]);
    assert!(!truthy(has(&mut rt)));
    call(&mut rt, actor(), "AddPerk", vec![perk.clone()]);
    assert!(truthy(has(&mut rt)));
    assert_eq!(rt.actor_perks(npc), vec![pk(px::ARMSMAN)]);
    call(&mut rt, actor(), "RemovePerk", vec![perk.clone()]);
    assert!(!truthy(has(&mut rt)));
    // None and what is not a perk do nothing.
    call(&mut rt, actor(), "AddPerk", vec![Value::None]);
    assert!(!truthy(call(
        &mut rt,
        actor(),
        "HasPerk",
        vec![Value::None]
    )));
    assert!(rt.actor_perks(npc).is_empty());
    assert_eq!(errors(&log), 0, "{}", log.text());
}

/// A save holds the changes against an actor's own perks (its `PRKR`),
/// which a load reads from the records again: a save from before they
/// were kept with the actor loses none of them.
#[test]
fn a_save_keeps_the_changes_to_an_actors_own_perks() {
    let (mut rt, _) = booted();
    let pal = gid(PAL);
    assert_eq!(rt.actor_perks(pal), vec![gid(PERK)]);
    assert!(rt.add_perk(pal, pk(px::ARMSMAN)));
    let snap = rt.snapshot();
    let entry = |s: &sky_runtime::RuntimeSnapshot| {
        s.actors
            .iter()
            .find(|a| a.id == pal)
            .cloned()
            .expect("Pal's entry")
    };
    let a = entry(&snap);
    assert_eq!(a.perks, vec![pk(px::ARMSMAN)]);
    assert!(a.removed_perks.is_empty());
    let (mut fresh, _) = booted();
    fresh.restore(&snap);
    assert_eq!(fresh.actor_perks(pal), vec![gid(PERK), pk(px::ARMSMAN)]);

    // An older save: the entry has the perks scripts added, not the
    // actor's own.
    let mut old = snap.clone();
    for a in &mut old.actors {
        a.perks.clear();
        a.removed_perks.clear();
    }
    let (mut fresh, _) = booted();
    fresh.restore(&old);
    assert_eq!(fresh.actor_perks(pal), vec![gid(PERK)]);

    // A perk of its own removed stays removed.
    assert!(rt.remove_perk(pal, gid(PERK)));
    let snap = rt.snapshot();
    let a = entry(&snap);
    assert_eq!(
        (a.perks, a.removed_perks),
        (vec![pk(px::ARMSMAN)], vec![gid(PERK)])
    );
    let (mut fresh, _) = booted();
    fresh.restore(&snap);
    assert_eq!(fresh.actor_perks(pal), vec![pk(px::ARMSMAN)]);
}

#[test]
fn perks_survive_a_snapshot() {
    let (mut rt, _) = booted();
    let (player, npc) = (rt.player(), gid(GUARD));
    rt.add_perk(player, pk(px::ARMSMAN));
    rt.add_perk(npc, pk(px::FROSTY));
    let resist = rt.actor_value(npc, "FrostResist").expect("value");
    let snap = rt.snapshot();
    let (mut fresh, _) = booted();
    // A perk the save does not have is gone after loading it.
    fresh.add_perk(player, pk(px::OVERDRAW));
    let tabs = [Some(pk(px::BOW)), None];
    assert!(near(
        fresh.perk_value(player, px::EP_MOD_ATTACK_DAMAGE, 10.0, tabs),
        12.0
    ));
    fresh.restore(&snap);
    assert_eq!(fresh.actor_perks(player), vec![pk(px::ARMSMAN)]);
    assert!(near(
        fresh.perk_value(player, px::EP_MOD_ATTACK_DAMAGE, 10.0, tabs),
        10.0
    ));
    assert!(near(
        fresh.perk_value(
            player,
            px::EP_MOD_ATTACK_DAMAGE,
            10.0,
            [Some(pk(px::SWORD)), None]
        ),
        12.0
    ));
    assert!(fresh.has_perk(npc, pk(px::FROSTY)));
    assert!(near(
        fresh.actor_value(npc, "FrostResist").expect("value"),
        resist
    ));
    assert_eq!(fresh.snapshot(), snap);
}

// ------------------------------------------------------------------ crime

/// The guard and the pal are of the crime faction; the guard is a guard.
fn town() -> (Runtime, MemoryLog, GlobalFormId) {
    let (mut rt, log) = booted();
    let faction = pk(px::CRIME_FACTION);
    rt.set_crime_faction(gid(GUARD), Some(faction));
    rt.set_crime_faction(gid(PAL), Some(faction));
    assert!(rt.add_to_faction(gid(GUARD), pk(px::GUARD_FACTION)));
    (rt, log, faction)
}

fn bounty(violent: u32, nonviolent: u32) -> Bounty {
    Bounty {
        violent,
        nonviolent,
    }
}

#[test]
fn a_crime_faction_is_read_with_its_values() {
    let (rt, _, faction) = town();
    let f = rt.crime_faction(faction).expect("faction");
    assert_eq!(f.edid, "CrimeFactionTest");
    assert!(f.tracks_crime() && f.arrest && f.attack_on_sight);
    // It uses the game settings' values; the other has its own.
    assert!(f.gold.is_none());
    let other = rt.crime_faction(pk(px::LAWLESS_FACTION)).expect("faction");
    let g = other.gold.expect("its own values");
    assert_eq!((g.murder, g.assault, g.trespass), (1000, 40, 5));
    assert!(rt.crime_faction(pk(px::SWORD)).is_none());
    assert_eq!(rt.find_faction("crimefactiontest"), Some(faction));
    assert!(rt.is_guard(gid(GUARD)) && !rt.is_guard(gid(PAL)));
    assert_eq!(rt.actor_crime_faction(gid(GUARD)), Some(faction));
    assert_eq!(rt.actor_crime_faction(gid(HERO)), None);
}

#[test]
fn a_witnessed_crime_adds_its_bounty() {
    let (mut rt, _, faction) = town();
    let (guard, pal) = (gid(GUARD), gid(PAL));
    // Nobody saw: no crime.
    assert_eq!(rt.commit_crime(CrimeKind::Assault, pal, &[]), None);
    assert_eq!(rt.crime_gold(faction), bounty(0, 0));
    // A victim of no crime faction is nobody's business.
    assert_eq!(
        rt.commit_crime(CrimeKind::Assault, gid(HERO), &[guard]),
        None
    );
    assert_eq!(
        rt.commit_crime(CrimeKind::Assault, pal, &[pal]),
        Some((faction, 40))
    );
    assert_eq!(rt.crime_gold(faction), bounty(40, 0));
    assert_eq!(
        rt.commit_crime(CrimeKind::Murder, pal, &[guard]),
        Some((faction, 1000))
    );
    assert_eq!(
        rt.commit_crime_with(CrimeKind::Trespass, faction, None, &[guard]),
        Some((faction, 5))
    );
    assert_eq!(rt.crime_gold(faction), bounty(1040, 5));
    assert_eq!(rt.bounties(), vec![(faction, bounty(1040, 5))]);
    // #142: the runtime announces nothing (no editor id on the HUD); the
    // game does, from the crime events.
    assert!(
        !rt.take_messages()
            .iter()
            .any(|m| matches!(m, sky_runtime::Message::Notification(_))),
        "notifications"
    );
    let events = rt.take_crime_events();
    assert_eq!(events.len(), 3);
    assert_eq!(
        events[0],
        CrimeEvent::Committed {
            kind: CrimeKind::Assault,
            faction,
            gold: 40,
            victim: Some(pal),
        }
    );
    // A faction that ignores violence adds nothing for it.
    rt.set_crime_faction(gid(HERO), Some(pk(px::LAWLESS_FACTION)));
    assert_eq!(
        rt.commit_crime(CrimeKind::Assault, gid(HERO), &[guard]),
        None
    );
    assert_eq!(
        rt.commit_crime(CrimeKind::Murder, gid(HERO), &[guard]),
        None
    );
}

#[test]
fn a_crime_whose_witnesses_all_die_comes_off() {
    let (mut rt, _, faction) = town();
    let (guard, pal) = (gid(GUARD), gid(PAL));
    rt.commit_crime(CrimeKind::Assault, pal, &[pal, guard]);
    rt.commit_crime(CrimeKind::Trespass, pal, &[guard]);
    assert_eq!(rt.crime_gold(faction), bounty(40, 5));
    rt.take_crime_events();
    // The guard dies: the trespass only it saw is forgotten.
    assert!(rt.kill(guard, Some(rt.player())));
    assert_eq!(rt.crime_gold(faction), bounty(40, 0));
    assert_eq!(
        rt.take_crime_events(),
        vec![CrimeEvent::WitnessesGone { faction, gold: 5 }]
    );
}

#[test]
fn paying_jail_and_resisting() {
    let (mut rt, _, faction) = town();
    let (player, guard, pal) = (rt.player(), gid(GUARD), gid(PAL));
    let gold = GlobalFormId::new(0, sky_runtime::crime::GOLD);
    rt.commit_crime(CrimeKind::Assault, pal, &[guard]);
    rt.take_crime_events();
    assert!(!rt.can_pay_crime_gold(faction));
    rt.add_item(player, gold, 100);
    assert!(rt.can_pay_crime_gold(faction));
    assert_eq!(rt.pay_crime_gold(faction), 40);
    assert_eq!(rt.item_count(player, gold), 60);
    assert_eq!(rt.crime_gold(faction), bounty(0, 0));
    assert_eq!(
        rt.take_crime_events(),
        vec![CrimeEvent::Paid { faction, gold: 40 }]
    );
    // Jail clears the bounty too.
    rt.commit_crime(CrimeKind::Murder, pal, &[guard]);
    rt.take_crime_events();
    rt.send_player_to_jail(faction, true, true);
    assert_eq!(rt.crime_gold(faction), bounty(0, 0));
    // A faction with no jail marker serves the sentence at once.
    assert!(matches!(
        rt.take_crime_events().as_slice(),
        [CrimeEvent::Served { days: 7, .. }]
    ));
    // Resisting marks the faction until the bounty is settled.
    rt.commit_crime(CrimeKind::Assault, pal, &[guard]);
    assert!(!rt.resists_arrest(faction));
    rt.resist_arrest(guard);
    assert!(rt.resists_arrest(faction));
    rt.pay_crime_gold(faction);
    assert!(!rt.resists_arrest(faction));
}

#[test]
fn the_crime_natives() {
    let (mut rt, log, faction) = town();
    let (player, guard) = (rt.player(), gid(GUARD));
    let f = || obj(faction, "Faction");
    let int = |rt: &mut Runtime, name: &str| call(rt, f(), name, vec![]);
    call(
        &mut rt,
        f(),
        "ModCrimeGold",
        vec![Value::Int(30), Value::Bool(true)],
    );
    call(
        &mut rt,
        f(),
        "ModCrimeGold",
        vec![Value::Int(7), Value::Bool(false)],
    );
    assert_eq!(int(&mut rt, "GetCrimeGold").to_int(), 37);
    assert_eq!(int(&mut rt, "GetCrimeGoldViolent").to_int(), 30);
    assert_eq!(int(&mut rt, "GetCrimeGoldNonViolent").to_int(), 7);
    // Taking more than there is leaves nothing.
    call(
        &mut rt,
        f(),
        "ModCrimeGold",
        vec![Value::Int(-100), Value::Bool(false)],
    );
    assert_eq!(int(&mut rt, "GetCrimeGoldNonViolent").to_int(), 0);
    call(&mut rt, f(), "SetCrimeGold", vec![Value::Int(12)]);
    call(&mut rt, f(), "SetCrimeGoldViolent", vec![Value::Int(3)]);
    assert_eq!(rt.crime_gold(faction), bounty(3, 12));
    assert_eq!(int(&mut rt, "GetInfamy").to_int(), 37 + 12);
    assert!(!truthy(int(&mut rt, "CanPayCrimeGold")));
    rt.add_item(player, GlobalFormId::new(0, sky_runtime::crime::GOLD), 20);
    assert!(truthy(int(&mut rt, "CanPayCrimeGold")));
    call(
        &mut rt,
        f(),
        "PlayerPayCrimeGold",
        vec![Value::Bool(true), Value::Bool(true)],
    );
    assert_eq!(int(&mut rt, "GetCrimeGold").to_int(), 0);
    call(&mut rt, f(), "SendAssaultAlarm", vec![]);
    assert_eq!(int(&mut rt, "GetCrimeGoldViolent").to_int(), 40);
    call(
        &mut rt,
        f(),
        "SendPlayerToJail",
        vec![Value::Bool(true), Value::Bool(true)],
    );
    assert_eq!(int(&mut rt, "GetCrimeGold").to_int(), 0);

    let a = || obj(guard, "Actor");
    assert!(truthy(call(&mut rt, a(), "IsGuard", vec![])));
    match call(&mut rt, a(), "GetCrimeFaction", vec![]) {
        Value::Object(o) => assert_eq!(o.handle, form_handle(faction)),
        other => panic!("{other:?}"),
    }
    assert!(!truthy(call(&mut rt, a(), "IsSneaking", vec![])));
    rt.set_sneaking(guard, true);
    assert!(truthy(call(&mut rt, a(), "IsSneaking", vec![])));
    let p = || obj(player, "Actor");
    let seen = |rt: &mut Runtime| call(rt, p(), "IsDetectedBy", vec![form_value(guard, "Actor")]);
    assert!(!truthy(seen(&mut rt)));
    rt.set_detected(guard, player, true);
    assert!(truthy(seen(&mut rt)));
    rt.set_detected(guard, player, false);
    assert!(!truthy(seen(&mut rt)));
    assert!(!truthy(call(&mut rt, p(), "IsTrespassing", vec![])));
    rt.set_trespassing(true);
    assert!(truthy(call(&mut rt, p(), "IsTrespassing", vec![])));
    rt.take_crime_events();
    call(&mut rt, a(), "SendAssaultAlarm", vec![]);
    call(&mut rt, a(), "SetPlayerResistingArrest", vec![]);
    assert_eq!(
        rt.take_crime_events(),
        vec![
            CrimeEvent::Alarm {
                kind: CrimeKind::Assault,
                victim: guard
            },
            CrimeEvent::Resisted { faction },
        ]
    );
    assert_eq!(errors(&log), 0, "{}", log.text());
}

#[test]
fn bounties_and_crimes_survive_a_snapshot() {
    let (mut rt, _, faction) = town();
    let (guard, pal) = (gid(GUARD), gid(PAL));
    rt.commit_crime(CrimeKind::Assault, pal, &[guard]);
    rt.commit_crime(CrimeKind::Trespass, pal, &[pal]);
    rt.resist_arrest(guard);
    rt.note_assaulted(pal);
    rt.set_sneaking(rt.player(), true);
    let snap = rt.snapshot();
    assert_eq!(snap.crime.bounties, vec![(faction, 40, 5)]);
    assert_eq!(snap.crime.crimes.len(), 2);

    let (mut fresh, _, _) = town();
    fresh.mod_crime_gold(pk(px::LAWLESS_FACTION), 9, false);
    fresh.restore(&snap);
    assert_eq!(fresh.bounties(), vec![(faction, bounty(40, 5))]);
    assert!(fresh.resists_arrest(faction));
    assert!(fresh.was_assaulted(pal) && !fresh.was_assaulted(guard));
    // Who sneaks is the game's to say again.
    assert!(!fresh.is_sneaking(fresh.player()));
    // The crimes still know their witnesses.
    assert!(fresh.kill(pal, None));
    assert_eq!(fresh.crime_gold(faction), bounty(40, 0));
    fresh.restore(&snap);
    assert_eq!(fresh.snapshot(), snap);
}

#[test]
fn a_cleared_bounty_forgets_its_witnesses() {
    let (mut rt, _, faction) = town();
    let (guard, pal) = (gid(GUARD), gid(PAL));
    rt.commit_crime(CrimeKind::Assault, pal, &[guard]);
    // A script clears it (SetCrimeGoldViolent(0)), then a new crime.
    rt.mod_crime_gold(faction, -40, true);
    assert_eq!(rt.crime_gold(faction), bounty(0, 0));
    rt.commit_crime(CrimeKind::Assault, gid(HERO), &[pal]);
    rt.mod_crime_gold(faction, 40, true);
    assert!(rt.kill(guard, Some(rt.player())));
    assert_eq!(rt.crime_gold(faction), bounty(40, 0));
}
