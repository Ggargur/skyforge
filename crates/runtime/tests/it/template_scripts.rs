//! The scripts an actor runs through its template ("Use Script",
//! `sky_runtime`'s `template_scripts`).
use std::sync::Arc;

use sky_esp::testutil::{group, record, sub, tes4};
use sky_papyrus::testutil::Script;
use sky_papyrus::{MemoryLog, MemorySource, Value};
use sky_runtime::{Runtime, form_handle};
use sky_world::World;

use crate::common::{event, gid, library, placed, vmad, world_of};

const DRAGON: u32 = 0x840;
/// Takes `DRAGON`'s scripts; has one of its own beside the flag.
const NAMED: u32 = 0x841;
/// The same through a leveled list.
const LEVELED: u32 = 0x842;
/// A list with no scripts in it.
const PLAIN: u32 = 0x843;
const OF_PLAIN: u32 = 0x844;
const LIST: u32 = 0x850;
const EMPTY_LIST: u32 = 0x851;
const PERSIST: u32 = 0xA00;
const TEMP: u32 = 0xA01;
const FROM_LIST: u32 = 0xA02;
const FROM_PLAIN: u32 = 0xA03;
/// A list that gives the scripted actor only from level 10 on.
const BY_LEVEL: u32 = 0x852;
const OF_BY_LEVEL: u32 = 0x845;
const RELEVELED: u32 = 0xA04;
const CELL: u32 = 0x900;

/// `flag`: whether the records use their templates' scripts, as the code
/// read none of them before.
fn plugin(flag: bool) -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    let npc = |id, template: Option<u32>, script: Option<&str>| {
        let mut acbs = vec![0u8; 24];
        // Respawn.
        acbs[0] = 0x08;
        if template.is_some() && flag {
            acbs[18..20].copy_from_slice(&0x0200u16.to_le_bytes());
        }
        let mut d = Vec::new();
        if let Some(s) = script {
            d.extend(sub(b"VMAD", &vmad(&[(s, vec![])])));
        }
        d.extend(sub(b"ACBS", &acbs));
        if let Some(t) = template {
            d.extend(sub(b"TPLT", &t.to_le_bytes()));
        }
        record(b"NPC_", 0, id, &d)
    };
    let npcs = [
        npc(DRAGON, None, Some("Burns")),
        npc(NAMED, Some(DRAGON), Some("Talks")),
        npc(LEVELED, Some(LIST), None),
        npc(PLAIN, None, None),
        npc(OF_PLAIN, Some(EMPTY_LIST), Some("Talks")),
        npc(OF_BY_LEVEL, Some(BY_LEVEL), None),
    ];
    f.extend(group(*b"NPC_", 0, &npcs.concat()));
    let list = |id, entries: &[(u32, u32)]| {
        let mut d = sub(b"LLCT", &[entries.len() as u8]);
        for &(level, entry) in entries {
            let mut lvlo = level.to_le_bytes().to_vec();
            lvlo.extend(entry.to_le_bytes());
            lvlo.extend(1u32.to_le_bytes());
            d.extend(sub(b"LVLO", &lvlo));
        }
        record(b"LVLN", 0, id, &d)
    };
    let lists = [
        list(LIST, &[(1, NAMED)]),
        list(EMPTY_LIST, &[(1, PLAIN)]),
        list(BY_LEVEL, &[(1, PLAIN), (10, NAMED)]),
    ];
    f.extend(group(*b"LVLN", 0, &lists.concat()));
    let at = |id, flags, base| placed(b"ACHR", id, flags, base, [0.0; 3], None, None);
    let label = CELL.to_le_bytes();
    let mut children = group(label, 8, &at(PERSIST, 0x400, NAMED));
    let temporary = [
        at(TEMP, 0, NAMED),
        at(FROM_LIST, 0, LEVELED),
        at(FROM_PLAIN, 0, OF_PLAIN),
        at(RELEVELED, 0, OF_BY_LEVEL),
    ];
    children.extend(group(label, 9, &temporary.concat()));
    let mut contents = record(b"CELL", 0, CELL, &sub(b"DATA", &[1, 0]));
    contents.extend(group(label, 6, &children));
    let block = group(0i32.to_le_bytes(), 3, &contents);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &block)));
    f
}

fn runtime(world: &Arc<World<'static>>) -> Runtime {
    let mut src = MemorySource::default();
    let script = |name| {
        Script::new(name)
            .extends("Actor")
            .var("inits", "Int", "0")
            .func("", "OnInit", event("IAdd inits inits 1"))
    };
    for s in library().iter().chain([&script("Burns"), &script("Talks")]) {
        src.insert(s.name(), s.build());
    }
    Runtime::new(world.clone(), src, MemoryLog::default())
}

/// How often `OnInit` ran in `script` on `r`; None when it is not attached.
fn inits(rt: &Runtime, r: u32, script: &str) -> Option<i32> {
    match rt.vm().get_variable(form_handle(gid(r)), script, "inits") {
        Some(Value::Int(n)) => Some(n),
        _ => None,
    }
}

fn load(rt: &mut Runtime) {
    for r in [PERSIST, TEMP, FROM_LIST, FROM_PLAIN] {
        rt.reference_loaded(gid(r));
    }
    rt.run_ops(100_000);
}

fn check(rt: &Runtime) {
    for r in [PERSIST, TEMP, FROM_LIST] {
        assert_eq!(inits(rt, r, "Burns"), Some(1), "{r:X}");
        assert_eq!(inits(rt, r, "Talks"), Some(1), "{r:X}");
    }
    assert_eq!(inits(rt, FROM_PLAIN, "Burns"), None);
    assert_eq!(inits(rt, FROM_PLAIN, "Talks"), Some(1));
}

#[test]
fn an_actor_runs_its_templates_scripts_and_its_own() {
    let world = world_of(vec![("T.esm", plugin(true))]);
    let mut rt = runtime(&world);
    rt.start_new_game().expect("startup");
    rt.run_ops(100_000);
    assert_eq!(inits(&rt, PERSIST, "Burns"), Some(1));
    load(&mut rt);
    check(&rt);
    // Saved and loaded: nothing is added, nothing begins again.
    let save = rt.snapshot();
    let mut rt = runtime(&world);
    rt.restore(&save);
    load(&mut rt);
    check(&rt);
    assert_eq!(rt.snapshot().attached, save.attached);
}

#[test]
fn a_save_from_before_gets_the_templates_scripts_once() {
    let before = world_of(vec![("T.esm", plugin(false))]);
    let mut rt = runtime(&before);
    rt.start_new_game().expect("startup");
    load(&mut rt);
    assert_eq!(inits(&rt, TEMP, "Burns"), None);
    let save = rt.snapshot();
    let world = world_of(vec![("T.esm", plugin(true))]);
    let mut rt = runtime(&world);
    rt.restore(&save);
    rt.run_ops(100_000);
    // Those that had their own hear `OnInit` in the new one alone.
    assert_eq!(inits(&rt, TEMP, "Burns"), Some(1));
    assert_eq!(inits(&rt, TEMP, "Talks"), Some(1));
    load(&mut rt);
    check(&rt);
    // And one never loaded before the save.
    let mut rt = runtime(&before);
    rt.start_new_game().expect("startup");
    rt.run_ops(100_000);
    let save = rt.snapshot();
    let mut rt = runtime(&world);
    rt.restore(&save);
    load(&mut rt);
    check(&rt);
}

#[test]
fn a_pick_made_anew_brings_its_scripts() {
    let world = world_of(vec![("T.esm", plugin(true))]);
    let mut rt = runtime(&world);
    rt.start_new_game().expect("startup");
    let cell = gid(CELL);
    rt.cell_shown(cell);
    rt.reference_loaded(gid(RELEVELED));
    rt.run_ops(100_000);
    assert_eq!(inits(&rt, RELEVELED, "Burns"), None);
    // Ten days away at a higher level: the reference is picked anew.
    rt.reference_unloaded(gid(RELEVELED));
    rt.cell_hidden(cell, &[gid(RELEVELED)]);
    world.leveling().set_player_level(20);
    rt.advance_time(std::time::Duration::from_secs(1), false, 300.0);
    world.cell_assembled(cell);
    rt.cell_shown(cell);
    rt.reference_loaded(gid(RELEVELED));
    rt.run_ops(100_000);
    assert_eq!(inits(&rt, RELEVELED, "Burns"), Some(1));
}
