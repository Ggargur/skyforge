//! Heads that turn (issue #525) on the real data: in the Bannered Mare a
//! seated patron the player stands by keeps its head turned to the player
//! long after the conversation is over, no head turns faster than the
//! head-track speeds, and somebody across the room minds its own business.
//! Needs a GPU and SKYRIM_DATA.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it heads_real:: -- --ignored --nocapture
//! ```

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use glam::Vec3;
use sky_game::adapt::actor_key;
use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::session::{Input, Session, SessionConfig};
use sky_game::sink::{RecordingScene, UiTarget};
use sky_loadorder::GlobalFormId;

use crate::common::{DT, Headless};

/// Sinmir, on a bench of the inn.
const PATRON: GlobalFormId = GlobalFormId(0x0008_13BA);

/// `frames` steps; the largest turn of any head in one of them (radians,
/// yaw and pitch), among heads turned on both sides of the step.
fn watch(r: &mut Headless, frames: usize) -> f32 {
    let mut most = 0.0f32;
    for _ in 0..frames {
        let before: HashMap<_, _> = r.scene.looks.clone();
        r.step(&Input::default());
        for (k, now) in &r.scene.looks {
            if let Some(old) = before.get(k) {
                most = most.max((now.yaw - old.yaw).hypot(now.pitch - old.pitch));
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    most
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn heads_in_the_bannered_mare_turn_to_the_player_near_them() {
    let Ok(data) = std::env::var("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let cell = sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("inn");
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(|_| FakeAudio::default()));
    config.ui.data_dir = data;
    config.lod = false;
    let mut r = Headless {
        session: Session::interior(cell, config),
        scene: RecordingScene::default(),
        dir,
    };
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    r.session.start_ui(UiTarget {
        gpu: sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue),
        format: wgpu::TextureFormat::Rgba8Unorm,
        size: (1280, 720),
    });
    r.until("the start", 180, |s, _| s.runtime().is_some() && s.stands());
    // Talking to someone across the room stands the player in front of it.
    r.until("the menus", 60, |s, _| s.talk_to(PATRON));
    // His greeting has nothing to discuss: a line said with no menu.
    assert!(!r.session.menu_open());
    // The line's own head angles (the lip file's) come on top of the turn.
    watch(&mut r, 300);
    // Over, and well past the five seconds a target is held.
    let most = watch(&mut r, 600);
    // `fHeadTrackSpeedMax`, degrees a second.
    let limit = 200.0f32.to_radians() * DT + 1e-4;
    assert!(
        most <= limit,
        "a head turned {most} in a frame, over {limit}"
    );

    let feet = r.session.camera().position - Vec3::Z * sky_game::adapt::EYE_HEIGHT;
    let ai = r.session.ai().expect("ai");
    let (mut patron, mut idle_far) = (None, 0);
    for a in ai.driver.ai.actors() {
        let d = a.feet().distance(feet);
        let look = r.scene.looks.get(&actor_key(a.reference)).copied();
        eprintln!("{:08x} at {d:.0}: {look:?}", a.reference.0);
        // Nobody past the farthest head tracking reaches indoors but one
        // still holding a speaker's look.
        idle_far += usize::from(look.is_none() && d > 250.0);
        if a.reference == PATRON {
            patron = look.map(|l| (l, d));
        }
    }
    let (look, d) = patron.expect("the patron looks at the player");
    assert!(d <= 250.0, "the player stands by him: {d}");
    assert!(look.yaw.abs() <= 1.1 && look.pitch.abs() <= 0.6, "{look:?}");
    assert!(idle_far > 0, "somebody across the room minds its business");
}
