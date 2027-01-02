//! A headless session: [`sky_game::session::Session`] over a synthetic
//! cell, a [`RecordingScene`], no renderer and the audio fake, and the acts
//! a player does with it. [`real`] starts one over the game's files.

pub mod real;

use std::f32::consts::{PI, TAU};
use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use glam::Vec3;
use sky_game::adapt::EYE_HEIGHT;
use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::saves;
use sky_game::session::{FrameView, Input, Pointer, Session, SessionConfig};
use sky_game::setup::{CellSetup, assemble_interior};
use sky_game::sink::{NoRender, RecordingScene, SceneSink};
use sky_game::travel::SpaceKey;
use sky_game::water::WaterOptions;
use sky_loadorder::GlobalFormId;
use sky_vfs::Vfs;
use sky_world::testutil::{self as fx, doors_world, gid};
use winit::keyboard::KeyCode;

/// `RadiantTownDebug`, a global no record of the game's masters names, so
/// nothing writes it during play: [`Headless::quickload`] marks it to know
/// when the saved game is in.
const MARK: GlobalFormId = GlobalFormId(0x0002_1512);

pub const DT: f32 = 1.0 / 60.0;

/// What a headless run owns besides the session.
pub struct Headless {
    pub session: Session<FakeAudio>,
    pub scene: RecordingScene,
    pub dir: tempfile::TempDir,
}

/// No test over a game may end with the player having said a bystander's
/// line: scenes and barks never have him as speaker, unless the data names
/// him by a forced or unique alias. None of the tests plays such a line.
impl Drop for Headless {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let n = self.session.player_lines();
            assert_eq!(n, 0, "the player said {n} lines (see the `say` log)");
        }
    }
}

pub fn boot() -> Headless {
    boot_from(0, |_| {})
}

/// A session whose frame clock starts at `start_frame` (the frames the
/// window presented while it loaded), with `tune` applied to its config.
pub fn boot_from(start_frame: u64, tune: impl FnOnce(&mut SessionConfig<FakeAudio>)) -> Headless {
    let world = doors_world().expect("door fixture");
    boot_in(world, gid(fx::INN), start_frame, tune)
}

/// The same in the interior `cell` of `world`.
pub fn boot_in(
    world: Arc<sky_world::World<'static>>,
    cell: sky_loadorder::GlobalFormId,
    start_frame: u64,
    tune: impl FnOnce(&mut SessionConfig<FakeAudio>),
) -> Headless {
    let dir = tempfile::tempdir().expect("temp dir");
    let vfs = Arc::new(Vfs::builder().build().expect("empty vfs"));
    let interior = assemble_interior(&world, cell, WaterOptions::default()).expect("cell");
    let setup = CellSetup::from_interior(world, vfs, interior, Duration::ZERO);
    let mut config = headless_config(dir.path());
    config.threads = 1;
    config.start_frame = start_frame;
    tune(&mut config);
    Headless {
        session: Session::interior(setup, config),
        scene: RecordingScene::default(),
        dir,
    }
}

/// The config every headless session starts from: saves in `dir` with no
/// autosave, scripts, the audio fake, no menus and no LOD.
fn headless_config(dir: &Path) -> SessionConfig<FakeAudio> {
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(|_| FakeAudio::default()));
    config.ui.on = false;
    config.lod = false;
    config
}

#[allow(dead_code)]
impl Headless {
    /// One frame as the viewer runs it: the step, then its presenting.
    pub fn step(&mut self, input: &Input) -> FrameView {
        let view = self.session.step(DT, input, &mut self.scene, &mut NoRender);
        self.session.presented(self.scene.load_stats());
        view
    }

    /// Steps (letting the workers run) until `done`, or fails after
    /// `seconds` of wall time.
    pub fn until(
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

    /// Runs a console line that has to be taken: a refused or unknown one
    /// fails the test instead of changing nothing.
    pub fn console(&mut self, line: &str) -> String {
        match self.session.console_checked(line) {
            Ok(reply) => reply,
            Err(refused) => panic!("console {line:?}: {refused}"),
        }
    }

    pub fn save_path(&self) -> std::path::PathBuf {
        saves::quicksave_path(self.dir.path())
    }

    /// One frame of an act: a step, then a moment for the loader threads.
    fn frame(&mut self, input: &Input) {
        self.step(input);
        std::thread::sleep(Duration::from_millis(2));
    }

    /// Steps until the walking player falls. It is held in place until the
    /// collision around it is there, which workers build; the inn of the
    /// fixture has no floor. One lower frame is not a fall: the camera
    /// settles at the player's eye first.
    pub fn let_the_player_go(&mut self) {
        let end = Instant::now() + Duration::from_secs(60);
        let mut last = self.step(&Input::default()).camera.position.z;
        let mut lower = 0;
        while lower < 3 {
            assert!(Instant::now() < end, "the player is held in place");
            let z = self.step(&Input::default()).camera.position.z;
            lower = if z < last { lower + 1 } else { 0 };
            last = z;
            if lower == 0 {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }

    /// `frames` with no new input.
    pub fn wait(&mut self, frames: usize) {
        for _ in 0..frames {
            self.frame(&Input::default());
        }
    }

    /// `key` down for a frame, then up for one.
    pub fn tap(&mut self, key: KeyCode) {
        self.hold(key, 0);
    }

    /// `key` down, held for `frames` more, then up.
    pub fn hold(&mut self, key: KeyCode, frames: usize) {
        self.frame(&Input::press(key));
        self.wait(frames);
        self.frame(&Input::release(key));
    }

    /// The player's feet: the eye less its height, in every walking stance.
    /// While flying it is only a point under the free camera.
    pub fn feet(&self) -> Vec3 {
        self.session.camera().position - Vec3::Z * EYE_HEIGHT
    }

    /// The yaw and pitch still to turn for the eye to look at `point`.
    fn off(&self, point: Vec3) -> (f32, f32) {
        let eye = self.session.camera();
        let to = point - eye.position;
        let turn = (to.y.atan2(to.x) - eye.yaw + PI).rem_euclid(TAU) - PI;
        let tilt = to.z.atan2(to.truncate().length()) - eye.pitch;
        (turn, tilt)
    }

    /// The mouse motion that turns the eye to `point` in one frame.
    fn mouse_to(&self, point: Vec3) -> Input {
        // `up` is -1 when the mouse is inverted.
        let (_, up, rate) = self.session.controls().turn(1.0, 1.0);
        let (turn, tilt) = self.off(point);
        Input {
            pointer: vec![Pointer::Motion {
                dx: -turn / rate,
                dy: -tilt / (rate * up),
            }],
            ..Input::default()
        }
    }

    /// Turns the player's eye to `point` with the mouse. Fails if it does
    /// not get there, as when a menu is up or looking is disabled: the
    /// session then drops the mouse. It turns the standing eye to the point,
    /// so the crosshair is on it only in first person and standing.
    pub fn face(&mut self, point: Vec3) {
        for _ in 0..8 {
            self.frame(&self.mouse_to(point));
            let (turn, tilt) = self.off(point);
            if turn.abs() < 0.01 && tilt.abs() < 0.01 {
                return;
            }
        }
        let (turn, tilt) = self.off(point);
        panic!("not facing {point}: {turn} of yaw and {tilt} of pitch off");
    }

    /// Holds W, turning toward `to`, until within `near` of it, flat. In a
    /// straight line: it finds no way round things.
    pub fn walk_to(&mut self, to: Vec3, near: f32) {
        let left = |r: &Headless| {
            let at = r.session.camera().position;
            at.truncate().distance(to.truncate())
        };
        self.frame(&Input::press(KeyCode::KeyW));
        for _ in 0..3600 {
            if left(self) < near {
                break;
            }
            let eye = self.session.camera().position.z;
            self.frame(&self.mouse_to(to.truncate().extend(eye)));
        }
        self.frame(&Input::release(KeyCode::KeyW));
        let at = self.session.camera().position;
        assert!(left(self) < near, "stopped at {at}, short of {to}");
    }

    /// Steps until `who` talks to the player, answering the message boxes
    /// that stop the world meanwhile (out in the wild the game asks about
    /// Survival Mode).
    pub fn until_talked_to(&mut self, who: GlobalFormId) {
        let end = Instant::now() + Duration::from_secs(150);
        while Instant::now() < end {
            self.frame(&Input::default());
            if self.session.ui_mut().is_some_and(|u| u.message_open()) {
                self.wait(30);
                self.tap(KeyCode::Enter);
            }
            let rt = self.session.runtime();
            if rt.and_then(|rt| rt.dialogue_with()) == Some(who) {
                return;
            }
        }
        panic!("timed out waiting for {who:?} to talk");
    }

    /// Quicksaves with F5 and returns once this save is written, over the
    /// older one if there is one.
    pub fn quicksave(&mut self) {
        let path = self.save_path();
        // Dated back, the older save is told from the one asked for.
        if path.exists() {
            let old = File::options().write(true).open(&path);
            old.and_then(|f| f.set_modified(SystemTime::UNIX_EPOCH))
                .expect("the older save");
        }
        self.tap(KeyCode::F5);
        self.until("the quicksave", 60, |_, _| {
            let written = std::fs::metadata(&path).and_then(|m| m.modified());
            written.is_ok_and(|t| t > SystemTime::UNIX_EPOCH)
        });
    }

    /// Quickloads with F9 and returns once the saved game is in, the player
    /// standing in the space it was saved in (so not for one who flies).
    /// Over the game's files only: the mark it waits by is a global of
    /// Skyrim.esm.
    pub fn quickload(&mut self) {
        let bytes = std::fs::read(self.save_path()).expect("no quicksave");
        let order = self.session.world().load_order();
        let (save, _) = sky_save::read(&bytes, order).expect("the save");
        // The runtime is swapped before a trip to another space ends.
        let space = match save.player.expect("the player saved").space {
            sky_save::Space::Interior(cell) => SpaceKey::Interior(cell),
            sky_save::Space::Exterior(world) => SpaceKey::Exterior(world),
        };
        let rt = self.session.runtime_mut().expect("runtime");
        let saved = rt.global(MARK);
        assert!(rt.set_global(MARK, 12_345.0), "no mark");
        self.tap(KeyCode::F9);
        self.until("the load", 180, |s, _| {
            s.runtime().is_some_and(|rt| rt.global(MARK) == saved)
                && s.space() == space
                && s.stands()
        });
    }
}
