//! Scripts in the game loop over the real game data, headless (no GPU):
//! Whiterun's exterior and the Bannered Mare run for a number of frames
//! with scripts on, then report startup time, script time per frame,
//! error counts and how many references scripts enabled or disabled.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game --release \
//!     --test scripts_real -- --ignored --nocapture
//! ```
//!
//! `SKY_FRAMES` sets the number of frames (default 600, one frame every
//! 16 ms of real time so the cell loaders get time to work).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_game::boot::{GameLog, report, spawn_boot};
use sky_game::exterior::{ExteriorStream, open_worldspace};
use sky_game::scripts::{CellKey, FrameInput, HostConfig, ScriptHost, percentile};
use sky_game::sink::RecordingScene;
use sky_game::sky::SkyClock;
use sky_game::stream::StreamConfig;
use sky_vfs::Vfs;
use sky_world::World;

const FRAME: Duration = Duration::from_millis(16);

fn data_dir() -> Option<PathBuf> {
    let d = std::env::var_os("SKYRIM_DATA").map(PathBuf::from);
    if d.is_none() {
        eprintln!("SKYRIM_DATA not set; skipping");
    }
    d
}

fn frames() -> usize {
    std::env::var("SKY_FRAMES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(600)
}

struct Outcome {
    startup: Option<Duration>,
    times: Vec<Duration>,
    streamed: Vec<Duration>,
}

/// Runs `frames` frames: the runtime boots on a worker like in the viewer
/// and is handed to the host when ready; `cells` streams cells for the
/// camera at the position of frame `i`.
fn drive(
    world: Arc<World<'static>>,
    vfs: Arc<Vfs>,
    host: &mut ScriptHost,
    log: &GameLog,
    scene: &mut RecordingScene,
    mut cells: impl FnMut(&mut ScriptHost, &mut RecordingScene, usize, f32) -> Vec3,
) -> Outcome {
    let boot = spawn_boot(world, vfs, log.clone());
    let mut boot = Some(boot);
    let mut out = Outcome {
        startup: None,
        times: Vec::new(),
        streamed: Vec::new(),
    };
    let mut clock = SkyClock::new(8.0, 20.0);
    for i in 0..frames() {
        let t = Instant::now();
        let dt = FRAME.as_secs_f32();
        if let Some(rx) = &boot
            && let Ok(r) = rx.try_recv()
        {
            let b = r.expect("script startup");
            eprintln!("startup: {:.2?} {:?}", b.elapsed, b.report);
            out.startup = Some(b.elapsed);
            host.set_runtime(b.runtime);
            boot = None;
        }
        let tc = Instant::now();
        let cam = cells(host, scene, i, dt);
        let cells_time = tc.elapsed();
        clock.advance(dt);
        let r = host.frame(
            scene,
            &FrameInput {
                dt: FRAME,
                clock,
                player: cam,
                yaw: 0.0,
            },
        );
        if r.elapsed > Duration::from_millis(5) {
            eprintln!("slow frame {i}: {r:?}");
        }
        if host.is_running() {
            out.times.push(r.elapsed);
            out.streamed.push(r.elapsed + cells_time);
        }
        if let Some(left) = FRAME.checked_sub(t.elapsed()) {
            std::thread::sleep(left);
        }
    }
    out
}

fn print(name: &str, host: &ScriptHost, log: &GameLog, o: &Outcome, scene: &RecordingScene) {
    let pct = |v: &[Duration]| {
        let mut s = v.to_vec();
        s.sort_unstable();
        (
            percentile(&s, 50.0),
            percentile(&s, 99.0),
            s.last().copied().unwrap_or_default(),
        )
    };
    let (p50, p99, max) = pct(&o.times);
    let (q50, q99, qmax) = pct(&o.streamed);
    eprintln!("=== {name} ===");
    eprintln!(
        "startup {:?}; {} frames with scripts running",
        o.startup,
        o.times.len()
    );
    eprintln!("script time per frame: p50 {p50:?} p99 {p99:?} max {max:?}");
    eprintln!("with cell streaming:   p50 {q50:?} p99 {q99:?} max {qmax:?}");
    eprintln!(
        "scene holds {} instances ({} added, {} removed over the run)",
        scene.instances.len(),
        scene.added,
        scene.removed
    );
    eprintln!("{}", report(host, log));
    let sum = log.summary();
    eprintln!("errors {} warnings {}", sum.errors, sum.warnings);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn whiterun_exterior_runs_scripts_headless() {
    let Some(data) = data_dir() else { return };
    let setup = open_worldspace(&data, None, None, "Tamriel", (4, -3)).expect("open Tamriel");
    let log = GameLog::new(None).expect("log");
    let mut host = ScriptHost::new(HostConfig::default());
    let mut scene = RecordingScene::default();
    let mut stream = ExteriorStream::with_refs(
        setup.world.clone(),
        setup.worldspace,
        StreamConfig::default(),
        4,
        true,
    );
    let n = frames();
    let spawn = setup.spawn.position;
    let o = drive(
        setup.world.clone(),
        setup.vfs.clone(),
        &mut host,
        &log,
        &mut scene,
        |host, scene, i, dt| {
            // Stand still for the first half, then fly east fast enough to
            // load and unload cells.
            let flown = i.saturating_sub(n / 2) as f32;
            let cam = spawn + Vec3::X * (flown * 100.0);
            stream.update_scripted(scene, host, cam, dt);
            cam
        },
    );
    print("Whiterun exterior", &host, &log, &o, &scene);
    assert!(o.startup.is_some(), "scripts never started");
    assert!(host.stats().cells_loaded > 0);
    assert!(host.stats().scripts_attached > 0, "no scripts attached");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn bannered_mare_runs_scripts_headless() {
    let Some(data) = data_dir() else { return };
    let setup = sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare")
        .expect("load cell");
    let log = GameLog::new(None).expect("log");
    let mut host = ScriptHost::new(HostConfig::default());
    let mut scene = RecordingScene::default();
    host.cell_loaded(CellKey::Interior, setup.refs.clone());
    let cam = setup.spawn.position;
    let o = drive(
        setup.world.clone(),
        setup.vfs.clone(),
        &mut host,
        &log,
        &mut scene,
        |_, _, _, _| cam,
    );
    print("WhiterunBanneredMare", &host, &log, &o, &scene);
    assert!(o.startup.is_some(), "scripts never started");
    assert!(host.stats().refs_loaded > 0);
}
