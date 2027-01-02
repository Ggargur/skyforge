//! Saves written by older builds still load.
//!
//! `tests/fixtures/main-958d63f.skysave` was written by the build of commit
//! `958d63f` (before the game-side sections `AIPR`, `PHYS` and `RGDL` and
//! the sound plays in `SOND`), from the game [`fixture_game`] makes. It
//! must keep loading: every section it has decodes, nothing is dropped,
//! the restored runtime holds what the game did, and what it lacks
//! comes back empty.
//!
//! To write a fixture with the current build (when a section changes
//! incompatibly, keep the old one and add a new one):
//!
//! ```sh
//! SKY_SAVE_FIXTURE=crates/save/tests/fixtures/new.skysave \
//!     cargo test -p sky-save --test it old_saves:: -- --ignored write_fixture
//! ```

use crate::common;

use std::time::Duration;

use common::*;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::{Runtime, form_handle};
use sky_save::{PlayerState, SaveGame, SaveInfo, Space};

const MAIN_958D63F: &[u8] = include_bytes!("../fixtures/main-958d63f.skysave");

fn obj(local: u32, class: &str) -> ObjRef {
    ObjRef::new(form_handle(gid(local)), class)
}

/// The common plugin's game a few frames in: a stage set, a global, a
/// lever moved and another disabled, an update registration, a
/// waiting stack, an item given and an actor value changed.
fn fixture_game() -> Runtime {
    let (mut rt, _) = runtime();
    rt.start_new_game().expect("startup");
    rt.run_ops(1_000_000);
    assert!(rt.set_stage(gid(START_QUEST), 10));
    call(
        &mut rt,
        obj(LEVER, "ObjectReference"),
        "SetPosition",
        vec![Value::Float(1.0), Value::Float(2.0), Value::Float(3.0)],
    );
    call(
        &mut rt,
        obj(BARE_LEVER, "ObjectReference"),
        "Disable",
        vec![Value::Bool(false)],
    );
    call(
        &mut rt,
        obj(LEVER, "LeverScript"),
        "RegisterForUpdate",
        vec![Value::Float(1.0)],
    );
    rt.vm_mut()
        .call_static("Utility", "Wait", vec![Value::Float(2.0)])
        .expect("link");
    rt.add_item(gid(BOSS), gid(LEVER_BASE), 2);
    rt.set_actor_value(gid(BOSS), "Health", 40.0);
    rt.run_ops(1000);
    rt.advance_time(Duration::from_millis(700), false, 0.1);
    rt.run_ops(100_000);
    rt.set_global(gid(GLOB), 7.5);
    rt
}

fn save_of(rt: &mut Runtime) -> SaveGame {
    SaveGame {
        info: SaveInfo {
            description: "fixture".into(),
            game_days: 3.25,
            saved_at: 1_700_000_000,
            plugins: Vec::new(),
            ..Default::default()
        },
        player: Some(PlayerState {
            space: Space::Interior(gid(0x900)),
            position: [1.0, -2.0, 3.5],
            yaw: 1.25,
            pitch: -0.5,
            flying: false,
            drawn: false,
            third_person: false,
        }),
        runtime: rt.snapshot(),
        world: Default::default(),
    }
}

#[test]
#[ignore]
fn write_fixture() {
    let Some(path) = std::env::var_os("SKY_SAVE_FIXTURE") else {
        eprintln!("SKY_SAVE_FIXTURE not set; nothing written");
        return;
    };
    let mut rt = fixture_game();
    let bytes = sky_save::write(&save_of(&mut rt), world().load_order());
    std::fs::write(&path, bytes).expect("write the fixture");
}

/// Reads `bytes` against the common plugin, checks nothing was dropped,
/// restores it and checks what the game did is there.
fn loads(bytes: &[u8]) -> SaveGame {
    let w = world();
    let (save, report) = sky_save::read(bytes, w.load_order()).expect("read");
    assert_eq!(report, sky_save::ReadReport::default());
    assert_eq!(save.info.description, "fixture");
    assert_eq!(save.info.name, "", "from before the character's name");
    assert_eq!(save.info.game_days, 3.25);
    let p = save.player.expect("player");
    assert_eq!(p.space, Space::Interior(gid(0x900)));
    assert_eq!(p.position, [1.0, -2.0, 3.5]);
    let (mut rt, _) = runtime_over(w);
    let r = rt.restore(&save.runtime);
    assert_eq!(
        r.vm.stacks_dropped + r.vm.instances_dropped + r.refs_dropped + r.globals_dropped,
        0,
        "{r:?}"
    );
    assert_eq!(rt.global(gid(GLOB)), Some(7.5));
    assert_eq!(rt.position(gid(LEVER)), Some([1.0, 2.0, 3.0]));
    assert!(rt.is_disabled(gid(BARE_LEVER)));
    assert_eq!(rt.item_count(gid(BOSS), gid(LEVER_BASE)), 2);
    assert_eq!(rt.actor_value(gid(BOSS), "Health"), Some(40.0));
    assert!(!save.runtime.timers.is_empty(), "the update registration");
    assert!(!save.runtime.vm.stacks.is_empty(), "the waiting stack");
    // It runs on.
    rt.advance_time(Duration::from_secs(3), false, 0.5);
    rt.run_ops(1_000_000);
    save
}

#[test]
fn a_save_of_main_958d63f_loads() {
    let save = loads(MAIN_958D63F);
    // Written again by this build, it reads back the same.
    let w = world();
    let bytes = sky_save::write(&save, w.load_order());
    let (again, _) = sky_save::read(&bytes, w.load_order()).expect("read");
    assert_eq!(again, save);
}

#[test]
fn a_save_of_this_build_loads() {
    let mut rt = fixture_game();
    let bytes = sky_save::write(&save_of(&mut rt), world().load_order());
    loads(&bytes);
}
