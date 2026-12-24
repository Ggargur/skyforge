//! Traps in Bleak Falls Barrow strike the player: the wooden spike wall its
//! pressure plate releases, and the swinging blades their lever starts.
//! `SKYRIM_DATA=... cargo test -p sky-game --test it traps_real::
//! -- --ignored --nocapture`.

use std::path::PathBuf;

use glam::Vec3;
use sky_game::adapt::EYE_HEIGHT;
use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::combat::Difficulty;
use sky_game::session::{Input, Session, SessionConfig};
use sky_game::setup::load_cell;
use sky_game::sink::{NoRender, RecordingScene, SceneSink};
use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::live_real::data_dir;

/// Plenty, so that no hit kills.
const HEALTH: f32 = 1000.0;
/// The plate that releases the spike wall, and the blades' lever.
const PLATE: Vec3 = Vec3::new(8589.0, -5338.0, -2040.0);
const BLADES: Vec3 = Vec3::new(6336.0, -7168.0, -2290.0);
const BLADES_LEVER: u64 = 0x000f_da45;

/// A player of the barrow, looking along `yaw` degrees, stepped at `fps`.
struct Barrow {
    r: Headless,
    fps: u32,
}

impl Barrow {
    fn at(data: &PathBuf, start: Vec3, yaw: f32, fps: u32) -> Barrow {
        Barrow::with(data, start, yaw, fps, Difficulty::Adept)
    }

    fn with(data: &PathBuf, start: Vec3, yaw: f32, fps: u32, difficulty: Difficulty) -> Barrow {
        let setup = load_cell(data, None, None, "BleakFallsBarrow01").expect("the barrow");
        let dir = tempfile::tempdir().expect("temp dir");
        let mut config = SessionConfig::<FakeAudio>::default();
        config.saves.dir = dir.path().to_path_buf();
        config.saves.autosave = false;
        config.scripts = Some(GameLog::new(None).expect("log"));
        config.audio = Some(Box::new(|_| FakeAudio::default()));
        config.ui.on = false;
        config.lod = false;
        config.difficulty = difficulty;
        config.start_pos = Some(start + Vec3::Z * EYE_HEIGHT);
        config.look = Some((yaw, 0.0));
        let mut b = Barrow {
            r: Headless {
                session: Session::interior(setup, config),
                scene: RecordingScene::default(),
                dir,
            },
            fps,
        };
        b.r.until("the player to stand", 120, |s, _| {
            s.runtime().is_some() && s.player_grounded() && !s.world_paused()
        });
        let rt = b.r.session.runtime_mut().expect("scripts");
        let me = rt.player();
        rt.set_actor_value(me, "Health", HEALTH);
        b
    }

    fn health(&self) -> f32 {
        let rt = self.r.session.runtime().expect("scripts");
        rt.actor_value(rt.player(), "Health").expect("health")
    }

    /// Runs `seconds`; returns what each hit took.
    fn run(&mut self, seconds: f32) -> Vec<f32> {
        let mut hits = Vec::new();
        let mut last = self.health();
        for _ in 0..(seconds * self.fps as f32) as u32 {
            let dt = 1.0 / self.fps as f32;
            let s = &mut self.r.session;
            s.step(dt, &Input::default(), &mut self.r.scene, &mut NoRender);
            s.presented(self.r.scene.load_stats());
            let now = self.health();
            // Regeneration goes the other way.
            if last - now > 2.0 {
                hits.push(last - now);
            }
            last = now;
        }
        hits
    }

    /// Walks forward until the player is at `x`; returns what the hits of
    /// that and of `seconds` more took.
    fn walk_to(&mut self, x: f32, seconds: f32) -> Vec<f32> {
        self.r.step(&Input::press(KeyCode::KeyW));
        let mut hits = Vec::new();
        for _ in 0..self.fps * 5 {
            if self.r.session.camera().position.x >= x {
                break;
            }
            hits.extend(self.run(1.0 / self.fps as f32));
        }
        self.r.step(&Input::release(KeyCode::KeyW));
        hits.extend(self.run(seconds));
        hits
    }

    /// Walks forward for `seconds`.
    fn walk(&mut self, seconds: f32) -> Vec<f32> {
        self.r.step(&Input::press(KeyCode::KeyW));
        let hits = self.run(seconds);
        self.r.step(&Input::release(KeyCode::KeyW));
        hits
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_spike_wall_strikes_who_steps_on_its_plate_once_each_time() {
    let Some(data) = data_dir() else {
        return;
    };
    let mut took = Vec::new();
    for fps in [30, 60, 144] {
        let mut b = Barrow::at(&data, PLATE - Vec3::X * 120.0, 0.0, fps);
        // Loading sets nothing off.
        assert!(b.run(5.0).is_empty(), "{fps}");
        let mut hits = b.walk(0.35);
        hits.extend(b.run(8.0));
        eprintln!("{fps} fps: {hits:?}");
        assert_eq!(hits.len(), 1, "{fps}: {hits:?}");
        took.push(hits[0]);
        if fps != 60 {
            continue;
        }
        // Off the plate, and onto it again once the wall is back.
        b.r.step(&Input::press(KeyCode::KeyS));
        let mut again = b.run(1.5);
        b.r.step(&Input::release(KeyCode::KeyS));
        again.extend(b.run(8.0));
        assert!(again.is_empty(), "off the plate: {again:?}");
        again = b.walk_to(PLATE.x - 40.0, 8.0);
        eprintln!("again: {again:?}");
        assert_eq!(again.len(), 1, "{again:?}");
    }
    // The wall's damage for a level 1 player (`TrapSwingingWall`).
    assert!(took.iter().all(|t| (t - 75.0).abs() < 1.0), "{took:?}");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn difficulty_and_armour_scale_what_the_spike_wall_takes() {
    let Some(data) = data_dir() else {
        return;
    };
    let took = [false, true].map(|armoured| {
        let start = PLATE - Vec3::X * 120.0;
        let mut b = Barrow::with(&data, start, 0.0, 60, Difficulty::Novice);
        if armoured {
            let rt = b.r.session.runtime_mut().expect("scripts");
            let me = rt.player();
            // The iron cuirass.
            let cuirass = GlobalFormId(0x0001_2e49);
            rt.add_item(me, cuirass, 1);
            rt.set_equipped(me, cuirass, true);
            b.run(1.0);
        }
        let mut hits = b.walk(0.35);
        hits.extend(b.run(3.0));
        assert_eq!(hits.len(), 1, "{hits:?}");
        hits[0]
    });
    // Novice halves the wall's 75; the armour takes its share of that.
    assert!((took[0] - 37.5).abs() < 1.0, "{took:?}");
    assert!(took[1] < took[0] - 2.0, "{took:?}");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_swinging_blades_strike_whoever_stands_in_them() {
    let Some(data) = data_dir() else {
        return;
    };
    let mut counts = Vec::new();
    for fps in [30, 60, 144] {
        let mut b = Barrow::at(&data, BLADES, 0.0, fps);
        assert!(b.run(5.0).is_empty(), "{fps}: blades at rest");
        let rt = b.r.session.runtime_mut().expect("scripts");
        let me = rt.player();
        rt.activate(GlobalFormId(BLADES_LEVER), Some(me));
        let hits = b.run(10.0);
        eprintln!("{fps} fps: {hits:?}");
        // `BladeTrap`'s damage for a level 1 player, less regeneration.
        assert!(hits.iter().all(|t| (t - 30.0).abs() < 2.0), "{hits:?}");
        assert!((2..=12).contains(&hits.len()), "{fps}: {hits:?}");
        counts.push(hits.len());
    }
    let (least, most) = (counts.iter().min(), counts.iter().max());
    assert!(most.unwrap() - least.unwrap() <= 1, "{counts:?}");
}
