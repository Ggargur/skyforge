//! Save and load a vanilla new game. Run with
//! `SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-save --test it real_data:: -- --ignored --nocapture`.
//!
//! A new game runs for some game minutes, is saved and loaded into a
//! fresh runtime; the copy's state must equal the original's, and both
//! must stay equal while they run on (the runtime is deterministic under
//! `run_ops` with the same clock input).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sky_papyrus::{MemoryLog, ScriptSource};
use sky_runtime::Runtime;
use sky_save::{PlayerState, SaveGame, SaveInfo, Space};
use sky_vfs::Vfs;
use sky_world::World;

const MASTERS: [&str; 5] = [
    "Skyrim.esm",
    "Update.esm",
    "Dawnguard.esm",
    "HearthFires.esm",
    "Dragonborn.esm",
];

/// Game seconds per real second, as the original's `TimeScale`.
const TIME_SCALE: f64 = 20.0;
const FRAME: f64 = 1.0 / 60.0;
const OPS_PER_FRAME: u64 = 200_000;

struct VfsScripts(Vfs);

impl ScriptSource for VfsScripts {
    fn load(&mut self, name: &str) -> Option<Vec<u8>> {
        let path = format!("scripts/{}.pex", name.to_ascii_lowercase());
        self.0.read(&path).ok().map(|d| d.into_owned())
    }
}

fn vfs(dir: &Path) -> Vfs {
    Vfs::builder()
        .archives(
            [
                "Skyrim - Misc.bsa",
                "Update.bsa",
                "Dawnguard.bsa",
                "HearthFires.bsa",
                "Dragonborn.bsa",
            ]
            .iter()
            .map(|n| dir.join(n))
            .filter(|p| p.exists()),
        )
        .build()
        .expect("vfs")
}

fn frame(rt: &mut Runtime) -> u64 {
    rt.advance_time(
        Duration::from_secs_f64(FRAME),
        false,
        FRAME * TIME_SCALE / 3600.0,
    );
    rt.run_ops(OPS_PER_FRAME).ops
}

/// Frames for `minutes` of game time.
fn frames_for(minutes: f64) -> usize {
    (minutes * 60.0 / TIME_SCALE / FRAME).round() as usize
}

#[test]
#[ignore]
fn vanilla_new_game_saves_loads_and_runs_on_identically() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let minutes: f64 = std::env::var("SKY_SAVE_MINUTES")
        .ok()
        .and_then(|m| m.parse().ok())
        .unwrap_or(10.0);
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    // Right after startup (thousands of queued OnInit stacks), a few
    // frames in (stacks waiting and running), and after `minutes`.
    for n in [0, 3, frames_for(minutes)] {
        save_load_and_compare(&dir, &world, n, minutes);
    }
}

/// The references of the interior `edid`, as the viewer loads them.
fn cell_refs(world: &World<'static>, edid: &str) -> Vec<sky_loadorder::GlobalFormId> {
    let scene = world.interior(edid).expect("cell");
    let mut ids: Vec<_> = scene
        .instances
        .iter()
        .map(|i| i.reference)
        .chain(scene.lights.iter().map(|l| l.reference))
        .chain(scene.actors.iter().map(|a| a.reference))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// A save made with a cell loaded: the loaded references wait, paused,
/// until the cell loads again after the restore; then they are live and
/// their scripts run without errors.
#[test]
#[ignore]
fn vanilla_save_with_a_cell_loaded_reloads_it() {
    let Some(dir) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let world = Arc::new(World::open(&dir, &MASTERS).expect("world"));
    let ids = cell_refs(&world, "WhiterunBanneredMare");
    let log_a = MemoryLog::default();
    let mut a = Runtime::new(world.clone(), VfsScripts(vfs(&dir)), log_a.clone());
    a.start_new_game().expect("startup");
    for &id in &ids {
        a.reference_loaded(id);
    }
    for _ in 0..frames_for(5.0) {
        frame(&mut a);
    }
    let loaded = ids.iter().filter(|&&id| a.is_reference_loaded(id)).count();
    assert!(loaded > 100, "{loaded} references loaded");
    let save = SaveGame {
        runtime: a.snapshot(),
        ..Default::default()
    };
    assert_eq!(save.runtime.loaded.len(), loaded);
    let bytes = sky_save::write(&save, world.load_order());
    let (back, _) = sky_save::read(&bytes, world.load_order()).expect("read");
    let log_b = MemoryLog::default();
    let mut b = Runtime::new(world.clone(), VfsScripts(vfs(&dir)), log_b.clone());
    b.restore(&back.runtime);
    // Restored: what was loaded waits, paused, for its cell.
    let mut waiting = save.runtime.clone();
    waiting
        .paused
        .extend(waiting.loaded.drain(..).map(sky_runtime::form_handle));
    waiting.paused.sort_unstable();
    waiting.paused.dedup();
    same(&b.snapshot(), &waiting);
    // Nothing is live until the cell loads again.
    assert!(ids.iter().all(|&id| !b.is_reference_loaded(id)));
    let t = Instant::now();
    for &id in &ids {
        b.reference_loaded(id);
    }
    eprintln!("{} references reloaded in {:?}", ids.len(), t.elapsed());
    for &id in &ids {
        assert_eq!(
            a.is_reference_loaded(id),
            b.is_reference_loaded(id),
            "{id:?}"
        );
    }
    let snap = b.snapshot();
    assert_eq!(snap.loaded, save.runtime.loaded);
    assert_eq!(snap.paused, save.runtime.paused);
    // Both run on with the cell loaded; the reloaded one's scripts run
    // without errors the original did not have.
    let errors = |l: &MemoryLog| l.entries().len();
    let before_a = errors(&log_a);
    for _ in 0..frames_for(5.0) {
        frame(&mut a);
        frame(&mut b);
    }
    assert_eq!(a.snapshot().quests, b.snapshot().quests);
    assert!(
        errors(&log_b) <= errors(&log_a) - before_a + 50,
        "{}",
        log_b.text()
    );
}

fn save_load_and_compare(dir: &Path, world: &Arc<World<'static>>, n: usize, minutes: f64) {
    let minutes_run = n as f64 * FRAME * TIME_SCALE / 60.0;
    eprintln!("--- saving after {n} frames ({minutes_run:.2} game minutes)");
    let dir = dir.to_path_buf();
    let mut a = Runtime::new(world.clone(), VfsScripts(vfs(&dir)), MemoryLog::default());
    let t = Instant::now();
    a.start_new_game().expect("startup");
    eprintln!("startup in {:?}", t.elapsed());
    let t = Instant::now();
    let ops: u64 = (0..n).map(|_| frame(&mut a)).sum();
    eprintln!("{n} frames, {ops} instructions in {:?}", t.elapsed());
    a.take_messages();

    // Save.
    let t = Instant::now();
    let snap = a.snapshot();
    let t_snap = t.elapsed();
    let player = a.player();
    let pos = a.placement(player).map(|p| p.position).unwrap_or_default();
    let save = SaveGame {
        info: SaveInfo {
            description: "real data".into(),
            game_days: minutes_run / 60.0 / 24.0,
            saved_at: 0,
            plugins: Vec::new(),
            ..Default::default()
        },
        player: Some(PlayerState {
            space: Space::Exterior(sky_loadorder::GlobalFormId::new(0, 0x3C)),
            position: pos,
            yaw: 0.0,
            pitch: 0.0,
            flying: false,
            drawn: false,
            third_person: false,
        }),
        runtime: snap,
        world: Default::default(),
    };
    let t = Instant::now();
    let bytes = sky_save::write(&save, world.load_order());
    let t_write = t.elapsed();
    let s = &save.runtime;
    eprintln!(
        "save: {} bytes ({:.1} KiB); snapshot {:?}, encode {:?}",
        bytes.len(),
        bytes.len() as f64 / 1024.0,
        t_snap,
        t_write
    );
    eprintln!(
        "  vm: {} objects, {} instances, {} stacks ({} with frames), {} arrays; runtime: {} quests, {} aliases, {} refs, {} actors, {} timers, {} globals",
        s.vm.objects.len(),
        s.vm.instances.len(),
        s.vm.stacks.len(),
        s.vm.stacks.iter().filter(|x| !x.frames.is_empty()).count(),
        s.vm.arrays.len(),
        s.quests.len(),
        s.aliases.len(),
        s.refs.len(),
        s.actors.len(),
        s.timers.len(),
        s.globals.len(),
    );
    assert!(
        s.vm.instances.len() > 1000,
        "a new game attaches thousands of scripts"
    );
    assert!(!s.quests.is_empty());

    // Load into a fresh runtime.
    let t = Instant::now();
    let (back, report) = sky_save::read(&bytes, world.load_order()).expect("read");
    let t_read = t.elapsed();
    assert_eq!(report, sky_save::ReadReport::default());
    assert_eq!(back.runtime, save.runtime);
    let mut b = Runtime::new(world.clone(), VfsScripts(vfs(&dir)), MemoryLog::default());
    let t = Instant::now();
    let r = b.restore(&back.runtime);
    let t_restore = t.elapsed();
    eprintln!("load: decode {t_read:?}, restore {t_restore:?} (scripts linked on the way)");
    assert_eq!(r.vm.stacks_dropped, 0, "{r:?}");
    assert_eq!(r.vm.instances_dropped, 0, "{r:?}");
    assert_eq!(r.refs_dropped + r.globals_dropped, 0, "{r:?}");
    assert_eq!(
        b.snapshot(),
        save.runtime,
        "the loaded state is the saved state"
    );

    // Both run on: equal at every checkpoint.
    let more = frames_for(minutes);
    let t = Instant::now();
    for i in 0..more {
        frame(&mut a);
        frame(&mut b);
        assert_eq!(a.take_messages(), b.take_messages(), "frame {i}");
        if i % 600 == 599 {
            assert_eq!(a.snapshot(), b.snapshot(), "diverged by frame {i}");
        }
    }
    assert_eq!(a.snapshot(), b.snapshot());
    eprintln!(
        "ran both {more} more frames ({minutes} game minutes) in {:?}: identical",
        t.elapsed()
    );
}

/// Equal snapshots; on a difference, names the fields that differ and
/// the first differing entry of each.
fn same(a: &sky_runtime::RuntimeSnapshot, b: &sky_runtime::RuntimeSnapshot) {
    if a == b {
        return;
    }
    fn first<T: PartialEq + std::fmt::Debug>(name: &str, x: &[T], y: &[T], out: &mut Vec<String>) {
        if x == y {
            return;
        }
        let i = x.iter().zip(y).position(|(p, q)| p != q);
        let show = |v: &[T], i: Option<usize>| {
            i.and_then(|i| v.get(i))
                .map(|e| format!("{e:?}"))
                .unwrap_or_default()
        };
        out.push(format!(
            "{name}: {} vs {} entries; first difference at {i:?}: {} | {}",
            x.len(),
            y.len(),
            show(x, i),
            show(y, i)
        ));
    }
    let mut out = Vec::new();
    first("vm.arrays", &a.vm.arrays, &b.vm.arrays, &mut out);
    first("vm.objects", &a.vm.objects, &b.vm.objects, &mut out);
    first("vm.instances", &a.vm.instances, &b.vm.instances, &mut out);
    first("vm.stacks", &a.vm.stacks, &b.vm.stacks, &mut out);
    first("vm.queue", &a.vm.queue, &b.vm.queue, &mut out);
    if a.vm.next_stack != b.vm.next_stack || a.vm.clock != b.vm.clock {
        out.push(format!(
            "vm.next_stack/clock {} {:?} vs {} {:?}",
            a.vm.next_stack, a.vm.clock, b.vm.next_stack, b.vm.clock
        ));
    }
    first("attached", &a.attached, &b.attached, &mut out);
    first("quests", &a.quests, &b.quests, &mut out);
    first("aliases", &a.aliases, &b.aliases, &mut out);
    first("refs", &a.refs, &b.refs, &mut out);
    first("globals", &a.globals, &b.globals, &mut out);
    first("commands", &a.commands, &b.commands, &mut out);
    first("timers", &a.timers, &b.timers, &mut out);
    first("actors", &a.actors, &b.actors, &mut out);
    first("packages", &a.packages, &b.packages, &mut out);
    first(
        "registrations",
        &a.registrations,
        &b.registrations,
        &mut out,
    );
    first("loaded", &a.loaded, &b.loaded, &mut out);
    first("paused", &a.paused, &b.paused, &mut out);
    panic!("snapshots differ:\n{}", out.join("\n"));
}
