//! The spells quest aliases give their actors (`ALSP`): how they come and
//! go with the alias, the quest and a save.
use crate::common;

use std::sync::Arc;

use common::*;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{MemoryLog, MemorySource, ObjRef};
use sky_runtime::{Runtime, form_handle};
use sky_world::World;
use sky_world::magic_fixture as fx;

const QUEST: u32 = 0xD10;

/// A quest whose alias, forced to the player, gives the frost ability and
/// `more` spells that do not exist.
fn plugin(more: u32) -> Vec<u8> {
    let mut a = alias(0, "A", b"ALFR", 0x14);
    a.truncate(a.len() - sub(b"ALED", &[]).len());
    // The first master's records: the magic plugin's.
    a.extend(sub(b"ALSP", &fx::FROST_ABILITY.to_le_bytes()));
    for i in 0..more {
        a.extend(sub(b"ALSP", &(0x0100_1000 + i).to_le_bytes()));
    }
    a.extend(sub(b"ALED", &[]));
    let data = dnam(sky_records::quest::QUEST_START_GAME_ENABLED);
    let body = [sub(b"EDID", &zstr("Q")), sub(b"DNAM", &data), a].concat();
    let mut f = tes4(0, 0, &["Magic.esp"], None);
    let own = 0x0100_0000 | QUEST;
    f.extend(group(*b"QUST", 0, &record(b"QUST", 0, own, &body)));
    f
}

fn runtime(world: Arc<World<'static>>) -> Runtime {
    let mut src = MemorySource::default();
    for s in &library() {
        src.insert(s.name(), s.build());
    }
    Runtime::new(world, src, MemoryLog::default())
}

fn tick(rt: &mut Runtime) {
    rt.run_ops(1_000_000);
    rt.tick_magic(0.1);
}

fn quest_call(rt: &mut Runtime, name: &str) {
    let quest = GlobalFormId::new(1, QUEST);
    call(rt, ObjRef::new(form_handle(quest), "Quest"), name, vec![]);
    tick(rt);
}

#[test]
fn an_alias_gives_its_spells_while_it_holds_the_actor() {
    let world = world_of(vec![
        ("Magic.esp", fx::magic_plugin(None)),
        ("Alias.esp", plugin(0)),
    ]);
    let mut rt = runtime(world.clone());
    rt.start_new_game().expect("startup");
    tick(&mut rt);
    let me = rt.player();
    let spell = GlobalFormId::new(0, fx::FROST_ABILITY);
    let has = |rt: &mut Runtime| {
        (
            rt.has_spell(me, spell) == Some(true),
            rt.actor_spells(me).contains(&spell),
            rt.actor_value(me, "FrostResist").unwrap_or(0.0) > 0.0,
        )
    };
    assert_eq!(has(&mut rt), (true, true, true));
    // It is the alias's, not the actor's own: it cannot be taken.
    assert!(!rt.remove_spell(me, spell));
    assert_eq!(has(&mut rt), (true, true, true));

    let mut snap = rt.snapshot();
    let mut loaded = runtime(world);
    loaded.restore(&snap);
    tick(&mut loaded);
    assert_eq!(has(&mut loaded), (true, true, true));
    // A save written before aliases gave spells holds no effect of them.
    snap.magic.effects.clear();
    snap.magic.abilities.clear();
    loaded.restore(&snap);
    tick(&mut loaded);
    assert_eq!(has(&mut loaded), (true, true, true));

    quest_call(&mut loaded, "Stop");
    assert_eq!(has(&mut loaded), (false, false, false));
    quest_call(&mut loaded, "Start");
    assert_eq!(has(&mut loaded), (true, true, true));

    // One the actor has of its own stays when the alias goes.
    assert!(loaded.add_spell(me, spell));
    quest_call(&mut loaded, "Stop");
    assert_eq!(has(&mut loaded), (true, true, true));
}

/// Under a menu or a loading screen scripts run and magic does not: a quest
/// stopped there and then saved leaves no ability behind in the save. The
/// alias lists far more spells than any would, and gives the first of them.
#[test]
fn a_save_before_the_next_magic_tick_follows_the_alias() {
    let world = world_of(vec![
        ("Magic.esp", fx::magic_plugin(None)),
        ("Alias.esp", plugin(5000)),
    ]);
    let mut rt = runtime(world.clone());
    rt.start_new_game().expect("startup");
    tick(&mut rt);
    let me = rt.player();
    assert_eq!(rt.active_effects(me).len(), 1);
    assert!(rt.actor_spells(me).len() < 1000);
    let quest = ObjRef::new(form_handle(GlobalFormId::new(1, QUEST)), "Quest");
    call(&mut rt, quest, "Stop", vec![]);
    let mut loaded = runtime(world);
    loaded.restore(&rt.snapshot());
    tick(&mut loaded);
    assert!(loaded.active_effects(me).is_empty());
    assert_eq!(loaded.actor_value(me, "FrostResist"), Some(0.0));
}
