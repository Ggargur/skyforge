//! Whether a character can walk away from where walking left it: a
//! controller wandering at random among walls, corners and people, over
//! the real data.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it stuck_real:: -- --ignored --nocapture
//! ```

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{Vec2, Vec3};
use sky_game::adapt::EYE_HEIGHT;
use sky_game::exterior::{ExteriorStream, open_worldspace};
use sky_game::physics::{PhysicsSink, collision_layers, vfs_source};
use sky_game::sink::{RecordingScene, SceneSink};
use sky_game::stream::StreamConfig;
use sky_physics::{CollisionWorld, MoveInput, PLAYER, Player, PlayerConfig, STEP};

const THREADS: usize = 4;
/// Resting spots looked at in each place.
const SPOTS: usize = 150;

/// The collision around `near` in `name`: an interior, or a worldspace.
/// Also where to set out from there.
fn collision(data: &Path, name: &str, near: Option<Vec3>) -> (CollisionWorld, Vec3) {
    let mut scene = RecordingScene::default();
    let (mut w, from) = if let Some(at) = near {
        let grid = sky_world::grid_of(at.x, at.y);
        let setup = open_worldspace(data, None, None, name, grid).expect("the worldspace");
        let layers = collision_layers(&setup.world).unwrap_or_default();
        let mut w =
            CollisionWorld::with_layers(vfs_source(Arc::clone(&setup.vfs)), THREADS, layers);
        let mut stream = ExteriorStream::new(
            Arc::clone(&setup.world),
            setup.worldspace,
            StreamConfig::default(),
            THREADS,
        );
        let t = Instant::now();
        while !stream.ready_around(at, 1) {
            assert!(t.elapsed() < Duration::from_secs(120), "never loaded");
            let mut sink = PhysicsSink {
                scene: &mut scene,
                world: Some(&mut w),
            };
            stream.update(&mut sink, at, STEP);
            std::thread::sleep(Duration::from_millis(2));
        }
        (w, at)
    } else {
        let setup = sky_game::setup::load_cell(data, None, None, name).expect("the cell");
        let layers = collision_layers(&setup.world).unwrap_or_default();
        let mut w =
            CollisionWorld::with_layers(vfs_source(Arc::clone(&setup.vfs)), THREADS, layers);
        PhysicsSink {
            scene: &mut scene,
            world: Some(&mut w),
        }
        .add_instances(setup.instances.clone());
        (w, setup.spawn.position - Vec3::Z * EYE_HEIGHT)
    };
    w.set_focus(from);
    assert!(w.settle(Duration::from_secs(120)), "never settled");
    // A world with bodies shows its colliders to queries after a step.
    w.step();
    (w, from)
}

/// A number in 0..1, the same on every run.
fn roll(seed: &mut u64) -> f32 {
    *seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
    (*seed >> 40) as f32 / (1u64 << 24) as f32
}

fn towards(angle: f32, jump: bool) -> MoveInput {
    MoveInput {
        wish: Vec2::from_angle(angle),
        jump,
        ..MoveInput::default()
    }
}

/// How far the best of eight directions takes `p` over half a second.
/// `make` puts the character back at the spot for each.
fn way_out(w: &mut CollisionWorld, mut make: impl FnMut() -> Player) -> f32 {
    let mut best = 0.0f32;
    for i in 0..8 {
        let mut p = make();
        let from = p.feet();
        for _ in 0..30 {
            p.step(
                w,
                &towards(i as f32 * std::f32::consts::FRAC_PI_4, false),
                STEP,
            );
        }
        best = best.max(p.feet().distance(from));
        if best > 16.0 {
            break;
        }
    }
    best
}

struct Count {
    spots: usize,
    stuck: usize,
}

fn wander(w: &mut CollisionWorld, from: Vec3, mut seed: u64) -> Count {
    let cfg = PlayerConfig::default();
    let mut p = Player::new(cfg, from).with_capsule(PLAYER);
    w.set_actor(PLAYER, from, cfg.radius, cfg.height);
    for _ in 0..60 {
        p.step(w, &MoveInput::default(), STEP);
    }
    let mut count = Count { spots: 0, stuck: 0 };
    let mut people = 0;
    let mut floating = 0;
    let mut last = from;
    while count.spots < SPOTS {
        let angle = roll(&mut seed) * std::f32::consts::TAU;
        let jump = roll(&mut seed) < 0.15;
        let frames = 20 + (roll(&mut seed) * 120.0) as usize;
        for i in 0..frames {
            p.step(w, &towards(angle, jump && i == 0), STEP);
        }
        for _ in 0..30 {
            p.step(w, &MoveInput::default(), STEP);
        }
        let at = p.feet();
        if !p.grounded() {
            floating += 1;
        }
        w.step();
        // Someone comes to stand where it was before, to be walked into.
        if count.spots.is_multiple_of(10) && at.distance(last) > 3.0 * cfg.radius {
            people += 1;
            w.set_actor(1000 + people % 12, last, cfg.radius, cfg.height);
        }
        last = at;
        if at.z < from.z - 3000.0 {
            p.teleport(from);
            continue;
        }
        count.spots += 1;
        // Before a load: the controller that walked there, one way after
        // another. It stays where that takes it.
        let held = (0..8).all(|i| {
            for _ in 0..30 {
                p.step(
                    w,
                    &towards(i as f32 * std::f32::consts::FRAC_PI_4, false),
                    STEP,
                );
            }
            p.feet().distance(at) <= 16.0
        });
        // A fresh character there is what a load gives.
        let fresh = way_out(w, || Player::new(cfg, at).with_capsule(PLAYER));
        w.move_actor(PLAYER, at);
        if held || fresh <= 16.0 {
            count.stuck += 1;
            eprintln!("stuck at {at} (held {held}, after a load {fresh})");
            p.teleport(from);
        }
    }
    // Else there is no collision to walk on.
    assert!(floating * 10 < SPOTS, "{floating} rests off the ground");
    count
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_character_can_walk_away_from_where_walking_left_it() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let places: [(&str, &str, Option<Vec3>); 4] = [
        (
            "Whiterun's gate",
            "Tamriel",
            Some(Vec3::new(19190.0, -7000.0, -3570.0)),
        ),
        (
            "Riverwood",
            "Tamriel",
            Some(Vec3::new(19800.0, -46500.0, 0.0)),
        ),
        ("Helgen keep", "HelgenKeep01", None),
        ("Bleak Falls Barrow", "BleakFallsBarrow01", None),
    ];
    let mut stuck = 0;
    for (i, (label, name, near)) in places.into_iter().enumerate() {
        let t = Instant::now();
        let (mut w, from) = collision(&data, name, near);
        let loaded = t.elapsed();
        let c = wander(&mut w, from, 7 + i as u64);
        eprintln!(
            "{label}: {} of {} stuck (load {loaded:.1?}, walk {:.1?})",
            c.stuck,
            c.spots,
            t.elapsed() - loaded
        );
        stuck += c.stuck;
    }
    // A pocket among people and walls is one; a wedge is not.
    assert!(stuck <= 1, "{stuck} stuck");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn one_put_into_the_brazier_at_whiterun_walks_out() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    // Where the player was put to talk to the guard at the gate, inside
    // the brazier's mesh, with the guard closing the way it leaves.
    let at = Vec3::new(19190.15, -7139.22, -3591.4485);
    let guard = Vec3::new(19158.3, -7170.79, -3591.42);
    let cfg = PlayerConfig::default();
    let (mut w, _) = collision(&data, "Tamriel", Some(at));
    w.set_actor(9, guard, cfg.radius, cfg.height);
    let far = way_out(&mut w, || Player::new(cfg, at));
    assert!(far > 16.0, "held at {at}: {far}");
}
