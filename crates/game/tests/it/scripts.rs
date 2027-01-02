//! The script host over a synthetic plugin: scripts change what the scene
//! shows, cells attach and detach scripts as they load and unload.
//!
//! No game data and no GPU: the scene is a [`RecordingScene`] and the
//! cells are handed to the host by hand, as the streamer would.

use std::time::Duration;

use glam::Vec3;
use sky_esp::Plugin;
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_game::adapt::{CellRef, Draw};
use sky_game::boot::GameLog;
use sky_game::scripts::{
    CellKey, FrameInput, GAME_DAYS_PASSED, GAME_HOUR, HostConfig, ScriptHost, TIME_SCALE,
};
use sky_game::sink::RecordingScene;
use sky_game::sky::SkyClock;
use sky_loadorder::{GlobalFormId, LoadOrder, PluginInfo};
use sky_papyrus::MemorySource;
use sky_papyrus::testutil::{Func, Script};
use sky_physics::{PLAYER, PoseUpdate, TriggerEvent};
use sky_render::Aabb;
use sky_runtime::{Message, Runtime};
use sky_world::{Transform, World};

const STATIC: u32 = 0x802;
const ACTIVATOR: u32 = 0x803;
const LEVER: u32 = 0xA01;
const TARGET: u32 = 0xA02;
const HIDDEN: u32 = 0xA03;
const PARENT: u32 = 0xA04;
const CHILD: u32 = 0xA05;
const OPPOSITE: u32 = 0xA06;
const WATCHED: u32 = 0xA07;
const MOVER: u32 = 0xA08;
const DISABLED: u32 = 0x800;

fn gid(local: u32) -> GlobalFormId {
    GlobalFormId::new(0, local)
}

// ------------------------------------------------------------ plugin

fn w(s: &str) -> Vec<u8> {
    let mut v = (s.len() as u16).to_le_bytes().to_vec();
    v.extend(s.as_bytes());
    v
}

/// A VMAD with scripts whose properties are objects: `(script, [(prop, form)])`.
fn vmad(list: &[(&str, Vec<(&str, u32)>)]) -> Vec<u8> {
    let mut d = 5i16.to_le_bytes().to_vec();
    d.extend(2i16.to_le_bytes());
    d.extend((list.len() as u16).to_le_bytes());
    for (name, props) in list {
        d.extend(w(name));
        d.push(0);
        d.extend((props.len() as u16).to_le_bytes());
        for (p, form) in props {
            d.extend(w(p));
            d.extend([1, 1]);
            d.extend(0u16.to_le_bytes());
            d.extend((-1i16).to_le_bytes());
            d.extend(form.to_le_bytes());
        }
    }
    d
}

fn placed(
    id: u32,
    flags: u32,
    base: u32,
    pos: [f32; 3],
    parent: Option<(u32, u8)>,
    v: Option<Vec<u8>>,
) -> Vec<u8> {
    let mut b = Vec::new();
    if let Some(v) = v {
        b.extend(sub(b"VMAD", &v));
    }
    b.extend(sub(b"NAME", &base.to_le_bytes()));
    if let Some((p, f)) = parent {
        let mut d = p.to_le_bytes().to_vec();
        d.extend([f, 0, 0, 0]);
        b.extend(sub(b"XESP", &d));
    }
    let mut data = Vec::new();
    for f in [pos[0], pos[1], pos[2], 0.0, 0.0, 0.0] {
        data.extend(f.to_le_bytes());
    }
    b.extend(sub(b"DATA", &data));
    record(b"REFR", flags, id, &b)
}

fn plugin() -> Vec<u8> {
    let mut f = tes4(1, 0, &[], None);
    let mut globs = Vec::new();
    for (id, name) in [
        (0x38, "GameHour"),
        (0x39, "GameDaysPassed"),
        (0x3A, "TimeScale"),
    ] {
        let mut g = sub(b"EDID", &zstr(name));
        g.extend(sub(b"FNAM", b"f"));
        g.extend(sub(b"FLTV", &0.0f32.to_le_bytes()));
        globs.extend(record(b"GLOB", 0, id, &g));
    }
    f.extend(group(*b"GLOB", 0, &globs));
    f.extend(group(
        *b"STAT",
        0,
        &record(b"STAT", 0, STATIC, &sub(b"EDID", &zstr("Thing"))),
    ));
    f.extend(group(
        *b"ACTI",
        0,
        &record(b"ACTI", 0, ACTIVATOR, &sub(b"EDID", &zstr("Lever"))),
    ));
    let lever = vmad(&[(
        "Lever",
        vec![("Target", TARGET), ("Hidden", HIDDEN), ("Parent", PARENT)],
    )]);
    let refs = [
        placed(LEVER, 0, ACTIVATOR, [100.0, 0.0, 0.0], None, Some(lever)),
        // An actor (the base is no NPC_, which nothing here reads).
        {
            let mut r = placed(TARGET, 0, STATIC, [1000.0, 0.0, 0.0], None, None);
            r[..4].copy_from_slice(b"ACHR");
            r
        },
        placed(HIDDEN, DISABLED, STATIC, [1100.0, 0.0, 0.0], None, None),
        placed(PARENT, 0, STATIC, [1200.0, 0.0, 0.0], None, None),
        placed(
            CHILD,
            0,
            STATIC,
            [1300.0, 0.0, 0.0],
            Some((PARENT, 0)),
            None,
        ),
        placed(
            OPPOSITE,
            0,
            STATIC,
            [1400.0, 0.0, 0.0],
            Some((PARENT, 1)),
            None,
        ),
        placed(
            WATCHED,
            0,
            STATIC,
            [1500.0, 0.0, 0.0],
            None,
            Some(vmad(&[("CellWatch", vec![])])),
        ),
        placed(
            MOVER,
            0,
            ACTIVATOR,
            [0.0, 100.0, 0.0],
            None,
            Some(vmad(&[("Mover", vec![])])),
        ),
    ]
    .concat();
    let label = 0x900u32.to_le_bytes();
    let mut contents = record(b"CELL", 0, 0x900, &sub(b"EDID", &zstr("Cell")));
    contents.extend(group(label, 6, &group(label, 9, &refs)));
    let subblock = group(0i32.to_le_bytes(), 3, &contents);
    f.extend(group(*b"CELL", 0, &group(0i32.to_le_bytes(), 2, &subblock)));
    f
}

// ----------------------------------------------------------- scripts

fn nat(ret: &str, params: &[(&str, &str)]) -> Func {
    Func::new(ret).params(params).native()
}

fn event(code: &str) -> Func {
    Func::new("None")
        .locals(&[("::NoneVar", "None")])
        .code(code)
}

fn trace(text: &str) -> String {
    format!("CallStatic Debug Trace ::NoneVar \"{text}\" 0")
}

fn scripts() -> Vec<Script> {
    let b = ("b", "Bool");
    let f = ("f", "Float");
    let obj_prop = |s: Script, name: &str| {
        let var = format!("::{name}_var");
        s.var(&var, "ObjectReference", "none")
            .auto_prop(name, "ObjectReference", &var)
    };
    let lever = ["Target", "Hidden", "Parent"]
        .into_iter()
        .fold(Script::new("Lever").extends("ObjectReference"), obj_prop)
        .func(
            "",
            "OnActivate",
            event(
                "CallMethod Disable ::Target_var ::NoneVar false\n\
                 CallMethod Enable ::Hidden_var ::NoneVar false\n\
                 CallMethod Disable ::Parent_var ::NoneVar false",
            )
            .params(&[("a", "ObjectReference")]),
        );
    vec![
        Script::new("Form"),
        Script::new("ObjectReference")
            .extends("Form")
            .func("", "Enable", nat("None", &[b]))
            .func("", "Disable", nat("None", &[b]))
            .func(
                "",
                "SetPosition",
                nat("None", &[f, ("g", "Float"), ("h", "Float")]),
            )
            .func("", "MoveTo", nat("None", &[("t", "ObjectReference")]))
            .func("", "SetScale", nat("None", &[f])),
        Script::new("Actor").extends("ObjectReference"),
        Script::new("Debug").func(
            "",
            "Trace",
            nat("None", &[("s", "String"), ("i", "Int")]).global(),
        ),
        lever,
        Script::new("Mover").extends("ObjectReference").func(
            "",
            "OnActivate",
            event("CallMethod SetPosition self ::NoneVar 1.0 2.0 3.0")
                .params(&[("a", "ObjectReference")]),
        ),
        Script::new("CellWatch")
            .extends("ObjectReference")
            .var("::loads", "Int", "0")
            .func("", "OnInit", event(&trace("init")))
            .func("", "OnCellAttach", event(&trace("cell attach")))
            .func("", "OnCellDetach", event(&trace("cell detach")))
            .func("", "OnCellLoad", event(&trace("cell load")))
            .func("", "OnUnload", event(&trace("unload")))
            .func(
                "",
                "OnTriggerEnter",
                event(&trace("enter")).params(&[("a", "ObjectReference")]),
            )
            .func(
                "",
                "OnTriggerLeave",
                event(&trace("leave")).params(&[("a", "ObjectReference")]),
            )
            .func(
                "",
                "OnLoad",
                Func::new("None")
                    .locals(&[("::NoneVar", "None"), ("s", "String")])
                    .code(
                        "IAdd ::loads ::loads 1\nCast s ::loads\nStrCat s \"load \" s\n\
                         CallStatic Debug Trace ::NoneVar s 0",
                    ),
            ),
    ]
}

fn world() -> std::sync::Arc<World<'static>> {
    let bytes: &'static [u8] = Vec::leak(plugin());
    let info = PluginInfo::from_bytes("Game.esm", bytes).expect("info");
    let (order, report) = LoadOrder::build(vec![info], &["Game.esm".to_owned()]);
    assert!(report.is_clean(), "{report:?}");
    let plugin = Plugin::from_bytes(bytes).expect("plugin");
    std::sync::Arc::new(World::build(order, vec![plugin]).expect("world"))
}

fn runtime(log: GameLog) -> Runtime {
    let mut src = MemorySource::default();
    for s in scripts() {
        src.insert(s.name(), s.build());
    }
    let mut rt = Runtime::new(world(), src, log);
    rt.start_new_game().expect("startup");
    rt
}

// ------------------------------------------------------------- cells

fn cell_ref(id: u32, model: &str, x: f32, disabled: bool, parent: Option<u32>) -> CellRef {
    CellRef {
        id: gid(id),
        draw: Some(Draw {
            actor: None,
            model: model.to_owned(),
            transform: Transform {
                position: [x, 0.0, 0.0],
                rotation: [0.0, 0.0, 0.0],
                scale: 1.0,
            },
            emittance: None,
            alternate: None,
            water: None,
            still: false,
        }),
        light: None,
        enable_parent: parent.map(gid),
        initially_disabled: disabled,
        // Statics cannot be picked; the others can.
        pick: if model.contains("lever") {
            sky_game::pick::PickRole::Activate
        } else {
            sky_game::pick::PickRole::Occlude
        },
        base: None,
        teleport: None,
        door: false,
        activator: false,
        bench: false,
        object: None,
        level: None,
    }
}

/// The fixture cell as the loader would list it. The mover sits on the Y axis.
fn cell() -> Vec<CellRef> {
    let mut mover = cell_ref(MOVER, "meshes/lever2.nif", 0.0, false, None);
    if let Some(d) = mover.draw.as_mut() {
        d.transform.position = [0.0, 100.0, 0.0];
    }
    vec![
        cell_ref(LEVER, "meshes/lever.nif", 100.0, false, None),
        cell_ref(TARGET, "meshes/target.nif", 1000.0, false, None),
        cell_ref(HIDDEN, "meshes/hidden.nif", 1100.0, true, None),
        cell_ref(PARENT, "meshes/parent.nif", 1200.0, false, None),
        cell_ref(CHILD, "meshes/child.nif", 1300.0, false, Some(PARENT)),
        cell_ref(OPPOSITE, "meshes/opposite.nif", 1400.0, false, Some(PARENT)),
        cell_ref(WATCHED, "meshes/watched.nif", 1500.0, false, None),
        mover,
    ]
}

fn input() -> FrameInput {
    FrameInput {
        dt: Duration::from_millis(16),
        clock: SkyClock::new(8.0, 20.0),
        player: Vec3::ZERO,
        yaw: 0.0,
    }
}

fn scene() -> RecordingScene {
    RecordingScene {
        bounds: Some(Aabb {
            min: Vec3::splat(-5.0),
            max: Vec3::splat(5.0),
        }),
        ..RecordingScene::default()
    }
}

/// A host with the runtime running over the cell, settled.
fn started() -> (ScriptHost, RecordingScene, GameLog) {
    let log = GameLog::new(None).expect("log");
    let mut host = ScriptHost::new(HostConfig::default());
    host.set_runtime(runtime(log.clone()));
    let mut scene = scene();
    host.cell_loaded(CellKey::Interior, cell());
    settle(&mut host, &mut scene);
    (host, scene, log)
}

fn settle(host: &mut ScriptHost, scene: &mut RecordingScene) {
    for _ in 0..100 {
        let r = host.frame(scene, &input());
        if r.jobs_pending == 0 && r.ops == 0 {
            return;
        }
    }
    panic!("scripts did not settle");
}

fn shown(scene: &RecordingScene) -> Vec<String> {
    let mut v: Vec<String> = scene
        .instances
        .iter()
        .map(|i| {
            i.model
                .trim_start_matches("meshes/")
                .trim_end_matches(".nif")
                .to_owned()
        })
        .collect();
    v.sort();
    v
}

fn traces(host: &mut ScriptHost) -> Vec<String> {
    host.runtime_mut()
        .expect("runtime")
        .take_messages()
        .into_iter()
        .filter_map(|m| match m {
            Message::Trace { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

// ------------------------------------------------------------- tests

/// `OnCellLoad` goes out once every reference of the cell is in, after
/// their own load events.
#[test]
fn oncellload_is_sent_once_the_whole_cell_is_in() {
    let (mut host, mut scene, log) = started();
    let t = traces(&mut host);
    assert_eq!(t.iter().filter(|t| *t == "cell load").count(), 1, "{t:?}");
    let at = |s: &str| t.iter().position(|t| t == s).expect(s);
    assert!(at("cell attach") < at("cell load"), "{t:?}");
    assert!(at("load 1") < at("cell load"), "{t:?}");
    // Shown again: again.
    host.cell_unloaded(CellKey::Interior);
    settle(&mut host, &mut scene);
    host.cell_loaded(CellKey::Interior, cell());
    settle(&mut host, &mut scene);
    let t = traces(&mut host);
    assert_eq!(t.iter().filter(|t| *t == "cell load").count(), 1, "{t:?}");
    assert_eq!(log.summary().errors, 0, "{:?}", log.summary());
}

#[test]
fn visibility_comes_from_the_runtime_not_the_static_flag() {
    let (host, scene, log) = started();
    // `hidden` starts disabled; `opposite` follows its enabled parent the
    // other way, which the static flag cannot know.
    assert_eq!(
        shown(&scene),
        ["child", "lever", "lever2", "parent", "target", "watched"]
    );
    assert!(!host.is_shown(gid(HIDDEN)) && !host.is_shown(gid(OPPOSITE)));
    let stats = host.stats();
    // Only `opposite` differs from what the flags said.
    assert_eq!(stats.load_corrections, 1);
    assert_eq!(log.summary().errors, 0, "{:?}", log.summary());
}

#[test]
fn a_script_disabling_a_reference_hides_its_instance() {
    let (mut host, mut scene, log) = started();
    // The camera looks along +X at the lever.
    let hit = host
        .activate(Vec3::ZERO, Vec3::X, &scene)
        .expect("lever in reach");
    assert_eq!(hit.target, gid(LEVER));
    assert_eq!(hit.handlers, 1);
    settle(&mut host, &mut scene);
    // Target disabled; hidden enabled; parent disabled, so its child
    // follows and the opposite child appears.
    assert_eq!(
        shown(&scene),
        ["hidden", "lever", "lever2", "opposite", "watched"]
    );
    assert!(host.stats().script_changes >= 4);
    let changes = host.runtime().expect("runtime").enable_changes();
    assert_eq!(changes.references, 3);
    assert_eq!(log.summary().errors, 0, "{:?}", log.summary());
}

/// The AI follows the children of an enable parent too.
#[test]
fn a_parents_flip_is_a_change_of_its_children() {
    let (mut host, mut scene, _log) = started();
    host.activate(Vec3::ZERO, Vec3::X, &scene).expect("lever");
    let mut seen = Vec::new();
    for _ in 0..100 {
        host.frame(&mut scene, &input());
        seen.extend_from_slice(host.script_changes());
    }
    for id in [PARENT, CHILD, OPPOSITE] {
        assert!(seen.contains(&gid(id)), "{id:x} in {seen:?}");
    }
}

#[test]
fn a_script_moving_a_reference_moves_its_instance() {
    let (mut host, mut scene, _log) = started();
    let before = host.shown_transform(gid(MOVER)).expect("shown");
    assert_eq!(before.w_axis.truncate(), Vec3::new(0.0, 100.0, 0.0));
    let hit = host
        .activate(Vec3::ZERO, Vec3::Y, &scene)
        .expect("mover in reach");
    assert_eq!(hit.target, gid(MOVER));
    settle(&mut host, &mut scene);
    let after = host.shown_transform(gid(MOVER)).expect("shown");
    assert_eq!(after.w_axis.truncate(), Vec3::new(1.0, 2.0, 3.0));
    // One instance moved, none duplicated or lost.
    assert_eq!(scene.count("meshes/lever2.nif"), 1);
    assert_eq!(scene.instances.len(), 6);
}

#[test]
fn nothing_in_reach_activates_nothing() {
    let (mut host, scene, _log) = started();
    assert!(host.activate(Vec3::ZERO, Vec3::NEG_X, &scene).is_none());
    assert!(host.activate(Vec3::ZERO, Vec3::Z, &scene).is_none());
    assert_eq!(host.stats().activations, 0);
}

#[test]
fn a_cell_load_attaches_scripts_and_sends_events_then_unload_detaches_keeping_state() {
    let (mut host, mut scene, log) = started();
    // The watched reference was attached by the load, not at startup.
    assert_eq!(
        traces(&mut host),
        ["init", "cell attach", "load 1", "cell load"]
    );
    let stats = host.stats();
    assert_eq!(stats.refs_loaded, 8);
    assert!(stats.scripted_refs >= 2, "{stats:?}");

    host.cell_unloaded(CellKey::Interior);
    settle(&mut host, &mut scene);
    assert!(scene.instances.is_empty(), "instances left behind");
    assert_eq!(host.reference_count(), 0);
    assert_eq!(traces(&mut host), ["cell detach", "unload"]);
    assert_eq!(host.stats().refs_unloaded, 8);
    assert!(
        !host
            .runtime()
            .expect("runtime")
            .is_reference_loaded(gid(WATCHED))
    );

    // Back again: no second OnInit, the load counter kept its value.
    host.cell_loaded(CellKey::Interior, cell());
    settle(&mut host, &mut scene);
    assert_eq!(traces(&mut host), ["cell attach", "load 2", "cell load"]);
    assert_eq!(scene.instances.len(), 6);
    assert_eq!(log.summary().errors, 0, "{:?}", log.summary());
}

#[test]
fn a_cell_shown_before_the_runtime_is_reconciled_when_it_arrives() {
    let mut host = ScriptHost::new(HostConfig::default());
    let mut scene = scene();
    host.cell_loaded(CellKey::Interior, cell());
    host.frame(&mut scene, &input());
    // By the static flag: only the initially disabled one is missing.
    assert_eq!(scene.instances.len(), 7);
    assert!(host.is_shown(gid(OPPOSITE)));
    host.set_runtime(runtime(GameLog::new(None).expect("log")));
    settle(&mut host, &mut scene);
    assert_eq!(scene.instances.len(), 6);
    assert!(!host.is_shown(gid(OPPOSITE)));
    assert_eq!(
        traces(&mut host),
        ["init", "cell attach", "load 1", "cell load"]
    );
}

#[test]
fn cell_events_are_spread_over_frames_but_the_cell_shows_at_once() {
    // A zero budget still moves one reference per frame.
    let cfg = HostConfig {
        attach_budget: Duration::ZERO,
        ..HostConfig::default()
    };
    let mut host = ScriptHost::new(cfg);
    host.set_runtime(runtime(GameLog::new(None).expect("log")));
    let mut scene = scene();
    host.cell_loaded(CellKey::Interior, cell());
    let mut seen = Vec::new();
    let mut pending = Vec::new();
    for _ in 0..8 {
        let r = host.frame(&mut scene, &input());
        assert!(r.refs_processed <= 1, "{r:?}");
        seen.push(scene.instances.len());
        pending.push(r.jobs_pending);
    }
    // The cell shows complete in its first frame, as the runtime's state
    // says (the disabled reference stays hidden) ...
    assert!(seen.iter().all(|&n| n == 6), "{seen:?}");
    // ... while the events go out one reference per frame.
    assert_eq!(pending[0], 1, "the load is still queued");
    settle(&mut host, &mut scene);
    assert_eq!(scene.instances.len(), 6);
    assert_eq!(host.jobs_pending(), 0);
}

/// The cell's work goes through its references by their place in its
/// list: one carried off in the middle of it would shift the others.
#[test]
fn a_reference_carried_to_another_cell_leaves_the_others_their_load() {
    let cfg = HostConfig {
        attach_budget: Duration::ZERO,
        ..HostConfig::default()
    };
    let mut host = ScriptHost::new(cfg);
    host.set_runtime(runtime(GameLog::new(None).expect("log")));
    let mut scene = scene();
    let (from, to) = (CellKey::Grid((0, 0)), CellKey::Grid((1, 0)));
    host.cell_loaded(to, Vec::new());
    host.cell_loaded(from, cell());
    let mut carried = false;
    for _ in 0..60 {
        host.frame(&mut scene, &input());
        carried |= host.carry(gid(LEVER), to);
    }
    assert!(carried);
    let rt = host.runtime().expect("runtime");
    for r in cell() {
        assert!(rt.is_reference_loaded(r.id), "{:?}", r.id);
    }
    // It stays when the cell it came from goes, and goes with its own.
    host.cell_unloaded(from);
    settle(&mut host, &mut scene);
    assert_eq!(shown(&scene), ["lever"]);
    host.cell_unloaded(to);
    settle(&mut host, &mut scene);
    assert!(scene.instances.is_empty());
}

/// The same when a reference is taken into another cell in the middle of
/// the work, by a visit or by that cell's own list.
#[test]
fn a_reference_taken_mid_load_leaves_the_others_their_load() {
    let cfg = HostConfig {
        attach_budget: Duration::ZERO,
        ..HostConfig::default()
    };
    for visit in [true, false] {
        let mut host = ScriptHost::new(cfg);
        host.set_runtime(runtime(GameLog::new(None).expect("log")));
        let mut scene = scene();
        let (from, to) = (CellKey::Grid((0, 0)), CellKey::Grid((1, 0)));
        host.cell_loaded(to, Vec::new());
        let refs = cell();
        let first = refs[0].id;
        host.cell_loaded(from, refs);
        // Past the first reference's place.
        for _ in 0..2 {
            host.frame(&mut scene, &input());
        }
        let taken = cell().into_iter().find(|r| r.id == first).expect("first");
        if visit {
            assert!(host.visit(to, taken));
        } else {
            host.cell_loaded(to, vec![taken]);
        }
        settle(&mut host, &mut scene);
        let rt = host.runtime().expect("runtime");
        for r in cell() {
            assert!(rt.is_reference_loaded(r.id), "{:?} (visit {visit})", r.id);
        }
    }
}

#[test]
fn unloading_a_cell_whose_work_is_still_queued_drops_that_work() {
    let cfg = HostConfig {
        attach_budget: Duration::ZERO,
        ..HostConfig::default()
    };
    let mut host = ScriptHost::new(cfg);
    host.set_runtime(runtime(GameLog::new(None).expect("log")));
    let mut scene = scene();
    host.cell_loaded(CellKey::Interior, cell());
    host.frame(&mut scene, &input());
    host.frame(&mut scene, &input());
    host.cell_unloaded(CellKey::Interior);
    settle(&mut host, &mut scene);
    assert!(scene.instances.is_empty());
    // Only the references the runtime saw were unloaded in it.
    let s = host.stats();
    assert!(s.refs_loaded < 8, "{s:?}");
    assert!(
        !host
            .runtime()
            .expect("runtime")
            .is_reference_loaded(gid(MOVER))
    );
}

#[test]
fn the_game_clock_drives_the_runtime_globals() {
    let (mut host, mut scene, _log) = started();
    let mut clock = SkyClock::new(8.0, 20.0);
    // One real minute at 20 game seconds per second is 20 game minutes.
    for _ in 0..60 {
        clock.advance(1.0);
        host.frame(&mut scene, &FrameInput { clock, ..input() });
    }
    let rt = host.runtime().expect("runtime");
    let hour = rt.global(gid(GAME_HOUR)).expect("GameHour");
    assert!((hour - (8.0 + 20.0 / 60.0)).abs() < 0.01, "{hour}");
    assert_eq!(rt.global(gid(TIME_SCALE)), Some(20.0));
    let days = rt.global(gid(GAME_DAYS_PASSED)).expect("days");
    assert!((days - (8.0 + 20.0 / 60.0) / 24.0).abs() < 1e-3, "{days}");
}

#[test]
fn the_player_follows_the_camera() {
    let (mut host, mut scene, _log) = started();
    let input = FrameInput {
        player: Vec3::new(10.0, 20.0, 30.0),
        yaw: 0.0,
        ..input()
    };
    host.frame(&mut scene, &input);
    let rt = host.runtime().expect("runtime");
    let p = rt.placement(rt.player()).expect("player");
    assert_eq!(p.position, [10.0, 20.0, 30.0]);
    // Yaw 0 looks along +X, which is a compass heading of 90 degrees.
    assert!((p.angle[2] - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
}

// ----------------------------------------------------- physics feedback

#[test]
fn every_reference_reaches_the_scene_under_its_id() {
    let (_, scene, _) = started();
    assert!(scene.keyed.contains(&gid(LEVER).0));
    assert!(scene.keyed.contains(&gid(WATCHED).0));
    assert!(!scene.keyed.contains(&gid(HIDDEN).0), "disabled: not shown");
}

#[test]
fn trigger_events_reach_the_scripts_of_the_trigger() {
    let (mut host, mut scene, _) = started();
    traces(&mut host);
    let event = |entered, occupant| TriggerEvent {
        trigger: gid(WATCHED).0,
        occupant,
        entered,
    };
    assert_eq!(host.trigger_events(&[event(true, PLAYER)]), 1);
    settle(&mut host, &mut scene);
    assert_eq!(traces(&mut host), ["enter"]);
    assert_eq!(host.trigger_events(&[event(false, PLAYER)]), 1);
    settle(&mut host, &mut scene);
    assert_eq!(traces(&mut host), ["leave"]);
    // A trigger that is not loaded, or a reference with no handler.
    let gone = TriggerEvent {
        trigger: gid(0xFFF).0,
        occupant: PLAYER,
        entered: true,
    };
    assert_eq!(host.trigger_events(&[gone]), 0);
    let lever = TriggerEvent {
        trigger: gid(LEVER).0,
        ..event(true, PLAYER)
    };
    assert_eq!(host.trigger_events(&[lever]), 0);
}

#[test]
fn a_trigger_unloaded_with_the_player_inside_still_hears_them_leave() {
    let (mut host, mut scene, _) = started();
    traces(&mut host);
    let event = |entered| TriggerEvent {
        trigger: gid(WATCHED).0,
        occupant: PLAYER,
        entered,
    };
    assert_eq!(host.trigger_events(&[event(true)]), 1);
    settle(&mut host, &mut scene);
    assert_eq!(traces(&mut host), ["enter"]);
    host.cell_unloaded(CellKey::Interior);
    settle(&mut host, &mut scene);
    traces(&mut host);
    // The physics reports the leave after the cell is gone; a late enter
    // is dropped.
    assert_eq!(host.trigger_events(&[event(false)]), 1);
    settle(&mut host, &mut scene);
    assert_eq!(traces(&mut host), ["leave"]);
    assert_eq!(host.trigger_events(&[event(true)]), 0);
}

#[test]
fn an_entry_before_the_trigger_has_loaded_is_told_when_it_has() {
    let log = GameLog::new(None).expect("log");
    let mut host = ScriptHost::new(HostConfig::default());
    host.set_runtime(runtime(log));
    let mut scene = scene();
    host.cell_loaded(CellKey::Interior, cell());
    // The volume is sensed before the reference's load events went out.
    let enter = TriggerEvent {
        trigger: gid(WATCHED).0,
        occupant: gid(TARGET).0,
        entered: true,
    };
    assert_eq!(host.trigger_events(&[enter]), 0);
    settle(&mut host, &mut scene);
    traces(&mut host);
    assert_eq!(host.tick_triggers(0.0), 1);
    settle(&mut host, &mut scene);
    assert_eq!(traces(&mut host), ["enter"]);
}

#[test]
fn whoever_is_in_a_trigger_while_the_game_starts_is_told_once_it_has() {
    let mut host = ScriptHost::new(HostConfig::default());
    let mut scene = scene();
    host.cell_loaded(CellKey::Interior, cell());
    // The player starts inside; another passed through before the scripts
    // were there.
    let event = |entered, occupant| TriggerEvent {
        trigger: gid(WATCHED).0,
        occupant,
        entered,
    };
    let passed = gid(TARGET).0;
    let before = [
        event(true, PLAYER),
        event(true, passed),
        event(false, passed),
    ];
    assert_eq!(host.trigger_events(&before), 0);
    assert_eq!(host.tick_triggers(0.0), 0);
    host.set_runtime(runtime(GameLog::new(None).expect("log")));
    settle(&mut host, &mut scene);
    traces(&mut host);
    assert_eq!(host.tick_triggers(0.0), 1);
    settle(&mut host, &mut scene);
    assert_eq!(traces(&mut host), ["enter"]);
}

/// Of one who steps off before the rest of the cell is in, a loaded trigger
/// hears both; one a save has inside (`saved`) leaves, or a plate would stay
/// down for good.
#[test]
fn who_leaves_a_loaded_trigger_while_its_cell_loads_is_told() {
    for (saved, told) in [(false, &["enter", "leave"][..]), (true, &["leave"])] {
        let mut host = ScriptHost::new(HostConfig {
            attach_budget: Duration::ZERO,
            ..HostConfig::default()
        });
        let mut scene = scene();
        host.cell_loaded(CellKey::Interior, cell());
        let mut rt = runtime(GameLog::new(None).expect("log"));
        let player = rt.player();
        if saved {
            rt.send_trigger(gid(WATCHED), true, Some(player));
        }
        host.load_runtime(rt, None, true);
        while !host.runtime().unwrap().is_reference_loaded(gid(WATCHED)) {
            assert!(host.jobs_pending() > 0);
            host.frame(&mut scene, &input());
        }
        let event = |entered| TriggerEvent {
            trigger: gid(WATCHED).0,
            occupant: PLAYER,
            entered,
        };
        assert_eq!(host.trigger_events(&[event(true)]), 0);
        assert_eq!(host.tick_triggers(0.0), 0, "the cell is still loading");
        assert_eq!(host.trigger_events(&[event(false)]), told.len());
        settle(&mut host, &mut scene);
        let mut t = traces(&mut host);
        t.retain(|t| t == "enter" || t == "leave");
        assert_eq!(t, told);
        // Nobody is held as inside: the next to come enters.
        assert_eq!(host.trigger_events(&[event(true)]), 1);
    }
}

#[test]
fn a_simulated_reference_tells_the_runtime_where_it_is() {
    let (mut host, mut scene, _) = started();
    let at = Vec3::new(10.0, 20.0, 30.0);
    let update = PoseUpdate {
        key: gid(TARGET).0,
        draw: gid(TARGET).0,
        model: "meshes/target.nif".into(),
        transform: glam::Mat4::from_translation(at),
        position: at,
        rotation: glam::Quat::IDENTITY,
        asleep: true,
    };
    // Another part of a jointed instance (its rest, here) is not where the
    // reference is.
    let part = PoseUpdate {
        draw: sky_physics::world::draw_id(gid(TARGET).0, sky_physics::world::REST_PART),
        position: Vec3::ZERO,
        ..update.clone()
    };
    host.bodies_moved(&[update, part]);
    let rt = host.runtime().expect("runtime");
    assert_eq!(rt.position(gid(TARGET)), Some([10.0, 20.0, 30.0]));
    // Not a script change: nothing is re-shown or moved in the scene.
    let before = shown(&scene);
    settle(&mut host, &mut scene);
    assert_eq!(shown(&scene), before);
    // A reference the host does not know is ignored.
    host.bodies_moved(&[PoseUpdate {
        key: gid(0xFFF).0,
        ..PoseUpdate {
            key: 0,
            draw: 0,
            model: "meshes/x.nif".into(),
            transform: glam::Mat4::IDENTITY,
            position: Vec3::ZERO,
            rotation: glam::Quat::IDENTITY,
            asleep: true,
        }
    }]);
}

/// Writes and reads `save` and restores it into a fresh runtime, as the
/// viewer loads.
fn through_the_file(save: &sky_save::SaveGame, log: &GameLog) -> (Runtime, f64) {
    let w = world();
    let bytes = sky_save::write(save, w.load_order());
    let (back, report) = sky_save::read(&bytes, w.load_order()).expect("read");
    assert_eq!(report, sky_save::ReadReport::default());
    let mut src = MemorySource::default();
    for s in scripts() {
        src.insert(s.name(), s.build());
    }
    let mut rt = Runtime::new(w, src, log.clone());
    rt.restore(&back.runtime);
    (rt, back.info.game_days)
}

#[test]
fn loading_a_save_shows_the_saved_state_again() {
    let (mut host, mut scene, log) = started();
    let before = shown(&scene);
    let count = scene.instances.len();
    let (save, _) =
        sky_game::saves::capture(&mut host, None, Default::default(), "test", &|_| None)
            .expect("running");
    // After the save: the lever hides things and the physics pushes a body.
    host.activate(Vec3::ZERO, Vec3::X, &scene).expect("lever");
    settle(&mut host, &mut scene);
    assert_ne!(shown(&scene), before);
    let at = Vec3::new(10.0, 20.0, 30.0);
    host.bodies_moved(&[PoseUpdate {
        key: gid(WATCHED).0,
        draw: gid(WATCHED).0,
        model: "meshes/watched.nif".into(),
        transform: glam::Mat4::from_translation(at),
        position: at,
        rotation: glam::Quat::IDENTITY,
        asleep: true,
    }]);
    let (rt, days) = through_the_file(&save, &log);
    assert!(host.load_runtime(rt, Some(days), true).is_some());
    // The swap only queues the work: the frames after it show the
    // references again.
    assert_eq!(host.reshow_pending(), host.reference_ids().len());
    assert_ne!(shown(&scene), before, "nothing shown in the swap itself");
    settle(&mut host, &mut scene);
    assert_eq!(host.reshow_pending(), 0);
    assert_eq!(shown(&scene), before, "the saved visibility is back");
    assert_eq!(scene.instances.len(), count, "nothing duplicated or lost");
    let rt = host.runtime().expect("runtime");
    assert_eq!(rt.position(gid(WATCHED)), Some([1500.0, 0.0, 0.0]));
    assert!(!rt.is_disabled(gid(TARGET)));
    assert_eq!(log.summary().errors, 0, "{:?}", log.summary());
}

/// A save from before a beheading: the actor is drawn whole again
/// (its severed head, if a save has one, is cut again by the game).
#[test]
fn loading_a_save_draws_a_beheaded_actor_whole_again() {
    let log = GameLog::new(None).expect("log");
    let mut host = ScriptHost::new(HostConfig::default());
    host.set_runtime(runtime(log.clone()));
    let mut scene = scene();
    let mut refs = cell();
    let target = refs
        .iter_mut()
        .find(|r| r.id == gid(TARGET))
        .and_then(|r| r.draw.as_mut())
        .expect("target");
    target.actor = Some(std::sync::Arc::new(sky_render::ActorRecipe::default()));
    host.cell_loaded(CellKey::Interior, refs);
    settle(&mut host, &mut scene);
    let (save, _) =
        sky_game::saves::capture(&mut host, None, Default::default(), "test", &|_| None)
            .expect("running");
    assert!(host.behead(gid(TARGET)));
    assert!(host.is_beheaded(gid(TARGET)));
    settle(&mut host, &mut scene);
    let count = scene.instances.len();
    let (rt, days) = through_the_file(&save, &log);
    host.load_runtime(rt, Some(days), false);
    assert!(!host.is_beheaded(gid(TARGET)), "whole in the save");
    settle(&mut host, &mut scene);
    assert!(!host.is_beheaded(gid(TARGET)));
    assert_eq!(scene.instances.len(), count, "drawn again, once");
    assert!(
        scene
            .instances
            .iter()
            .any(|i| i.actor.as_ref().is_some_and(|a| !a.decapitated)),
        "drawn with its head"
    );
}

/// An actor given another look before the scene was handed the first is
/// drawn once, with the new one.
#[test]
fn a_look_changed_as_its_cell_is_shown_is_drawn_once() {
    let mut host = ScriptHost::new(HostConfig::default());
    host.set_runtime(runtime(GameLog::new(None).expect("log")));
    let mut scene = scene();
    let mut refs = cell();
    let target = refs.iter_mut().find(|r| r.id == gid(TARGET));
    let target = target.and_then(|r| r.draw.as_mut()).expect("target");
    target.actor = Some(Default::default());
    host.cell_loaded(CellKey::Interior, refs);
    let dressed = sky_render::ActorRecipe {
        weight: 0.75,
        ..Default::default()
    };
    host.set_look(gid(TARGET), std::sync::Arc::new(dressed));
    settle(&mut host, &mut scene);
    let drawn = scene.instances.iter().filter_map(|i| i.actor.as_ref());
    assert_eq!(drawn.map(|a| a.weight).collect::<Vec<_>>(), [0.75]);
}

/// The same of a head cut off as its cell is shown.
#[test]
fn a_head_cut_as_its_cell_is_shown_is_drawn_once() {
    let mut host = ScriptHost::new(HostConfig::default());
    host.set_runtime(runtime(GameLog::new(None).expect("log")));
    let mut scene = scene();
    let mut refs = cell();
    let target = refs.iter_mut().find(|r| r.id == gid(TARGET));
    let target = target.and_then(|r| r.draw.as_mut()).expect("target");
    target.actor = Some(Default::default());
    host.cell_loaded(CellKey::Interior, refs);
    assert!(host.behead(gid(TARGET)));
    settle(&mut host, &mut scene);
    let drawn = scene.instances.iter().filter_map(|i| i.actor.as_ref());
    assert_eq!(drawn.map(|a| a.decapitated).collect::<Vec<_>>(), [true]);
}

/// A head cut off a corpse is cut again wherever the actor is shown:
/// in the cell shown again after it was left, and after a save and a
/// load.
#[test]
fn a_beheaded_corpse_is_drawn_beheaded_again() {
    let log = GameLog::new(None).expect("log");
    let mut host = ScriptHost::new(HostConfig::default());
    host.set_runtime(runtime(log.clone()));
    let mut scene = scene();
    let with_actor = || {
        let mut refs = cell();
        let target = refs
            .iter_mut()
            .find(|r| r.id == gid(TARGET))
            .and_then(|r| r.draw.as_mut())
            .expect("target");
        target.actor = Some(std::sync::Arc::new(sky_render::ActorRecipe::default()));
        refs
    };
    let headless = |scene: &RecordingScene| {
        scene
            .instances
            .iter()
            .filter_map(|i| i.actor.as_ref())
            .any(|a| a.decapitated)
    };
    host.cell_loaded(CellKey::Interior, with_actor());
    settle(&mut host, &mut scene);
    assert!(host.behead(gid(TARGET)));
    settle(&mut host, &mut scene);
    assert!(headless(&scene), "drawn headless");
    host.runtime_mut()
        .expect("runtime")
        .kill_outright(gid(TARGET), None);
    // The cell is left and shown again: the corpse is headless.
    host.cell_unloaded(CellKey::Interior);
    settle(&mut host, &mut scene);
    host.cell_loaded(CellKey::Interior, with_actor());
    settle(&mut host, &mut scene);
    assert!(host.is_beheaded(gid(TARGET)), "headless in the new cell");
    assert!(headless(&scene));
    // A save and a load.
    let (save, _) =
        sky_game::saves::capture(&mut host, None, Default::default(), "test", &|_| None)
            .expect("running");
    let (rt, days) = through_the_file(&save, &log);
    host.load_runtime(rt, Some(days), false);
    settle(&mut host, &mut scene);
    assert!(host.is_beheaded(gid(TARGET)), "headless after the load");
    assert!(headless(&scene));
    assert_eq!(log.summary().errors, 0, "{:?}", log.summary());
}

/// A living actor thrown down is drawn fallen, as the ragdoll it falls
/// as, wherever the body is drawn: when it is thrown, when its cell is
/// shown again, after a load; and standing again when it gets up.
#[test]
fn a_living_ragdolled_actor_is_drawn_fallen() {
    let log = GameLog::new(None).expect("log");
    let mut host = ScriptHost::new(HostConfig::default());
    host.set_runtime(runtime(log.clone()));
    let mut scene = scene();
    let with_actor = || {
        let mut refs = cell();
        let target = refs
            .iter_mut()
            .find(|r| r.id == gid(TARGET))
            .and_then(|r| r.draw.as_mut())
            .expect("target");
        target.actor = Some(std::sync::Arc::new(sky_render::ActorRecipe::default()));
        refs
    };
    let drawn_fallen = |scene: &RecordingScene| {
        let mut all = scene.instances.iter().filter_map(|i| i.actor.as_ref());
        all.next().map(|a| a.dead)
    };
    host.cell_loaded(CellKey::Interior, with_actor());
    settle(&mut host, &mut scene);
    assert_eq!(drawn_fallen(&scene), Some(false), "standing");
    // Thrown down while shown.
    let rt = host.runtime_mut().expect("runtime");
    assert!(rt.ragdoll_actor(gid(TARGET), None));
    assert!(!rt.is_dead(gid(TARGET)), "alive, only down");
    settle(&mut host, &mut scene);
    assert_eq!(drawn_fallen(&scene), Some(true), "drawn fallen when thrown");
    // The cell is left and shown again while she lies.
    host.cell_unloaded(CellKey::Interior);
    settle(&mut host, &mut scene);
    host.cell_loaded(CellKey::Interior, with_actor());
    settle(&mut host, &mut scene);
    assert_eq!(drawn_fallen(&scene), Some(true), "fallen in the new cell");
    // She gets up.
    let rt = host.runtime_mut().expect("runtime");
    assert!(rt.end_ragdoll(gid(TARGET)).is_some());
    settle(&mut host, &mut scene);
    assert_eq!(drawn_fallen(&scene), Some(false), "standing again");
    assert_eq!(log.summary().errors, 0, "{:?}", log.summary());
}

#[test]
fn a_save_of_another_space_does_not_load_the_cells_shown_now() {
    let (mut host, mut scene, log) = started();
    let (save, _) =
        sky_game::saves::capture(&mut host, None, Default::default(), "test", &|_| None)
            .expect("running");
    // The cell is shown again (its work queued) when the load arrives;
    // the save is of another space, so the player is about to leave it.
    host.cell_unloaded(CellKey::Interior);
    host.cell_loaded(CellKey::Interior, cell());
    assert!(host.jobs_pending() > 0);
    let (rt, days) = through_the_file(&save, &log);
    host.load_runtime(rt, Some(days), false);
    assert!(
        host.reshow_pending() > 0,
        "shown again over the next frames"
    );
    assert_eq!(
        host.jobs_pending(),
        1,
        "and no other work for the old space"
    );
    settle(&mut host, &mut scene);
    let rt = host.runtime_mut().expect("runtime");
    assert!(!rt.is_reference_loaded(gid(LEVER)));
    assert!(!rt.is_reference_loaded(gid(WATCHED)));
    assert!(
        !traces(&mut host)
            .iter()
            .any(|t| t == "cell attach" || t.starts_with("load ")),
        "no OnLoad/OnCellAttach in the restored game"
    );
    // The arrival unloads the old space without touching the runtime's
    // references (they were never loaded there).
    host.cell_unloaded(CellKey::Interior);
    settle(&mut host, &mut scene);
    assert_eq!(log.summary().errors, 0, "{:?}", log.summary());
}

/// A critter's script sizes it a while after the host first had it.
#[test]
fn a_made_thing_is_shown_at_the_scale_a_script_gives_it_later() {
    use sky_world::testutil as fx;
    let mut src = MemorySource::default();
    for s in scripts() {
        src.insert(s.name(), s.build());
    }
    let world = fx::doors_world().expect("world");
    let mut rt = Runtime::new(world, src, GameLog::new(None).expect("log"));
    let me = rt.player();
    let made = rt.place_at(gid(fx::BOTTLE_BASE), me, 1).expect("placed");
    let inn = gid(fx::INN);
    rt.set_reference_location(made, [0.0; 3], [0.0; 3], inn);
    let mut host = ScriptHost::new(HostConfig::default());
    let mut scene = RecordingScene::default();
    host.set_runtime(rt);
    host.cell_loaded_in(CellKey::Interior, Some(inn), Vec::new());
    settle(&mut host, &mut scene);
    let size = |host: &ScriptHost| host.shown_transform(made).map(|m| m.x_axis.length());
    assert_eq!(size(&host), Some(1.0));
    let object = sky_papyrus::ObjRef::new(sky_runtime::form_handle(made), "ObjectReference");
    let rt = host.runtime_mut().expect("runtime");
    (rt.vm_mut()).call_method(object, "SetScale", vec![sky_papyrus::Value::Float(0.5)]);
    settle(&mut host, &mut scene);
    assert_eq!(size(&host), Some(0.5));
}

/// Something made at play goes with the cell it lies in: when its old cell
/// unloads it is kept by the loaded one it rolled into, and when a script
/// moves it to a cell that is not loaded it unloads (its scripts are told,
/// and it loads again with that cell).
#[test]
fn a_made_thing_that_changes_cells_is_kept_or_unloaded() {
    use sky_world::testutil as fx;
    let mut src = MemorySource::default();
    for s in scripts() {
        src.insert(s.name(), s.build());
    }
    let world = fx::doors_world().expect("world");
    let mut rt = Runtime::new(world, src, GameLog::new(None).expect("log"));
    let (inn, town, next) = (gid(fx::INN), gid(fx::TOWN_CELL), gid(fx::BROKEN_CELL));
    let (town_key, next_key) = (CellKey::Grid(fx::TOWN_GRID), CellKey::Grid(fx::BROKEN_GRID));
    let me = rt.player();
    let made = rt.place_at(gid(fx::BOTTLE_BASE), me, 1).expect("placed");
    // Just over the border between the two, then over it.
    let border = fx::BROKEN_GRID.0 as f32 * 4096.0;
    rt.set_reference_location(made, [border + 5.0, 9000.0, 0.0], [0.0; 3], next);
    let mut host = ScriptHost::new(HostConfig::default());
    let mut scene = RecordingScene::default();
    host.set_runtime(rt);
    host.cell_loaded_in(next_key, Some(next), Vec::new());
    host.cell_loaded_in(town_key, Some(town), Vec::new());
    settle(&mut host, &mut scene);
    let state = |host: &ScriptHost| {
        let rt = host.runtime().expect("runtime");
        (host.is_listed(made), rt.is_reference_loaded(made))
    };
    assert_eq!(state(&host), (true, true));
    let rt = host.runtime_mut().expect("runtime");
    rt.set_reference_placement(made, [border - 5.0, 9000.0, 0.0], [0.0; 3]);
    host.cell_unloaded(next_key);
    settle(&mut host, &mut scene);
    assert_eq!(state(&host), (true, true), "in the town now");

    let rt = host.runtime_mut().expect("runtime");
    let obj = |id| sky_papyrus::ObjRef::new(sky_runtime::form_handle(id), "ObjectReference");
    let to = vec![sky_papyrus::Value::Object(obj(gid(fx::INN_BOTTLE)))];
    rt.vm_mut().call_method(obj(made), "MoveTo", to);
    settle(&mut host, &mut scene);
    let rt = host.runtime().expect("runtime");
    assert_eq!(rt.loose_item(made).map(|l| l.cell), Some(inn));
    assert_eq!(state(&host), (false, false), "it left the loaded cells");
    host.cell_loaded_in(CellKey::Interior, Some(inn), Vec::new());
    settle(&mut host, &mut scene);
    assert_eq!(state(&host), (true, true), "it loads with the inn");
}

/// A body given another look is drawn with it where it lies, neither
/// taken out nor added again, and keeps the pose it was placed in.
#[test]
fn a_bodys_look_changes_where_it_lies() {
    let mut host = ScriptHost::new(HostConfig::default());
    host.set_runtime(runtime(GameLog::new(None).expect("log")));
    let mut scene = scene();
    let mut refs = cell();
    let target = refs.iter_mut().find(|r| r.id == gid(TARGET));
    let target = target.and_then(|r| r.draw.as_mut()).expect("target");
    let placed: std::sync::Arc<[_]> = [(glam::Vec3::ONE, glam::Quat::IDENTITY)].into();
    target.actor = Some(std::sync::Arc::new(sky_render::ActorRecipe {
        dead: true,
        placed_pose: Some(std::sync::Arc::clone(&placed)),
        ..Default::default()
    }));
    host.cell_loaded(CellKey::Interior, refs);
    let rt = host.runtime_mut().expect("runtime");
    assert!(rt.kill_outright(gid(TARGET), None));
    settle(&mut host, &mut scene);
    let (added, removed) = (scene.added, scene.removed);
    let bare = sky_render::ActorRecipe {
        weight: 0.75,
        ..Default::default()
    };
    host.set_look(gid(TARGET), std::sync::Arc::new(bare));
    settle(&mut host, &mut scene);
    assert_eq!((scene.added, scene.removed), (added, removed));
    let drawn: Vec<_> = scene
        .instances
        .iter()
        .filter_map(|i| i.actor.as_ref())
        .collect();
    assert_eq!(drawn.len(), 1);
    assert_eq!(drawn[0].weight, 0.75);
    assert!(drawn[0].dead && drawn[0].placed_pose.is_some());
}
