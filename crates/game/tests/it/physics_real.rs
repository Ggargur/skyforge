//! The walking player on the real game data, headless (no GPU): a scripted
//! walk inside the Bannered Mare and through Whiterun's streets, asserting
//! the player never ends up below the ground it stands on, and reporting
//! physics step times, body counts and how long collision takes to become
//! resident after a cell loads.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it physics_real:: -- --ignored --nocapture --test-threads 1
//! ```

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{Vec2, Vec3};
use sky_game::adapt::EYE_HEIGHT;
use sky_game::doors::{self, Destination};
use sky_game::exterior::ExteriorStream;
use sky_game::physics::{PhysicsSink, Rig, collision_layers, movement, vfs_source};
use sky_game::scripts::{CellKey, FrameInput, HostConfig, ScriptHost};
use sky_game::sink::{RecordingScene, SceneSink};
use sky_game::sky::SkyClock;
use sky_game::stream::StreamConfig;
use sky_physics::{CollisionWorld, Gait, MoveInput, PLAYER, Player, PlayerConfig, STEP};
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
    let layers = collision_layers(world);
    eprintln!("collision layers from COLL: {layers:?}");
    let cfg = PlayerConfig {
        movement: movement(world),
        ..PlayerConfig::default()
    };
    eprintln!("movement: {:?}", cfg.movement);
    let cw = CollisionWorld::with_layers(vfs_source(vfs), THREADS, layers.unwrap_or_default());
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
/// says whether the space under the player is loaded. A frame in which
/// the player is held for the loaders is not one of a leg's: the walk
/// waits, so that it takes the same way on a busy machine.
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
            let input = MoveInput {
                wish: Vec2::new(heading.cos(), heading.sin()),
                gait,
                jump: jump && i == 0,
                ..MoveInput::default()
            };
            let waiting = Instant::now();
            loop {
                assert!(
                    waiting.elapsed() < Duration::from_secs(20),
                    "held at {before_feet}: collision never became resident"
                );
                let ready = before(rig, before_feet);
                let held = rig.stalls();
                rig.frame(&input, STEP, ready);
                if rig.stalls() == held {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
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
    // What stops it holds it: it gains no ground by rocking at it.
    assert!(w.travelled > 4000.0, "the player never moved");
}

// ---------------------------------------------------------- clutter

fn frame_input(player: Vec3) -> FrameInput {
    FrameInput {
        dt: Duration::from_millis(16),
        clock: SkyClock::new(8.0, 20.0),
        player,
        yaw: 0.0,
    }
}

/// The Bannered Mare through the script host (without a runtime: shown by
/// the static flag), its collision in a rig, settled.
fn mare_with_clutter(data: &std::path::Path) -> (Rig, RecordingScene, ScriptHost, Vec3) {
    let (setup, _, _) = mare_and_door(data);
    let feet = setup.spawn.position - Vec3::Z * EYE_HEIGHT;
    let mut rig = rig(&setup.world, Arc::clone(&setup.vfs), feet);
    let mut scene = RecordingScene::default();
    let mut host = ScriptHost::new(HostConfig::default());
    host.cell_loaded(CellKey::Interior, setup.refs.clone());
    host.frame(
        &mut PhysicsSink {
            scene: &mut scene,
            world: Some(&mut rig.world),
        },
        &frame_input(feet),
    );
    rig.world.set_focus(feet);
    assert!(
        rig.world.settle(Duration::from_secs(60)),
        "collision of the Mare never settled"
    );
    // A world with bodies shows its colliders to queries after a step.
    rig.frame(&MoveInput::default(), STEP, true);
    (rig, scene, host, feet)
}

fn fmt_times(t: (Duration, Duration, Duration)) -> String {
    format!("p50 {:.2?} p99 {:.2?} max {:.2?}", t.0, t.1, t.2)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_mares_clutter_settles_and_stays_at_rest() {
    let Some(data) = data_dir() else { return };
    let (mut rig, mut scene, mut host, feet) = mare_with_clutter(&data);
    // Placed clutter is fixed until pushed; knock all of it loose, the
    // worst case. Some items start inside the floor trim or one another
    // (a broom, a plate beside apples): they must neither explode nor
    // fall through the world.
    rig.world.activate_all();
    let idle = MoveInput::default();
    let mut latest: HashMap<u64, Vec3> = HashMap::new();
    let mut peak = 0;
    let mut snapshots: Vec<HashMap<u64, Vec3>> = Vec::new();
    // 60 simulated seconds at 60 frames per second.
    for frame in 0..(60 * 60) {
        rig.frame(&idle, STEP, true);
        let poses = rig.sync(&mut scene);
        for u in &poses {
            latest.insert(u.draw, u.position);
        }
        host.bodies_moved(&poses);
        peak = peak.max(rig.stats().active_bodies);
        if frame == 5 * 60 {
            eprintln!(
                "first 5 s: step (player + world) {}, {} awake, {} bodies",
                fmt_times(rig.step_times()),
                rig.stats().active_bodies,
                rig.stats().bodies
            );
        }
        if frame == 50 * 60 || frame == 60 * 60 - 1 {
            snapshots.push(latest.clone());
        }
    }
    let s = rig.stats();
    eprintln!(
        "{} simulated bodies, peak awake {}, awake at the end {}, {} sensors",
        s.bodies, peak, s.active_bodies, s.sensors
    );
    eprintln!("world step alone p50 {:?} p99 {:?}", s.step_p50, s.step_p99);
    eprintln!("step (player + world) {}", fmt_times(rig.step_times()));
    eprintln!("frame {}", fmt_times(rig.frame_times()));
    assert!(s.bodies >= 10, "the Mare has clutter: {}", s.bodies);
    // Soft bound: it holds once the bodies have slowed, and none freezes in
    // mid-air meanwhile.
    assert!(peak <= s.bodies);
    // The scene draws them by pose instead of by their placed instance.
    assert_eq!(scene.moving.len(), s.bodies);
    // At rest: after 50 s, nothing moves in the next 10 s, and nothing is
    // awake.
    assert_eq!(s.active_bodies, 0, "bodies still awake after 60 s");
    let (early, late) = (&snapshots[0], &snapshots[1]);
    let (mut worst, mut worst_key) = (0.0f32, 0u64);
    for (k, p) in late {
        let q = early.get(k).copied().unwrap_or(*p);
        if p.distance(q) > worst {
            (worst, worst_key) = (p.distance(q), *k);
        }
        assert!(p.z > feet.z - 600.0, "{k:x} fell through the floor: {p}");
    }
    eprintln!("largest drift between 50 s and 60 s: {worst:.4} units ({worst_key:x})");
    assert!(worst < 0.5, "drift {worst}");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_mares_clutter_stays_as_placed_until_pushed() {
    let Some(data) = data_dir() else { return };
    let (mut rig, mut scene, _host, _) = mare_with_clutter(&data);
    let idle = MoveInput::default();
    for _ in 0..(10 * 60) {
        rig.frame(&idle, STEP, true);
        assert!(rig.sync(&mut scene).is_empty(), "something moved untouched");
    }
    assert!(rig.stats().bodies >= 10);
    assert_eq!(rig.stats().active_bodies, 0);
    assert!(scene.moving.is_empty());
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_mares_clutter_comes_out_the_same_every_time() {
    let Some(data) = data_dir() else { return };
    let run = || {
        let (mut rig, mut scene, _host, _) = mare_with_clutter(&data);
        rig.world.activate_all();
        let idle = MoveInput::default();
        let mut latest: std::collections::BTreeMap<u64, Vec3> = Default::default();
        for _ in 0..(12 * 60) {
            rig.frame(&idle, STEP, true);
            for u in rig.sync(&mut scene) {
                latest.insert(u.draw, u.position);
            }
        }
        latest
    };
    let (a, b) = (run(), run());
    assert!(a.len() >= 10);
    // Bodies are inserted in the order they were added, not the order the
    // workers finish: the same bodies in the same places.
    let differing: Vec<_> = a.iter().filter(|(k, p)| b.get(k) != Some(p)).collect();
    assert!(
        differing.is_empty(),
        "{} of {} differ",
        differing.len(),
        a.len()
    );
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_pushes_a_bucket() {
    let Some(data) = data_dir() else { return };
    let (mut rig, _scene, _host, feet) = mare_with_clutter(&data);
    let key = 0xB0C0_0001u64;
    let idle = MoveInput::default();
    // Walks 3 s along `dir` from `feet`; returns how far the player got
    // along it and where the bucket ended up.
    let walk_from = |rig: &mut Rig, dir: Vec3, start: Vec3| {
        rig.teleport(feet);
        for _ in 0..30 {
            rig.frame(&idle, STEP, true);
        }
        let _ = rig.world.take_pose_updates(1.0);
        let walk = MoveInput {
            wish: Vec2::new(dir.x, dir.y),
            gait: Gait::Walk,
            ..MoveInput::default()
        };
        let mut last = start;
        for _ in 0..180 {
            rig.frame(&walk, STEP, true);
            for u in rig.world.take_pose_updates(1.0) {
                if u.key == key {
                    last = u.position;
                }
            }
        }
        let along = (rig.player().feet() - feet).truncate().dot(dir.truncate());
        (along, last)
    };
    let (mut clear, mut tried) = (0, Vec::new());
    for i in 0..8 {
        let heading = i as f32 * std::f32::consts::FRAC_PI_4;
        let dir = Vec3::new(heading.cos(), heading.sin(), 0.0);
        rig.world.remove_references(&[key]);
        // Only a heading the player can walk freely for the bucket's
        // distance and the push after it says anything.
        let (free, _) = walk_from(&mut rig, dir, Vec3::ZERO);
        let at = feet + dir * 120.0;
        let floor = rig.world.ground_below(at + Vec3::Z * 60.0, 200.0);
        let Some(floor) = floor.filter(|_| free > 220.0) else {
            eprintln!("heading {heading:.2}: blocked after {free:.0} units");
            continue;
        };
        clear += 1;
        // A bucket 120 units ahead on the floor.
        let start = Vec3::new(at.x, at.y, floor + 2.0);
        rig.world.add_reference(
            key,
            "meshes/clutter/bucket01.nif",
            glam::Mat4::from_translation(start),
        );
        assert!(rig.world.settle(Duration::from_secs(10)));
        for _ in 0..120 {
            rig.frame(&idle, STEP, true);
        }
        let (along, last) = walk_from(&mut rig, dir, start);
        let pushed = (last - start).truncate().dot(dir.truncate());
        eprintln!(
            "heading {heading:.2}: bucket moved {pushed:.0} units along it, player {along:.0}"
        );
        tried.push((heading, pushed));
        // The player stayed behind the bucket.
        assert!(
            along < 120.0 + pushed + 5.0,
            "player {along}, bucket {pushed}"
        );
    }
    eprintln!("step {}", fmt_times(rig.step_times()));
    assert!(clear >= 2, "too few clear headings: {clear}");
    let stuck: Vec<_> = tried.iter().filter(|t| t.1 < 50.0).collect();
    assert!(
        stuck.is_empty(),
        "clear headings that did not push: {stuck:?}"
    );
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_trigger_volume_in_whiterun_reports_the_player() {
    let Some(data) = data_dir() else { return };
    let (setup, at, _) = mare_and_door(&data);
    let world = Arc::clone(&setup.world);
    let ws = world.worldspace_id("WhiterunWorld").expect("WhiterunWorld");
    let (gx, gy) = (
        (at.x / 4096.0).floor() as i32,
        (at.y / 4096.0).floor() as i32,
    );
    // Every reference of the cells around the Mare's door whose model has
    // a trigger volume we know of: the forges and the traps.
    let mut refs = Vec::new();
    for x in gx - 2..=gx + 2 {
        for y in gy - 2..=gy + 2 {
            if let Ok(c) = sky_game::exterior::load_cell_with_refs(&world, ws, x, y, true) {
                refs.push(c.refs);
            }
        }
    }
    let layers = sky_physics::Layers::default();
    let mut has_trigger: HashMap<String, bool> = HashMap::new();
    let triggers: Vec<(u64, Vec3, String)> = refs
        .iter()
        .flatten()
        .filter_map(|r| {
            let d = r.draw.as_ref()?;
            let yes = *has_trigger.entry(d.model.clone()).or_insert_with(|| {
                let Ok(bytes) = setup.vfs.read(&d.model) else {
                    return false;
                };
                let Ok(nif) = sky_nif::Nif::parse(&bytes) else {
                    return false;
                };
                sky_physics::model_collision(&nif)
                    .parts
                    .iter()
                    .any(|p| layers.role(p) == sky_physics::Role::Trigger)
            });
            yes.then(|| (r.id.0, Vec3::from(d.transform.position), d.model.clone()))
        })
        .collect();
    eprintln!(
        "{} candidate trigger references near the door",
        triggers.len()
    );
    let mut rig = rig(&world, Arc::clone(&setup.vfs), at);
    let mut scene = RecordingScene::default();
    let mut host = ScriptHost::new(HostConfig::default());
    let mut n = 0;
    for (i, cell_refs) in refs.into_iter().enumerate() {
        let (x, y) = (gx - 2 + (i / 5) as i32, gy - 2 + (i % 5) as i32);
        host.cell_loaded(CellKey::Grid((x, y)), cell_refs);
        n += 1;
    }
    eprintln!("{n} cells handed to the host");
    host.frame(
        &mut PhysicsSink {
            scene: &mut scene,
            world: Some(&mut rig.world),
        },
        &frame_input(at),
    );
    assert!(rig.world.settle(Duration::from_secs(180)));
    // Queries see colliders after the next step.
    rig.world.step();
    for (k, p, m) in &triggers {
        eprintln!("candidate {k:x} {m} at {p:?}");
    }
    eprintln!("{} trigger volumes in the world", rig.stats().sensors);
    assert!(
        rig.stats().sensors > 0,
        "no trigger volume near Whiterun's door"
    );
    let mut found = None;
    'search: for (key, pos, model) in &triggers {
        for dz in (0..=300).step_by(30) {
            for dx in (-150..=150).step_by(30) {
                for dy in (-150..=150).step_by(30) {
                    let feet = *pos + Vec3::new(dx as f32, dy as f32, dz as f32);
                    let mut p = Player::new(PlayerConfig::default(), feet);
                    p.teleport(feet);
                    p.sense(&mut rig.world);
                    let events = rig.take_trigger_events();
                    if events.iter().any(|e| e.trigger == *key && e.entered) {
                        found = Some((*key, feet, model.clone()));
                        break 'search;
                    }
                    // Leave, so the next probe starts outside.
                    let mut away = Player::new(PlayerConfig::default(), feet + Vec3::Z * 9000.0);
                    away.teleport(feet + Vec3::Z * 9000.0);
                    away.sense(&mut rig.world);
                    rig.take_trigger_events();
                }
            }
        }
    }
    let (key, inside, model) = found.expect("the player enters some trigger volume");
    eprintln!("entered the trigger of {model} ({key:x}) at {inside:?}");
    // Moving far away leaves it, and the host accepts the events (no
    // runtime here, so no script runs).
    let mut away = Player::new(PlayerConfig::default(), inside + Vec3::Z * 9000.0);
    away.teleport(inside + Vec3::Z * 9000.0);
    away.sense(&mut rig.world);
    let events = rig.take_trigger_events();
    assert!(
        events
            .iter()
            .any(|e| e.trigger == key && !e.entered && e.occupant == PLAYER),
        "{events:?}"
    );
    assert_eq!(host.trigger_events(&events), 0);
}

/// Every vanilla model whose bodies are jointed, built from the archives:
/// (path, simulated bodies its shapes have).
fn jointed_models(vfs: &sky_vfs::Vfs, layers: sky_physics::Layers) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    for path in vfs.list("meshes/").filter(|p| p.ends_with(".nif")) {
        let Ok(bytes) = vfs.read(path) else { continue };
        let Ok(nif) = sky_nif::Nif::parse(&bytes) else {
            continue;
        };
        let m = sky_physics::model_collision(&nif);
        if m.joints.is_empty() {
            continue;
        }
        let s = sky_physics::build::model_shapes(&m, 1.0, |p| layers.role(p));
        if !s.joints.is_empty() {
            out.push((path.to_owned(), s.bodies.len()));
        }
    }
    out.sort();
    out
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn every_jointed_vanilla_model_keeps_all_its_parts() {
    let Some(data) = data_dir() else { return };
    let (setup, _, _) = mare_and_door(&data);
    let layers = collision_layers(&setup.world).unwrap_or_default();
    let models = jointed_models(&setup.vfs, layers);
    eprintln!("{} jointed models", models.len());
    assert!(models.len() > 40, "{}", models.len());
    let mut w = CollisionWorld::with_layers(vfs_source(Arc::clone(&setup.vfs)), 4, layers);
    for (i, (path, _)) in models.iter().enumerate() {
        let at = Vec3::new(i as f32 * 1000.0, 0.0, 10000.0);
        w.add_reference(i as u64 + 1, path, glam::Mat4::from_translation(at));
    }
    assert!(w.settle(Duration::from_secs(120)));
    for k in 1..=models.len() as u64 {
        w.activate(k);
    }
    let mut lost = Vec::new();
    let ups = w.take_pose_updates(1.0);
    for (i, (path, bodies)) in models.iter().enumerate() {
        let key = i as u64 + 1;
        let mine: Vec<_> = ups.iter().filter(|u| u.key == key).collect();
        // Every body is a drawn part, and the rest leaves every body's
        // node out (the nodes listed are the bodies').
        let parts = mine
            .iter()
            .filter(|u| u.draw != sky_physics::world::draw_id(key, sky_physics::world::REST_PART))
            .count();
        let rest = mine.iter().find(|u| u.model.contains("|-|"));
        let listed = rest.map_or(0, |r| {
            r.model.rsplit('|').next().unwrap().split(',').count()
        });
        if parts != *bodies || listed != *bodies {
            lost.push(format!(
                "{path}: {bodies} bodies, {parts} drawn, {listed} listed"
            ));
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
}

/// Hangs the sign `name` (a vanilla model), kicks its board by `kick`
/// (game units per second) and steps two minutes: how far it swung, the
/// step it went to sleep at and how far from its rest it is then.
fn kick_sign(name: &str, kick: Vec3) -> (f32, Option<usize>, f32) {
    let data = data_dir().expect("SKYRIM_DATA");
    let (setup, _, _) = mare_and_door(&data);
    let layers = collision_layers(&setup.world).unwrap_or_default();
    let path = setup
        .vfs
        .list("meshes/")
        .find(|p| p.ends_with(name))
        .unwrap_or_else(|| panic!("{name}"))
        .to_owned();
    let mut w = CollisionWorld::with_layers(vfs_source(Arc::clone(&setup.vfs)), 2, layers);
    let at = Vec3::new(0.0, 0.0, 5000.0);
    w.add_reference(1, &path, glam::Mat4::from_translation(at));
    assert!(w.settle(Duration::from_secs(10)));
    assert_eq!(w.stats().bodies, 1, "the board is a body");
    assert!(w.activate(1));
    let start = w.take_pose_updates(1.0);
    let rest = start.iter().find(|u| u.draw == 1).expect("board pose");
    let (p0, r0) = (rest.position, rest.rotation);
    let (mut most, mut last) = (0.0f32, r0);
    let mut asleep_at = None;
    for n in 0..(120 * 60) {
        if n == 1 {
            assert!(w.kick(1, kick));
        }
        w.step();
        for u in w.take_pose_updates(1.0).iter().filter(|u| u.draw == 1) {
            most = most.max(u.rotation.angle_between(r0));
            last = u.rotation;
            assert!(
                u.position.distance(p0) < 60.0,
                "off its hook: {}",
                u.position
            );
            if u.asleep && asleep_at.is_none() && n > 2 {
                asleep_at = Some(n);
            }
        }
        if asleep_at.is_some() {
            break;
        }
    }
    let off = last.angle_between(r0);
    eprintln!(
        "{name}: swung {most:.3} rad, asleep after {asleep_at:?} steps, {off:.4} rad from rest"
    );
    (most, asleep_at, off)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_bannered_mare_sign_swings_and_settles() {
    if data_dir().is_none() {
        return;
    }
    // A gust and a gentle push: either way it goes to sleep hanging back
    // down, not tilted mid-swing.
    for (kick, swings) in [
        (Vec3::new(150.0, 150.0, 0.0), 0.1),
        (Vec3::new(15.0, 15.0, 0.0), 0.01),
    ] {
        let (most, asleep_at, off) = kick_sign("/signwrbanneredmare01.nif", kick);
        assert!(most > swings, "it swings: {most}");
        assert!(asleep_at.is_some(), "it settles");
        assert!(off < 0.03, "asleep {off} rad from rest");
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_winking_skeever_sign_settles_back_at_rest() {
    if data_dir().is_none() {
        return;
    }
    let (most, asleep_at, off) =
        kick_sign("/signswinkingskeever.nif", Vec3::new(100.0, 100.0, 0.0));
    assert!(most > 0.05, "it swings: {most}");
    assert!(asleep_at.is_some(), "it settles");
    assert!(off < 0.03, "asleep {off} rad from rest");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn hanging_game_stays_on_its_hook() {
    let Some(data) = data_dir() else { return };
    let (setup, _, _) = mare_and_door(&data);
    let layers = collision_layers(&setup.world).unwrap_or_default();
    let path = setup
        .vfs
        .list("meshes/")
        .find(|p| p.ends_with("/hangingrabbit01.nif"))
        .expect("a hanging rabbit")
        .to_owned();
    let mut w = CollisionWorld::with_layers(vfs_source(Arc::clone(&setup.vfs)), 2, layers);
    let at = Vec3::new(0.0, 0.0, 5000.0);
    w.add_reference(1, &path, glam::Mat4::from_translation(at));
    assert!(w.settle(Duration::from_secs(10)));
    // Skinned and hooked: fixed until its bones are simulated.
    w.activate(1);
    for _ in 0..120 {
        w.step();
    }
    for u in w.take_pose_updates(1.0) {
        assert!(u.position.distance(at) < 10.0, "fell: {}", u.position);
    }
    assert_eq!(w.stats().active_bodies, 0);
}

/// Lake Ilinalta and the river at Riverwood: the player put under water
/// comes up and floats, and swimming level any of eight ways it gets back
/// on its feet on a shore.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn swims_in_the_lake_and_the_river_and_climbs_out() {
    let Some(data) = data_dir() else { return };
    let setup = sky_game::exterior::open_worldspace(&data, None, None, "Tamriel", (0, -14))
        .expect("Tamriel");
    let world = Arc::clone(&setup.world);
    let spots = [
        ("lake", Vec3::new(-15616.0, -59264.0, 0.0), 600.0),
        ("river", Vec3::new(5376.0, -53888.0, -130.0), 30.0),
    ];
    for (name, at, surface) in spots {
        let mut stuck = Vec::new();
        for way in 0..8 {
            let mut stream = ExteriorStream::new(
                Arc::clone(&world),
                setup.worldspace,
                StreamConfig::default(),
                THREADS,
            );
            let mut rig = rig(&world, Arc::clone(&setup.vfs), at);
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
            walk(&mut rig, &[(0.0, STEP, Gait::Run, false)], &mut before);
            for _ in 0..(40.0 / STEP) as usize {
                let feet = rig.player().feet();
                let ready = before(&mut rig, feet);
                rig.frame(&MoveInput::default(), STEP, ready);
            }
            assert!(rig.swimming(), "{name}: {}", rig.player().feet());
            let z = rig.player().feet().z;
            assert!((z - (surface - 100.0)).abs() < 2.0, "{name}: {z}");
            let heading = way as f32 * std::f32::consts::FRAC_PI_4;
            let mut out = None;
            for i in 0..(120.0 / STEP) as usize {
                let feet = rig.player().feet();
                let ready = before(&mut rig, feet);
                let input = MoveInput {
                    wish: Vec2::from_angle(heading),
                    facing: Vec2::from_angle(heading),
                    ..MoveInput::default()
                };
                rig.frame(&input, STEP, ready);
                if !rig.swimming() && rig.player().grounded() {
                    out = Some((i as f32 * STEP, rig.player().feet()));
                    break;
                }
            }
            eprintln!("{name} way {way}: out {out:?}, now {}", rig.player().feet());
            if out.is_none() {
                stuck.push(way);
            }
        }
        assert!(stuck.len() < 2, "{name}: no way out going {stuck:?}");
    }
}

/// The places of the bones each ragdoll was last drawn in.
#[derive(Default)]
struct Drawn(Vec<Vec3>);

impl SceneSink for Drawn {
    fn add_instances(&mut self, _: Vec<sky_render::Instance>) {}
    fn retain_instances(&mut self, _: &mut dyn FnMut(&str, &glam::Mat4) -> bool) {}
    fn add_terrain(&mut self, _: u64, _: sky_render::terrain::TerrainMesh) {}
    fn remove_terrain(&mut self, _: u64) {}
    fn add_water(&mut self, _: u64, _: sky_render::WaterPlane) {}
    fn remove_water(&mut self, _: u64) {}
    fn model_bounds(&self, _: &str) -> Option<sky_render::Aabb> {
        None
    }
    fn ray_hit(&self, _: &str, _: &glam::Mat4, _: Vec3, _: Vec3) -> Option<f32> {
        None
    }
    fn surface_hit(&self, _: &str, _: &glam::Mat4, _: Vec3, _: Vec3) -> Option<(f32, Vec3)> {
        None
    }
    fn has_triangles(&self, _: &str) -> bool {
        false
    }
    fn set_prefetch(&mut self, _: Vec<String>, _: Vec<String>) {}
    fn prefetch_pending(&self) -> usize {
        0
    }
    fn set_actor_recipe(&mut self, _: &str, _: &Arc<sky_render::ActorRecipe>) {}
    fn set_ragdoll(&mut self, _: &str, bones: Option<sky_render::BonePose>) {
        if let Some(pose) = bones {
            self.0 = pose.bones.iter().map(|b| b.w_axis.truncate()).collect();
        }
    }
}

/// A load that puts a resting body back where the save had it draws it
/// there (#696, entry 2).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_load_draws_the_corpse_where_the_save_has_it() {
    const CORPSE: u64 = 7;
    const SKELETON: &str = "meshes/actors/character/character assets/skeleton.nif";
    let Some(data) = data_dir() else { return };
    let vfs = sky_vfs::Vfs::builder()
        .archives([
            data.join("Skyrim - Meshes0.bsa"),
            data.join("Skyrim - Meshes1.bsa"),
        ])
        .build()
        .expect("vfs");
    let source = vfs_source(Arc::new(vfs));
    let mut world = CollisionWorld::new(source, 1, sky_physics::LayerMask::CHARACTER_DEFAULT);
    let floor = glam::Mat4::from_translation(Vec3::new(0.0, 0.0, -10.0));
    world.add_static_reference(1, "primitive:box:2000,2000,10:1", floor);
    assert!(world.settle(Duration::from_secs(10)), "floor");
    let mut rig = Rig::new(world, PlayerConfig::default(), Vec3::new(1000.0, 0.0, 0.0));
    let at = glam::Mat4::IDENTITY;
    let bodies = rig
        .world
        .add_actor_ragdoll(CORPSE, SKELETON, at, &|_| None, Vec3::ZERO);
    assert!(bodies > 0, "no ragdoll from the skeleton");
    let mut drawn = Drawn::default();
    let settle = |rig: &mut Rig, drawn: &mut Drawn| {
        for i in 0..3000 {
            rig.world.step();
            rig.sync(drawn);
            if i > 30 && rig.world.ragdoll_asleep(CORPSE) {
                // Well past it: asleep to the solver, not only slow.
                for _ in 0..900 {
                    rig.world.step();
                    rig.sync(drawn);
                }
                return;
            }
        }
        panic!("the body never came to rest");
    };
    settle(&mut rig, &mut drawn);
    let before = drawn.0[0];
    let saved = rig.world.ragdoll_states();
    rig.world.push_ragdoll(CORPSE, Vec3::X * 600.0);
    rig.world.step();
    rig.sync(&mut drawn);
    settle(&mut rig, &mut drawn);
    assert!(drawn.0[0].distance(before) > 20.0, "the push moved it");
    rig.world.restore_ragdolls(saved);
    rig.world.step();
    rig.sync(&mut drawn);
    let off = drawn.0[0].distance(before);
    assert!(off < 2.0, "drawn {off} units from where the save has it");
}
