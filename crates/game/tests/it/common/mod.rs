//! A headless session: [`sky_game::session::Session`] over a synthetic
//! cell, a [`RecordingScene`], no renderer and the audio fake.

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

pub const DT: f32 = 1.0 / 60.0;

/// What a headless run owns besides the session.
pub struct Headless {
    pub session: Session<FakeAudio>,
    pub scene: RecordingScene,
    pub dir: tempfile::TempDir,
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

    pub fn save_path(&self) -> std::path::PathBuf {
        saves::quicksave_path(self.dir.path())
    }
}
