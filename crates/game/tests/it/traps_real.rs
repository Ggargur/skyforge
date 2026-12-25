//! Traps in Bleak Falls Barrow strike the player: the wooden spike wall its
//! pressure plate releases, and the swinging blades their lever starts.
//! `SKYRIM_DATA=... cargo test -p sky-game --test it traps_real::
//! -- --ignored --nocapture`.

use std::path::Path;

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
/// The draugr the triggers `00038098` and `0003809C` wake.
const AMBUSH: [u64; 7] = [
    0x0003_80b3,
    0x0003_80b4,
    0x0003_80b5,
    0x0003_80b7,
    0x0003_80b8,
    0x0003_80b9,
    0x0003_80bb,
];

/// A player of an interior (the barrow by default), looking along `yaw`
/// degrees, stepped at `fps`.
pub(crate) struct Walker {
    pub(crate) r: Headless,
    fps: u32,
}

impl Walker {
    fn at(data: &Path, start: Vec3, yaw: f32, fps: u32) -> Walker {
        Walker::with(data, start, yaw, fps, Difficulty::Adept)
    }

    fn with(data: &Path, start: Vec3, yaw: f32, fps: u32, difficulty: Difficulty) -> Walker {
        let mut b = Walker::cell(data, "BleakFallsBarrow01", start, yaw, fps, difficulty);
        // The ambush beside the traps wakes and would strike too: it is
        // not what these count (`ambush_real` is about ambushes).
        let rt = b.r.session.runtime_mut().expect("scripts");
        for draugr in AMBUSH {
            rt.set_disabled(GlobalFormId(draugr), true);
        }
        b.run(0.5);
        b
    }

    /// The player of `session`, once it stands.
    pub(crate) fn of(session: Session<FakeAudio>, dir: tempfile::TempDir, fps: u32) -> Walker {
        let mut b = Walker {
            r: Headless {
                session,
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

    pub(crate) fn cell(
        data: &Path,
        cell: &str,
        start: Vec3,
        yaw: f32,
        fps: u32,
        difficulty: Difficulty,
    ) -> Walker {
        let setup = load_cell(data, None, None, cell).expect("the cell");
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
        Walker::of(Session::interior(setup, config), dir, fps)
    }

    pub(crate) fn health(&self) -> f32 {
        let rt = self.r.session.runtime().expect("scripts");
        rt.actor_value(rt.player(), "Health").expect("health")
    }

    /// Runs `seconds`; returns what each hit took.
    pub(crate) fn run(&mut self, seconds: f32) -> Vec<f32> {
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

    /// Walks back off what the player stands on, and waits for it to reset.
    fn back_off(&mut self) {
        self.r.step(&Input::press(KeyCode::KeyS));
        let mut hits = self.run(1.5);
        self.r.step(&Input::release(KeyCode::KeyS));
        hits.extend(self.run(8.0));
        assert!(hits.is_empty(), "off the plate: {hits:?}");
    }

    /// Quicksaves where the player stands.
    pub(crate) fn save(&mut self) {
        self.r.step(&Input::press(KeyCode::F5));
        let path = self.r.save_path();
        self.r.until("the save", 30, |_, _| path.exists());
        self.r.step(&Input::release(KeyCode::F5));
    }

    /// Quickloads over the running game. The load is on a worker and the
    /// world waits for it, so this waits for the saved health to be back.
    pub(crate) fn load(&mut self) {
        let rt = self.r.session.runtime_mut().expect("scripts");
        let me = rt.player();
        rt.set_actor_value(me, "Health", HEALTH * 2.0);
        self.r.step(&Input::press(KeyCode::F9));
        self.r.until("the load", 60, |s, _| {
            let rt = s.runtime().expect("scripts");
            rt.actor_value(rt.player(), "Health")
                .is_some_and(|h| h <= HEALTH)
        });
        self.r.step(&Input::release(KeyCode::F9));
        assert!(self.run(3.0).is_empty(), "a load sets nothing off");
    }

    /// Walks backward for `seconds`.
    pub(crate) fn walk_back(&mut self, seconds: f32) -> Vec<f32> {
        self.r.step(&Input::press(KeyCode::KeyS));
        let hits = self.run(seconds);
        self.r.step(&Input::release(KeyCode::KeyS));
        hits
    }

    /// Walks forward for `seconds`.
    pub(crate) fn walk(&mut self, seconds: f32) -> Vec<f32> {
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
        let mut b = Walker::at(&data, PLATE - Vec3::X * 120.0, 0.0, fps);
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
        b.back_off();
        let again = b.walk_to(PLATE.x - 40.0, 8.0);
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
        let mut b = Walker::with(&data, start, 0.0, 60, Difficulty::Novice);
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
        let mut b = Walker::at(&data, BLADES, 0.0, fps);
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

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_player_on_the_plate_when_the_game_starts_sets_it_off() {
    let Some(data) = data_dir() else {
        return;
    };
    let mut b = Walker::at(&data, PLATE + Vec3::X * 10.0, 0.0, 60);
    let hits = b.run(8.0);
    assert_eq!(hits.len(), 1, "{hits:?}");
    b.back_off();
    let again = b.walk_to(PLATE.x - 40.0, 8.0);
    assert_eq!(again.len(), 1, "{again:?}");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_plate_hears_a_step_after_a_load_over_a_running_game() {
    let Some(data) = data_dir() else {
        return;
    };
    // Saved off the plate, before and after the wall has struck.
    let mut b = Walker::at(&data, PLATE - Vec3::X * 120.0, 0.0, 60);
    b.run(2.0);
    b.save();
    for _ in 0..2 {
        let mut hits = b.walk(0.35);
        hits.extend(b.run(8.0));
        assert_eq!(hits.len(), 1, "{hits:?}");
        // Over a game in which the player stands on the plate.
        b.load();
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_save_made_on_the_plate_counts_the_player_once() {
    let Some(data) = data_dir() else {
        return;
    };
    let mut b = Walker::at(&data, PLATE - Vec3::X * 120.0, 0.0, 60);
    let mut hits = b.walk(0.35);
    hits.extend(b.run(8.0));
    assert_eq!(hits.len(), 1, "{hits:?}");
    b.save();
    b.load();
    // The plate stays down until the player leaves it, once: a count one
    // too high would keep it down, and the wall would not strike again.
    b.back_off();
    let again = b.walk_to(PLATE.x - 40.0, 8.0);
    assert_eq!(again.len(), 1, "{again:?}");
}

/// The plate's script decides who sets it off; here it is told of each as
/// the physics would. A bandit of the barrow does; with Light Foot neither
/// a bandit nor the player does (`LightFootTriggerPercent` is 100).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_plate_is_set_off_by_others_and_not_with_light_foot() {
    let Some(data) = data_dir() else {
        return;
    };
    // The plate, the wall it releases, a bandit and Light Foot.
    let (plate, wall) = (GlobalFormId(0x0005_67f2), GlobalFormId(0x0005_4b15));
    let (bandit, light_foot) = (GlobalFormId(0x0003_80bb), GlobalFormId(0x0005_820c));
    for perk in [false, true] {
        let mut b = Walker::at(&data, PLATE - Vec3::X * 120.0, 0.0, 60);
        b.run(1.0);
        let rt = b.r.session.runtime_mut().expect("scripts");
        if perk {
            rt.add_perk(bandit, light_foot);
        }
        rt.send_trigger(plate, true, Some(bandit));
        b.run(3.0);
        let fired = b.r.session.runtime().expect("scripts").object_state(wall);
        assert_eq!(fired.is_some(), !perk, "perk {perk}: {fired:?}");
    }
    let mut b = Walker::at(&data, PLATE - Vec3::X * 120.0, 0.0, 60);
    let rt = b.r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.add_perk(me, light_foot);
    let mut hits = b.walk(0.35);
    hits.extend(b.run(5.0));
    assert!(hits.is_empty(), "{hits:?}");
}
