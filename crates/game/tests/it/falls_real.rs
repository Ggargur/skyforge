//! Falls in the real towns: `SKYRIM_DATA=... cargo test -p sky-game
//! --test it falls_real:: -- --ignored --nocapture`

use std::path::Path;

use glam::Vec3;
use sky_game::adapt::EYE_HEIGHT;
use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::combat::Difficulty;
use sky_game::exterior::open_worldspace;
use sky_game::session::{Input, Session, SessionConfig};
use sky_game::sink::RecordingScene;
use sky_world::World;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::live_real::{DT, Town, data_dir};

/// The walled cities.
const TOWNS: [&str; 5] = [
    "WhiterunWorld",
    "SolitudeWorld",
    "RiftenWorld",
    "WindhelmWorld",
    "MarkarthWorld",
];

/// Where the most people of `space` are: the median of its actors.
fn among_the_people(world: &World<'_>, space: &str) -> Vec3 {
    let ws = world.worldspace_id(space).expect("worldspace");
    let grids: Vec<(i32, i32)> = world.exterior_grids(ws).collect();
    let mut at: Vec<Vec3> = Vec::new();
    for (x, y) in grids {
        if let Ok(Some(ext)) = world.exterior(ws, x, y) {
            at.extend(
                ext.scene
                    .actors
                    .iter()
                    .map(|a| Vec3::from(a.transform.position)),
            );
        }
    }
    let median = |axis: usize| {
        let mut v: Vec<f32> = at.iter().map(|p| p[axis]).collect();
        v.sort_by(f32::total_cmp);
        v[v.len() / 2]
    };
    Vec3::new(median(0), median(1), median(2))
}

/// Three minutes of each city: no fall anybody would feel. Then one of
/// them is thrown up and comes down hurt.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_towns_live_without_a_fall_and_a_thrown_one_is_hurt() {
    if data_dir().is_none() {
        return;
    }
    for space in TOWNS {
        let Some(mut town) = Town::in_space(
            |_| RecordingScene::default(),
            space,
            |w, _| among_the_people(w, space),
        ) else {
            return;
        };
        town.settle();
        town.read_ai();
        let mut most = 0.0f32;
        let mut run = std::collections::HashSet::new();
        for _ in 0..(180.0 / DT) as usize {
            town.frame(true);
            for &(id, height) in town.ai.driver.ai.falls() {
                eprintln!("{space}: {id:?} fell {height:.0}");
                most = most.max(height);
            }
            run.extend(
                town.ai
                    .driver
                    .ai
                    .actors()
                    .iter()
                    .filter(|a| a.has_capsule())
                    .map(|a| a.reference),
            );
        }
        eprintln!(
            "{space}: {} walked in the collision, highest fall {most:.0}",
            run.len()
        );
        assert!(run.len() > 3, "{space}: {}", run.len());
        // The least height that hurts them (`fJumpFallHeightMinNPC`).
        assert!(most <= 450.0, "{space}: {most}");
        if space != TOWNS[0] {
            continue;
        }
        let near = town
            .ai
            .driver
            .ai
            .actors()
            .iter()
            .find(|a| a.has_capsule() && a.using().is_none())
            .map(|a| a.reference)
            .expect("one on its feet");
        let health = |t: &crate::live_real::Town<RecordingScene>| {
            let rt = t.host.runtime().expect("scripts");
            rt.actor_value(near, "Health").expect("health")
        };
        let before = health(&town);
        town.ai.driver.ai.knock(near, Vec3::Z * 1500.0);
        for _ in 0..(8.0 / DT) as usize {
            town.frame(true);
        }
        assert!(
            health(&town) < before,
            "{near:?}: {before} {}",
            health(&town)
        );
    }
}

/// The player, through the whole session: it runs off a height in
/// Markarth (some 770 units) and is hurt as the player's settings say:
/// half on Novice, no more on Legendary.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_runs_off_a_height_and_is_hurt() {
    let Some(data) = data_dir() else {
        return;
    };
    let adept = runs_off_a_height(&data, Difficulty::Adept);
    // ((height - 600) x 0.1) ^ 1.45 for a height of 700 to 850.
    assert!(
        (10.0f32.powf(1.45)..25.0f32.powf(1.45)).contains(&adept),
        "{adept}"
    );
    let novice = runs_off_a_height(&data, Difficulty::Novice);
    let legendary = runs_off_a_height(&data, Difficulty::Legendary);
    eprintln!("lost {adept}, novice {novice}, legendary {legendary}");
    assert!((novice / adept - 0.5).abs() < 0.1, "{novice} of {adept}");
    assert!(
        (legendary / adept - 1.0).abs() < 0.2,
        "{legendary} of {adept}"
    );
}

/// The health the player loses running off that height.
fn runs_off_a_height(data: &Path, difficulty: Difficulty) -> f32 {
    let setup = open_worldspace(data, None, None, "MarkarthWorld", (-44, 0)).expect("Markarth");
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(|_| FakeAudio::default()));
    config.ui.on = false;
    config.lod = false;
    config.difficulty = difficulty;
    config.start_pos = Some(Vec3::new(-177831.0, 3368.0, -2390.0 + EYE_HEIGHT));
    config.look = Some((-45.0, 0.0));
    let mut r = Headless {
        session: Session::exterior(setup, config),
        scene: RecordingScene::default(),
        dir,
    };
    let health = |s: &Session<FakeAudio>| {
        let rt = s.runtime()?;
        rt.actor_value(rt.player(), "Health")
    };
    r.until("the player to stand", 120, |s, _| {
        health(s).is_some() && s.player_grounded() && !s.world_paused()
    });
    let full = health(&r.session).expect("health");
    r.step(&Input::press(KeyCode::KeyW));
    r.until("the fall to hurt", 30, |s, _| {
        health(s).is_some_and(|h| h < full - 1.0)
    });
    r.step(&Input::release(KeyCode::KeyW));
    full - health(&r.session).expect("health")
}
