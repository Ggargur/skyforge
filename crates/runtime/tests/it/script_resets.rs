//! A cell reset starts the scripts over (`sky_runtime::cell_resets`), for
//! a plain, a persistent and a quest alias's reference, not for quest
//! scripts, "No Respawn" and zones that never reset.
use std::sync::Arc;
use std::time::Duration;

use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_loadorder::GlobalFormId;
use sky_papyrus::testutil::{Func, Script};
use sky_papyrus::{MemoryLog, MemorySource, Value};
use sky_runtime::{Runtime, form_handle};
use sky_world::World;

use crate::common::{
    P, alias, dnam, event, gid, library, placed, quest_vmad, u32s, vmad, world_of,
};

const CELL: u32 = 0x900;
const MARKER: u32 = 0x800;
const NEVER: u32 = 0x810;
const QUEST: u32 = 0x820;
const TEMP: u32 = 0xA00;
const PERSIST: u32 = 0xA01;
const NO_RESPAWN: u32 = 0xA02;
const PINNED: u32 = 0xA03;
const ALIASED: u32 = 0xA04;
const COIN: u32 = 0x830;
const BANDIT: u32 = 0x840;
const CHIEF: u32 = 0x841;
const TAKEN: u32 = 0xA05;
/// Actors: one that respawns and one that does not (unique).
const GRUNT: u32 = 0xA06;
const BOSS: u32 = 0xA07;
const ALL: [u32; 8] = [
    TEMP, PERSIST, NO_RESPAWN, PINNED, ALIASED, TAKEN, GRUNT, BOSS,
];

fn plugin() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    f.extend(group(
        *b"STAT",
        0,
        &record(b"STAT", 0, MARKER, &sub(b"EDID", &zstr("Marker"))),
    ));
    let coin = [sub(b"EDID", &zstr("Coin")), sub(b"DATA", &[0; 8])].concat();
    f.extend(group(*b"MISC", 0, &record(b"MISC", 0, COIN, &coin)));
    // `ACBS` flags: 0x08 respawn, 0x20 unique.
    let npc = |id, flags: u32| {
        let mut acbs = flags.to_le_bytes().to_vec();
        acbs.resize(24, 0);
        record(b"NPC_", 0, id, &sub(b"ACBS", &acbs))
    };
    f.extend(group(
        *b"NPC_",
        0,
        &[npc(BANDIT, 0x08), npc(CHIEF, 0x28)].concat(),
    ));
    let zone = [
        sub(b"EDID", &zstr("Never")),
        sub(b"DATA", &[0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0]),
    ];
    f.extend(group(
        *b"ECZN",
        0,
        &record(b"ECZN", 0, NEVER, &zone.concat()),
    ));
    let quest = [
        sub(b"EDID", &zstr("Q")),
        sub(
            b"VMAD",
            &quest_vmad(
                &[("QuestKeeper", vec![])],
                "QuestKeeper",
                &[],
                QUEST,
                &[(0, "AliasKeeper")],
            ),
        ),
        sub(b"DNAM", &dnam(sky_records::quest::QUEST_START_GAME_ENABLED)),
        sub(b"ANAM", &u32s(1)),
        alias(0, "Held", b"ALFR", ALIASED),
    ];
    f.extend(group(
        *b"QUST",
        0,
        &record(b"QUST", 0, QUEST, &quest.concat()),
    ));
    let keeper = || Some(vmad(&[("Keeper", vec![("Gift", P::Int(7))])]));
    let at = |id, flags, vm| placed(b"REFR", id, flags, MARKER, [0.0; 3], None, vm);
    let temporary = [
        at(TEMP, 0, keeper()),
        at(NO_RESPAWN, 0x4000_0000, keeper()),
        at(ALIASED, 0, keeper()),
        placed(b"REFR", TAKEN, 0, COIN, [0.0; 3], None, keeper()),
        placed(b"ACHR", GRUNT, 0, BANDIT, [0.0; 3], None, keeper()),
        placed(b"ACHR", BOSS, 0, CHIEF, [0.0; 3], None, keeper()),
    ];
    let mut pinned = at(PINNED, 0, keeper());
    let xezn = sub(b"XEZN", &NEVER.to_le_bytes());
    pinned.extend_from_slice(&xezn);
    let size = (pinned.len() - 24) as u32;
    pinned[4..8].copy_from_slice(&size.to_le_bytes());
    let label = CELL.to_le_bytes();
    let mut children = group(label, 8, &at(PERSIST, 0x400, keeper()));
    children.extend(group(label, 9, &[temporary.concat(), pinned].concat()));
    let mut contents = record(
        b"CELL",
        0,
        CELL,
        &[sub(b"EDID", &zstr("C")), sub(b"DATA", &[1, 0])].concat(),
    );
    contents.extend(group(label, 6, &children));
    let block = group(0i32.to_le_bytes(), 3, &contents);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &block)));
    f
}

fn scripts() -> Vec<Script> {
    let keeper = Script::new("Keeper")
        .extends("ObjectReference")
        .auto_prop("Gift", "Int", "::Gift_var")
        .var("::Gift_var", "Int", "0")
        .var("inits", "Int", "0")
        .var("used", "Bool", "false")
        .var("ran_on", "Bool", "false")
        .var("updated", "Bool", "false")
        .var("attached", "Bool", "false")
        .var("reset_after_attach", "Bool", "false")
        .func("", "OnInit", event("IAdd inits inits 1"))
        .func("", "OnCellAttach", event("Assign attached true"))
        .func("", "OnReset", event("Assign reset_after_attach attached"))
        .func(
            "",
            "OnActivate",
            Func::new("None")
                .params(&[("who", "ObjectReference")])
                .locals(&[("::NoneVar", "None")])
                .code(
                    "Assign used true\n\
                     Assign ::Gift_var 0\n\
                     CallMethod RegisterForSingleUpdate self ::NoneVar 50.0\n\
                     CallStatic Utility Wait ::NoneVar 100.0\n\
                     Assign ran_on true",
                ),
        )
        .func("", "OnUpdate", event("Assign updated true"));
    let quest = Script::new("QuestKeeper")
        .extends("Quest")
        .var("kept", "Int", "0")
        .var("told", "Bool", "false")
        .func("", "OnReset", event("Assign told true"));
    let alias = Script::new("AliasKeeper")
        .extends("ReferenceAlias")
        .var("kept", "Int", "0")
        .var("told", "Bool", "false")
        .func("", "OnReset", event("Assign told true"));
    vec![keeper, quest, alias]
}

fn new_runtime(world: Arc<World<'static>>) -> Runtime {
    let mut src = MemorySource::default();
    for s in library().iter().chain(scripts().iter()) {
        src.insert(s.name(), s.build());
    }
    Runtime::new(world, src, MemoryLog::default())
}

fn pass(rt: &mut Runtime, seconds: f64, hours: f64) {
    rt.advance_time(Duration::from_secs_f64(seconds), false, hours);
    rt.run_ops(100_000);
}

fn var(rt: &Runtime, r: u32, name: &str) -> Option<Value> {
    rt.vm().get_variable(form_handle(gid(r)), "Keeper", name)
}

fn flag(rt: &Runtime, r: u32, name: &str) -> bool {
    matches!(var(rt, r, name), Some(Value::Bool(true)))
}

fn load_cell(rt: &mut Runtime) {
    rt.cell_shown(gid(CELL));
    for r in ALL {
        rt.reference_loaded(gid(r));
    }
    rt.run_ops(100_000);
}

fn leave(rt: &mut Runtime) {
    let refs: Vec<GlobalFormId> = ALL.iter().map(|&r| gid(r)).collect();
    for &r in &refs {
        rt.reference_unloaded(r);
    }
    rt.cell_hidden(gid(CELL), &refs);
}

/// The alias's and the quest's handles that hold a script.
fn quest_handles(rt: &Runtime) -> (sky_papyrus::Handle, sky_papyrus::Handle) {
    let alias = rt
        .attached_handles()
        .into_iter()
        .find(|&h| rt.vm().get_variable(h, "AliasKeeper", "kept").is_some())
        .expect("alias script");
    (form_handle(gid(QUEST)), alias)
}

#[test]
fn a_reset_starts_the_scripts_over_at_the_next_load() {
    let world = world_of(vec![("Reset.esm", plugin())]);
    let mut rt = new_runtime(world.clone());
    rt.start_new_game().expect("startup");
    load_cell(&mut rt);
    let (quest, alias) = quest_handles(&rt);
    assert!(
        rt.vm_mut()
            .set_variable(quest, "QuestKeeper", "kept", Value::Int(3))
    );
    assert!(
        rt.vm_mut()
            .set_variable(alias, "AliasKeeper", "kept", Value::Int(4))
    );
    for r in ALL {
        rt.activate(gid(r), None);
    }
    rt.run_ops(100_000);
    let player = rt.player();
    assert!(rt.pick_up(gid(TAKEN), player).is_some());
    for r in [PERSIST, NO_RESPAWN] {
        assert!(rt.set_locked(gid(r), true));
    }
    leave(&mut rt);
    // Ten days pass; the waits of 100 seconds have not.
    pass(&mut rt, 1.0, 300.0);
    world.cell_assembled(gid(CELL));
    pass(&mut rt, 0.0, 0.0);
    // The variables are as they began, the property as the record has it,
    // and `OnInit` ran again. `OnReset` waits for the load.
    for r in [TEMP, PERSIST, ALIASED, GRUNT] {
        assert!(!flag(&rt, r, "used"), "{r:X}");
        assert!(matches!(var(&rt, r, "::Gift_var"), Some(Value::Int(7))));
        assert!(matches!(var(&rt, r, "inits"), Some(Value::Int(1))));
    }
    for r in [NO_RESPAWN, PINNED, TAKEN, BOSS] {
        assert!(flag(&rt, r, "used"), "{r:X}");
    }
    // The locks are the records' again, a persistent reference's too.
    let locked = |r| rt.reference_info(gid(r)).expect("placed").locked;
    assert!(!locked(PERSIST) && locked(NO_RESPAWN));
    // A save between the reset and the load loses nothing of it.
    let save = rt.snapshot();
    assert_eq!(save.resets.check(), Ok(()));
    let mut rt = new_runtime(world.clone());
    rt.restore(&save);
    load_cell(&mut rt);
    for r in [TEMP, PERSIST, ALIASED, GRUNT] {
        assert!(flag(&rt, r, "reset_after_attach"), "{r:X}");
    }
    for r in [NO_RESPAWN, PINNED, TAKEN, BOSS] {
        assert!(!flag(&rt, r, "reset_after_attach"), "{r:X}");
    }
    // The old waits and registrations are gone; the others' go on.
    pass(&mut rt, 200.0, 0.0);
    for r in [TEMP, PERSIST, ALIASED, GRUNT] {
        assert!(!flag(&rt, r, "ran_on"), "{r:X}");
        assert!(!flag(&rt, r, "updated"), "{r:X}");
    }
    for r in [NO_RESPAWN, PINNED, TAKEN, BOSS] {
        assert!(flag(&rt, r, "ran_on"), "{r:X}");
        assert!(flag(&rt, r, "updated"), "{r:X}");
    }
    // The quest's and the alias's variables stay; only the alias, which
    // stands for a reference, hears of the reset.
    let get = |h, s: &str, v: &str| rt.vm().get_variable(h, s, v);
    assert!(matches!(
        get(quest, "QuestKeeper", "kept"),
        Some(Value::Int(3))
    ));
    assert!(matches!(
        get(quest, "QuestKeeper", "told"),
        Some(Value::Bool(false))
    ));
    assert!(matches!(
        get(alias, "AliasKeeper", "kept"),
        Some(Value::Int(4))
    ));
    assert!(matches!(
        get(alias, "AliasKeeper", "told"),
        Some(Value::Bool(true))
    ));
    // Told once: the next load sends nothing.
    assert!(rt.snapshot().resets.events.is_empty());
}

#[test]
fn a_save_loaded_over_a_reset_not_yet_followed_keeps_its_scripts() {
    let world = world_of(vec![("Reset.esm", plugin())]);
    let mut rt = new_runtime(world.clone());
    rt.start_new_game().expect("startup");
    load_cell(&mut rt);
    rt.activate(gid(TEMP), None);
    rt.run_ops(100_000);
    leave(&mut rt);
    let save = rt.snapshot();
    pass(&mut rt, 1.0, 300.0);
    // The world's reset reached the runtime, and no script ran since.
    world.cell_assembled(gid(CELL));
    rt.follow_cell_resets();
    rt.restore(&save);
    load_cell(&mut rt);
    assert!(flag(&rt, TEMP, "used"), "the old game's reset");
    assert!(!flag(&rt, TEMP, "reset_after_attach"));
}
