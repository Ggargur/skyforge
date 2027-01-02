//! The running game over the real data, ready to be played: one call
//! instead of a config of each test's own.

use std::path::PathBuf;

use glam::Vec3;
use sky_game::adapt::EYE_HEIGHT;
use sky_game::audio::fake::FakeAudio;
use sky_game::exterior::open_worldspace;
use sky_game::session::{Session, SessionConfig};
use sky_game::sink::{RecordingScene, UiTarget};

use super::{Headless, headless_config};

/// Where a test over the game's data starts.
pub enum Place<'a> {
    /// An interior by editor id, where the game puts the player in it.
    Cell(&'a str),
    /// A worldspace by editor id, over the exterior cell (x, y).
    Grid(&'a str, (i32, i32)),
    /// A worldspace by editor id, the player's FEET at this point.
    Spot(&'a str, Vec3),
}

type Make = Box<dyn FnOnce(SessionConfig<FakeAudio>) -> Session<FakeAudio>>;

/// The running game at `place`, the player standing (a flying player only
/// waits for the scripts). `None`, said on stderr, without SKYRIM_DATA.
///
/// The config is the headless one (see the parent module), with the menus
/// off; `tune` is the only way to vary a start. A new variation is a line
/// there, never a new parameter.
pub fn start(
    place: Place<'_>,
    tune: impl FnOnce(&mut SessionConfig<FakeAudio>),
) -> Option<Headless> {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return None;
    };
    let outside = |name: &str, at| -> Make {
        let setup = open_worldspace(&data, None, None, name, at).expect("the worldspace");
        Box::new(move |c| Session::exterior(setup, c))
    };
    let mut eye = None;
    let make = match place {
        Place::Cell(name) => {
            let setup = sky_game::setup::load_cell(&data, None, None, name).expect("the cell");
            Box::new(move |c| Session::interior(setup, c)) as Make
        }
        Place::Grid(name, at) => outside(name, at),
        Place::Spot(name, feet) => {
            eye = Some(feet + Vec3::Z * EYE_HEIGHT);
            outside(name, sky_world::grid_of(feet.x, feet.y))
        }
    };
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = headless_config(dir.path());
    // Read only when the menus are on.
    config.ui.data_dir = data;
    config.start_pos = eye;
    tune(&mut config);
    let (menus, flies) = (config.ui.on, config.fly);
    let mut r = Headless {
        session: make(config),
        scene: RecordingScene::default(),
        dir,
    };
    if menus {
        let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
        r.session.start_ui(UiTarget {
            gpu: sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue),
            format: wgpu::TextureFormat::Rgba8Unorm,
            size: (1280, 720),
        });
    }
    r.until("the start", 180, |s, _| {
        s.runtime().is_some() && (flies || s.stands())
    });
    Some(r)
}
