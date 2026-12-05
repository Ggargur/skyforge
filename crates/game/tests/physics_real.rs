//! The walking player on the real game data, headless (no GPU): a scripted
//! walk inside the Bannered Mare and through Whiterun's streets, asserting
//! the player never ends up below the ground it stands on, and reporting
//! physics step times, body counts and how long collision takes to become
//! resident after a cell loads.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game --release \
//!     --test physics_real -- --ignored --nocapture --test-threads 1
//! ```

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{Vec2, Vec3};
use sky_game::adapt::EYE_HEIGHT;
use sky_game::doors::{self, Destination};
use sky_game::exterior::ExteriorStream;
use sky_game::physics::{PhysicsSink, Rig, character_layers, movement, vfs_source};
use sky_game::sink::{RecordingScene, SceneSink};
use sky_game::stream::StreamConfig;
use sky_physics::{CollisionWorld, Gait, LayerMask, MoveInput, PlayerConfig, STEP};
use sky_world::World;

const THREADS: usize = 4;

fn data_dir() -> Option<PathBuf> {
    let d = std::env::var_os("SKYRIM_DATA").map(PathBuf::from);
    if d.is_none() {
        eprintln!("SKYRIM_DATA not set; skipping");
    }
    d
}

fn rig(world: &World<'_>, vfs: Arc<sky_vfs::Vfs>, feet: Vec3) -> Rig {
    let layers = character_layers(world);
    eprintln!("character layers from COLL: {layers:?}");
    let cfg = PlayerConfig {
        movement: movement(world),
        ..PlayerConfig::default()
    };
    eprintln!("movement: {:?}", cfg.movement);
    let cw = CollisionWorld::new(
        vfs_source(vfs),
        THREADS,
        layers.unwrap_or(LayerMask::CHARACTER_DEFAULT),
    );
    Rig::new(cw, cfg, feet)
}

/// One leg of a scripted walk: heading (radians), seconds, gait, jump at
/// the start.
type Leg = (f32, f32, Gait, bool);

struct Walk {
    frames: usize,
    lowest_z: f32,
    travelled: f32,
    airborne_frames: usize,
}

/// Runs the legs at 60 frames per second of game time (as fast as the
/// machine goes; the loaders run meanwhile). `before` streams cells and
/// says whether the space under the player is loaded.
fn walk(rig: &mut Rig, legs: &[Leg], mut before: impl FnMut(&mut Rig, Vec3) -> bool) -> Walk {
    let mut out = Walk {
        frames: 0,
        lowest_z: f32::MAX,
        travelled: 0.0,
        airborne_frames: 0,
    };
    // Wait (in real time) for the collision to arrive before the legs.
    let t = Instant::now();
    while rig.is_held() && t.elapsed() < Duration::from_secs(20) {
        let feet = rig.player().feet();
        let ready = before(rig, feet);
        rig.frame(&MoveInput::default(), STEP, ready);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(!rig.is_held(), "collision never became resident");
    for &(heading, secs, gait, jump) in legs {
        let n = (secs / STEP).round() as usize;
        for i in 0..n {
            let before_feet = rig.player().feet();
            let ready = before(rig, before_feet);
            let input = MoveInput {
                wish: Vec2::new(heading.cos(), heading.sin()),
                gait,
                jump: jump && i == 0,
            };
            rig.frame(&input, STEP, ready);
            let feet = rig.player().feet();
            out.frames += 1;
            out.lowest_z = out.lowest_z.min(feet.z);
            out.travelled += (feet - before_feet).truncate().length();
            if !rig.player().grounded() {
                out.airborne_frames += 1;
            }
        }
    }
    out
}

fn report(name: &str, rig: &Rig, w: &Walk, start: Vec3) {
    eprintln!("=== {name} ===");
    eprintln!(
        "{} frames, walked {:.0} units, lowest feet z {:.1} (start {:.1}), airborne {} frames, lowest below ground {:.2}, end {:?}",
        w.frames,
        w.travelled,
        w.lowest_z,
        start.z,
        w.airborne_frames,
        rig.lowest_below_ground(),
        rig.player().feet()
    );
    eprintln!("{}", rig.report());
}

/// The Bannered Mare's door out to Whiterun: (inside spawn, outside
/// arrival position, arrival heading as stored).
fn mare_and_door(data: &std::path::Path) -> (sky_game::setup::CellSetup, Vec3, f32) {
    let setup =
        sky_game::setup::load_cell(data, None, None, "WhiterunBanneredMare").expect("load cell");
    let ws = setup
        .world
        .worldspace_id("WhiterunWorld")
        .expect("WhiterunWorld");
    let link = setup
        .refs
        .iter()
        .filter_map(|r| r.teleport)
        .find(|l| {
            matches!(
                doors::destination(&setup.world, l.door, l.position),
                Some(Destination::Exterior { world, .. }) if world == ws
            )
        })
        .expect("a door to Whiterun");
    let heading = std::f32::consts::FRAC_PI_2 - link.rotation[2];
    (setup, Vec3::from(link.position), heading)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn walks_the_bannered_mare_without_falling_through() {
    let Some(data) = data_dir() else { return };
    let (setup, _, _) = mare_and_door(&data);
    let feet = setup.spawn.position - Vec3::Z * EYE_HEIGHT;
    let mut rig = rig(&setup.world, Arc::clone(&setup.vfs), feet);
    let mut scene = RecordingScene::default();
    let loaded = Instant::now();
    PhysicsSink {
        scene: &mut scene,
        world: Some(&mut rig.world),
    }
    .add_instances(setup.instances.clone());
    let yaw = setup.spawn.yaw;
    // Around the common room: forward, left, back, right, and a jump.
    let legs: Vec<Leg> = vec![
        (yaw, 2.0, Gait::Walk, false),
        (yaw + 1.57, 2.0, Gait::Run, false),
        (yaw + std::f32::consts::PI, 2.0, Gait::Run, true),
        (yaw - 1.57, 2.0, Gait::Run, false),
        (yaw + 0.8, 3.0, Gait::Sprint, true),
        (yaw - 2.4, 3.0, Gait::Run, false),
    ];
    let w = walk(&mut rig, &legs, |_, _| true);
    eprintln!(
        "interior: {} instances added; collision resident {:.2?} after the load",
        setup.instances.len(),
        rig.waits().first().copied().unwrap_or_default()
    );
    let _ = loaded;
    report("Bannered Mare", &rig, &w, feet);
    assert!(rig.lowest_below_ground() > -2.0, "sank into the floor");
    // The common room floor is the lowest floor the walk can reach; the
    // feet stay within a storey of the spawn marker.
    assert!(w.lowest_z > feet.z - 200.0, "fell through the floor");
    assert!(w.travelled > 300.0, "the player never moved");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn walks_whiterun_streets_without_falling_through() {
    let Some(data) = data_dir() else { return };
    let (setup, at, heading) = mare_and_door(&data);
    let world = Arc::clone(&setup.world);
    let ws = world.worldspace_id("WhiterunWorld").expect("WhiterunWorld");
    let mut stream = ExteriorStream::new(Arc::clone(&world), ws, StreamConfig::default(), THREADS);
    let mut rig = rig(&world, Arc::clone(&setup.vfs), at);
    let mut scene = RecordingScene::default();
    // Cells handed to the scene, and when the collision of each batch was
    // all in.
    let mut batch_started: Option<Instant> = None;
    let mut cell_waits: Vec<Duration> = Vec::new();
    let mut before = |rig: &mut Rig, feet: Vec3| {
        let changed = stream.update(
            &mut PhysicsSink {
                scene: &mut scene,
                world: Some(&mut rig.world),
            },
            feet,
            STEP,
        );
        if changed && batch_started.is_none() {
            batch_started = Some(Instant::now());
        }
        let s = rig.world.stats();
        if let Some(t) = batch_started
            && s.waiting == 0
            && s.models_pending == 0
        {
            cell_waits.push(t.elapsed());
            batch_started = None;
        }
        stream.ready_around(feet, 0)
    };
    // Away from the Mare's door into the plains district and back, with
    // jumps and a sprint.
    let legs: Vec<Leg> = vec![
        (heading, 3.0, Gait::Run, false),
        (heading + 1.57, 4.0, Gait::Run, false),
        (heading + 0.5, 4.0, Gait::Sprint, true),
        (heading - 1.57, 4.0, Gait::Run, false),
        (heading + std::f32::consts::PI, 6.0, Gait::Run, true),
        (heading + 2.0, 5.0, Gait::Sprint, false),
        (heading - 0.8, 5.0, Gait::Run, true),
    ];
    let w = walk(&mut rig, &legs, &mut before);
    report("Whiterun", &rig, &w, at);
    let mut sorted = cell_waits.clone();
    sorted.sort_unstable();
    eprintln!(
        "streamed cell batches to collision resident: {} batches, p50 {:?} max {:?}",
        sorted.len(),
        sorted.get(sorted.len() / 2),
        sorted.last()
    );
    assert!(rig.lowest_below_ground() > -2.0, "sank into the ground");
    assert!(w.lowest_z > at.z - 1500.0, "fell through the world");
    assert!(w.travelled > 1000.0, "the player never moved");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn walks_the_tundra_outside_whiterun_without_falling_through() {
    let Some(data) = data_dir() else { return };
    let setup = sky_game::exterior::open_worldspace(&data, None, None, "Tamriel", (4, -3))
        .expect("open Tamriel");
    let world = Arc::clone(&setup.world);
    let mut stream = ExteriorStream::new(
        Arc::clone(&world),
        setup.worldspace,
        StreamConfig::default(),
        THREADS,
    );
    let start = setup.spawn.position;
    let mut rig = rig(&world, Arc::clone(&setup.vfs), start);
    let mut scene = RecordingScene::default();
    let mut before = |rig: &mut Rig, feet: Vec3| {
        stream.update(
            &mut PhysicsSink {
                scene: &mut scene,
                world: Some(&mut rig.world),
            },
            feet,
            STEP,
        );
        stream.ready_around(feet, 0)
    };
    // Across the tundra: a long run east, a sprint north, jumps.
    let legs: Vec<Leg> = vec![
        (0.0, 10.0, Gait::Run, false),
        (1.57, 10.0, Gait::Sprint, true),
        (3.0, 10.0, Gait::Run, true),
        (-1.2, 10.0, Gait::Run, false),
    ];
    let w = walk(&mut rig, &legs, &mut before);
    report("Tamriel (4, -3)", &rig, &w, start);
    assert!(rig.lowest_below_ground() > -2.0, "sank into the ground");
    assert!(w.travelled > 5000.0, "the player never moved");
}
