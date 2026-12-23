//! Standing still in a shake must not stop a character where it would have
//! walked on, nor make it stutter: walks from many places and headings over
//! the game's collision, each done with the hold and without it.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it shake_real:: -- --ignored --nocapture
//! ```

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{Vec2, Vec3};
use sky_game::exterior::ExteriorStream;
use sky_game::physics::{PhysicsSink, collision_layers, movement, vfs_source};
use sky_game::setup::{CellSetup, assemble_interior};
use sky_game::sink::RecordingScene;
use sky_game::stream::StreamConfig;
use sky_game::water::WaterOptions;
use sky_physics::{CollisionWorld, Gait, MoveInput, Player, PlayerConfig, STEP};
use sky_world::World;

const HEADINGS: usize = 24;

fn config(world: &World<'_>) -> PlayerConfig {
    PlayerConfig {
        movement: movement(world),
        ..PlayerConfig::default()
    }
}

fn collision(world: &World<'_>, vfs: Arc<sky_vfs::Vfs>) -> CollisionWorld {
    CollisionWorld::with_layers(
        vfs_source(vfs),
        4,
        collision_layers(world).unwrap_or_default(),
    )
}

/// The load order and the archives, opened once for every place of a test:
/// nothing here writes to them.
type Game = (Arc<World<'static>>, Arc<sky_vfs::Vfs>);

fn game(data: &Path) -> Game {
    let setup = sky_game::setup::load_cell(data, None, None, "WhiterunBanneredMare").expect("load");
    (setup.world, setup.vfs)
}

/// The collision around `at` in a worldspace.
fn outside((world, vfs): &Game, worldspace: &str, at: Vec3) -> (CollisionWorld, PlayerConfig) {
    let ws = world.worldspace_id(worldspace).expect("worldspace");
    let mut stream = ExteriorStream::new(Arc::clone(world), ws, StreamConfig::default(), 4);
    let mut cw = collision(world, Arc::clone(vfs));
    let mut scene = RecordingScene::default();
    let t = Instant::now();
    loop {
        stream.update(
            &mut PhysicsSink {
                scene: &mut scene,
                world: Some(&mut cw),
            },
            at,
            STEP,
        );
        let settled = cw.settle(Duration::from_secs(1));
        if settled && stream.ready_around(at, 1) {
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(120), "no collision");
        std::thread::sleep(Duration::from_millis(2));
    }
    cw.step();
    (cw, config(world))
}

/// The collision of an interior cell.
fn inside((world, vfs): &Game, cell: &str) -> (CollisionWorld, PlayerConfig) {
    let id = world.interior_id(cell).expect("cell");
    let data = assemble_interior(world, id, WaterOptions::default()).expect("load cell");
    let setup = CellSetup::from_interior(Arc::clone(world), Arc::clone(vfs), data, Duration::ZERO);
    let mut cw = collision(world, Arc::clone(vfs));
    let mut scene = RecordingScene::default();
    sky_game::sink::SceneSink::add_instances(
        &mut PhysicsSink {
            scene: &mut scene,
            world: Some(&mut cw),
        },
        setup.instances,
    );
    assert!(cw.settle(Duration::from_secs(120)), "no collision");
    // A step puts what was loaded where the queries see it.
    cw.step();
    (cw, config(world))
}

/// A run of `secs` from `start` at `heading`: where the feet are at each
/// step.
fn track(
    cw: &mut CollisionWorld,
    cfg: &PlayerConfig,
    start: Vec3,
    heading: f32,
    secs: f32,
    hold: bool,
) -> Vec<Vec3> {
    let mut p = Player::new(*cfg, start);
    p.set_shake_hold(hold);
    for _ in 0..30 {
        p.step(cw, &MoveInput::default(), STEP);
    }
    let input = MoveInput {
        wish: Vec2::new(heading.cos(), heading.sin()),
        gait: Gait::Run,
        ..MoveInput::default()
    };
    (0..(secs / STEP) as usize)
        .map(|_| {
            p.step(cw, &input, STEP);
            p.feet()
        })
        .collect()
}

/// The same run: where it ends.
fn run(
    cw: &mut CollisionWorld,
    cfg: &PlayerConfig,
    start: Vec3,
    heading: f32,
    secs: f32,
    hold: bool,
) -> Vec3 {
    let feet = track(cw, cfg, start, heading, secs, hold);
    feet[feet.len() - 1]
}

/// Walks every heading from `starts` (each with a heading of its own, where
/// a hold once cut a walk short) and from where those walks end (which
/// is up against things), and says how many the hold cut short.
fn compare(
    name: &str,
    (mut cw, cfg): (CollisionWorld, PlayerConfig),
    starts: &[(Vec3, f32)],
) -> (usize, usize) {
    let headings: Vec<f32> = (0..HEADINGS)
        .map(|i| i as f32 * std::f32::consts::TAU / HEADINGS as f32)
        .collect();
    for &(s, h) in starts {
        let free = run(&mut cw, &cfg, s, h, 2.5, false).distance(s);
        let held = run(&mut cw, &cfg, s, h, 2.5, true).distance(s);
        println!("{name}: {s} heading {h:.2}: free {free:.0}, held {held:.0}");
        assert!(held >= free - 20.0, "{name}: {s} heading {h} cut short");
    }
    let mut all: Vec<Vec3> = starts.iter().map(|s| s.0).collect();
    for &(s, _) in starts {
        for &h in headings.iter().step_by(8) {
            all.push(run(&mut cw, &cfg, s, h, 2.5, false));
        }
    }
    let (mut walks, mut worse, mut better, mut moved) = (0, 0, 0, 0.0);
    for &s in &all {
        for &h in &headings {
            let free = run(&mut cw, &cfg, s, h, 2.5, false);
            let held = run(&mut cw, &cfg, s, h, 2.5, true);
            let (free, held) = (free.distance(s), held.distance(s));
            walks += 1;
            moved += free;
            if held < free - 20.0 {
                worse += 1;
                println!("{name}: {s} heading {h:.2}: free {free:.0}, held {held:.0}");
            }
            better += usize::from(held > free + 20.0);
        }
    }
    println!(
        "{name}: {walks} walks, {worse} cut short by the hold, {better} further with it, \
         {:.0} units a walk",
        moved / walks as f32
    );
    (walks, worse)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn holding_a_shake_stops_nobody_who_would_walk_on() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let v = Vec3::new;
    let game = &game(&data);
    // Each place has a collision world of its own, so they are walked at once.
    let results: Vec<(usize, usize)> = std::thread::scope(|s| {
        let places = [
            s.spawn(move || {
                compare(
                    "Bannered Mare",
                    inside(game, "WhiterunBanneredMare"),
                    &[(v(-470.27, -1011.73, 70.53), 0.39)],
                )
            }),
            s.spawn(move || {
                compare(
                    "Bleak Falls Barrow",
                    inside(game, "BleakFallsBarrow01"),
                    &[
                        (v(6053.4, -3644.3, -1773.8), 9.66),
                        (v(7648.4, -6625.2, -2310.7), 18.99),
                    ],
                )
            }),
            s.spawn(move || {
                compare(
                    "Whiterun",
                    outside(game, "WhiterunWorld", v(26771.8, 2270.2, -1618.9)),
                    &[
                        (v(26771.8, 2270.2, -1618.9), 4.41),
                        (v(26184.9, 1528.1, -1728.8), 3.94),
                    ],
                )
            }),
            s.spawn(move || {
                compare(
                    "Riverwood",
                    outside(game, "Tamriel", v(18653.6, -47343.2, -139.9)),
                    &[(v(18653.6, -47343.2, -139.9), 0.46)],
                )
            }),
            s.spawn(move || {
                compare(
                    "hills",
                    outside(game, "Tamriel", v(18240.3, -9853.5, -4614.8)),
                    &[(v(18240.3, -9853.5, -4614.8), 5.05)],
                )
            }),
        ];
        places
            .into_iter()
            .map(|p| p.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    });
    let walks: usize = results.iter().map(|r| r.0).sum();
    let worse: usize = results.iter().map(|r| r.1).sum();
    assert!(worse * 100 <= walks, "{worse} of {walks} walks cut short");
}

/// Slow ways round things, blocked most of the way (review of #325): the
/// feet go on as smoothly as without the hold, rather than stand and jump.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn holding_a_shake_does_not_make_a_slow_way_round_stutter() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let v = Vec3::new;
    let places = [
        ("Riverwood", v(17641.9, -47097.1, -143.2), 6.0),
        ("hills", v(18855.6, -9649.1, -4519.7), 5.0),
    ];
    let game = game(&data);
    let mut wrong = Vec::new();
    for (name, start, sixteenths) in places {
        let (mut cw, cfg) = outside(&game, "Tamriel", start);
        let heading = sixteenths * std::f32::consts::TAU / 16.0;
        let [on, off] = [true, false].map(|hold| {
            let feet = track(&mut cw, &cfg, start, heading, 3.0, hold);
            // Moving from 10 units/s until under 4, as the animations have it.
            let (mut moving, mut changes, mut still) = (true, 0, 0);
            for w in feet.windows(2) {
                let speed = (w[1] - w[0]).truncate().length() / STEP;
                still += usize::from(speed < 1.0);
                if speed > 10.0 && !moving || speed < 4.0 && moving {
                    moving = !moving;
                    changes += 1;
                }
            }
            (changes, still)
        });
        println!("{name}: (stops and goes, steps at rest) {on:?}, {off:?} without the hold");
        if on.0 > off.0 + 4 || on.1 > off.1 + 18 {
            wrong.push(format!("{name}: {on:?}, {off:?} without the hold"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}
