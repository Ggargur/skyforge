//! The running game ([`sky_game::session::Session`]) driven the way the
//! viewer drives it, without a window: a synthetic cell
//! ([`sky_world::testutil::doors_world`]), a [`RecordingScene`], no
//! renderer and the audio fake. No game data, no GPU.

use std::sync::Arc;
use std::time::{Duration, Instant};

use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::saves;
use sky_game::session::{FrameView, Input, Session, SessionConfig};
use sky_game::setup::{CellSetup, assemble_interior};
use sky_game::sink::{NoRender, RecordingScene, SceneSink};
use sky_game::water::WaterOptions;
use sky_vfs::Vfs;
use sky_world::testutil::{self as fx, doors_world, gid};
use winit::keyboard::KeyCode;

const DT: f32 = 1.0 / 60.0;

/// What a headless run owns besides the session.
struct Headless {
    session: Session<FakeAudio>,
    scene: RecordingScene,
    dir: tempfile::TempDir,
}

fn boot() -> Headless {
    boot_from(0, |_| {})
}

/// A session whose frame clock starts at `start_frame` (the frames the
/// window presented while it loaded), with `tune` applied to its config.
fn boot_from(start_frame: u64, tune: impl FnOnce(&mut SessionConfig<FakeAudio>)) -> Headless {
    let dir = tempfile::tempdir().expect("temp dir");
    let world = doors_world().expect("door fixture");
    let vfs = Arc::new(Vfs::builder().build().expect("empty vfs"));
    let interior = assemble_interior(&world, gid(fx::INN), WaterOptions::default()).expect("inn");
    let setup = CellSetup::from_interior(world, vfs, interior, Duration::ZERO);
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(|_| FakeAudio::default()));
    config.ui.on = false;
    config.lod = false;
    config.threads = 1;
    config.start_frame = start_frame;
    tune(&mut config);
    Headless {
        session: Session::interior(setup, config),
        scene: RecordingScene::default(),
        dir,
    }
}

impl Headless {
    /// One frame as the viewer runs it: the step, then its presenting.
    fn step(&mut self, input: &Input) -> FrameView {
        let view = self.session.step(DT, input, &mut self.scene, &mut NoRender);
        self.session.presented(self.scene.load_stats());
        view
    }

    /// Steps (letting the workers run) until `done`, or fails after
    /// `seconds` of wall time.
    fn until(
        &mut self,
        what: &str,
        seconds: u64,
        mut done: impl FnMut(&mut Session<FakeAudio>, &RecordingScene) -> bool,
    ) {
        let end = Instant::now() + Duration::from_secs(seconds);
        while Instant::now() < end {
            self.step(&Input::default());
            if done(&mut self.session, &self.scene) {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        panic!("timed out waiting for {what}");
    }

    fn save_path(&self) -> std::path::PathBuf {
        saves::quicksave_path(self.dir.path())
    }
}

fn key(code: KeyCode) -> Input {
    Input::press(code)
}

#[test]
fn a_session_boots_over_a_synthetic_cell_and_steps_without_a_window() {
    let mut r = boot();
    let first = r.step(&Input::default());
    assert_eq!(first.fade, 0.0, "no trip under way");
    assert!(!first.quit);
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    // The host shows the cell's references in the scene it was lent.
    r.until("the cell's references", 30, |_, scene| {
        !scene.instances.is_empty()
    });
    assert!(r.session.frame() > 2, "presented frames are counted");
    assert!(r.session.audio().is_some(), "the fake audio is open");
}

#[test]
fn keys_in_the_input_toggle_the_torch_light() {
    let mut r = boot();
    let before = r.step(&Input::default());
    assert!(before.lighting.points.is_empty());
    let on = r.step(&key(KeyCode::KeyL));
    assert_eq!(on.lighting.points.len(), 1, "the torch lights the player");
    let eye = on.camera.position;
    assert_eq!(on.lighting.points[0].position, eye);
    let off = r.step(&key(KeyCode::KeyL));
    assert!(off.lighting.points.is_empty());
}

#[test]
fn the_movement_keys_fly_the_camera() {
    let mut r = boot();
    let at = r.step(&key(KeyCode::KeyN)).camera;
    let mut held = key(KeyCode::KeyW);
    let mut last = at;
    for _ in 0..10 {
        last = r.step(&held).camera;
        held = Input::default();
    }
    let moved = last.position - at.position;
    assert!(
        moved.dot(at.forward()) > 1.0,
        "flying forward moves along the view: {moved:?}"
    );
}

#[test]
fn a_quicksave_and_a_quickload_put_the_game_back() {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    let me = r.session.runtime().expect("runtime").player();
    r.session
        .runtime_mut()
        .expect("runtime")
        .set_actor_value(me, "Health", 321.0);
    r.step(&key(KeyCode::F5));
    let path = r.save_path();
    r.until("the save to be written", 30, |_, _| path.exists());
    r.session
        .runtime_mut()
        .expect("runtime")
        .set_actor_value(me, "Health", 55.0);
    r.step(&key(KeyCode::F9));
    r.until("the save to load", 60, |s, _| {
        s.runtime()
            .and_then(|rt| rt.actor_value(me, "Health"))
            .is_some_and(|h| (h - 321.0).abs() < 1e-3)
    });
}

#[test]
fn the_players_death_loads_the_last_save() {
    let mut r = boot();
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    let me = r.session.runtime().expect("runtime").player();
    r.step(&key(KeyCode::F5));
    let path = r.save_path();
    r.until("the save to be written", 30, |_, _| path.exists());
    r.session.runtime_mut().expect("runtime").kill(me, None);
    r.until("the player to be dead", 10, |s, _| s.is_dead());
    // After fPlayerDeathReloadTime the newest save loads, and the player
    // lives again.
    let mut dead_for = 0.0;
    while r.session.is_dead() {
        r.step(&Input::default());
        dead_for += DT;
        assert!(dead_for < 120.0, "the reload never came");
        std::thread::sleep(Duration::from_micros(500));
    }
    assert!(dead_for >= sky_game::player::DEATH_RELOAD_TIME - 0.1);
    assert!(!r.session.runtime().expect("runtime").is_dead(me));
}

#[test]
fn a_session_started_at_a_frame_fires_the_frame_numbered_hooks_by_that_clock() {
    // `--quicksave-at 2000` after 1000 frames were drawn while loading: the
    // save is on window frame 2000, the same clock as `--screenshot-at`.
    let mut r = boot_from(1000, |c| c.smoke.save_at = Some(2000));
    assert_eq!(r.session.frame(), 1000, "the clock continues the window's");
    r.until("the scripts to start", 60, |s, _| s.runtime().is_some());
    assert!(r.session.frame() < 2000, "the scripts started in time");
    while r.session.frame() < 2000 {
        r.step(&Input::default());
    }
    assert_eq!(r.session.frame(), 2000);
    std::thread::sleep(Duration::from_millis(300));
    let path = r.save_path();
    assert!(!path.exists(), "no quicksave before frame 2000");
    r.step(&Input::default());
    assert_eq!(r.session.frame(), 2001);
    r.until("the save to be written", 30, |_, _| path.exists());
}
