//! A menu that stops the world holds the voices and their lines (issue
//! #525, playtest point 39): Vex's hello in the Ragged Flagon, with the
//! inventory opened halfway. Needs a GPU and SKYRIM_DATA.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it menu_voices_real:: -- --ignored --nocapture
//! ```

use std::path::PathBuf;

use sky_audio::VoiceId;
use sky_game::audio::AudioOut;
use sky_game::audio::bank::VOICE_CATEGORY;
use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::session::{Input, Session, SessionConfig};
use sky_game::sink::{RecordingScene, UiTarget};
use sky_loadorder::GlobalFormId;
use sky_ui::Value;
use winit::keyboard::KeyCode;

use crate::common::{DT, Headless};

const VEX: GlobalFormId = GlobalFormId(0x0002_8938);

fn flagon(data: PathBuf) -> Headless {
    let cell =
        sky_game::setup::load_cell(&data, None, None, "RiftenRaggedFlagon").expect("the tavern");
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    // Lines end after their files' length.
    config.audio = Some(Box::new(FakeAudio::timed));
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
    r
}

fn steps(r: &mut Headless, frames: usize) {
    for _ in 0..frames {
        r.step(&Input::default());
    }
}

fn tap(r: &mut Headless, key: KeyCode) {
    r.step(&Input::press(key));
    r.step(&Input::release(key));
}

fn audio(s: &Session<FakeAudio>) -> &FakeAudio {
    &s.audio().expect("audio").out
}

/// The voice of the line Vex is saying (her own files).
fn her_voice(r: &Headless) -> Option<VoiceId> {
    let a = audio(&r.session);
    a.playing
        .iter()
        .find(|(_, p)| p.1.category == VOICE_CATEGORY && p.0.contains("vex"))
        .or_else(|| {
            a.playing
                .iter()
                .find(|(_, p)| p.1.category == VOICE_CATEGORY)
        })
        .map(|(&id, _)| id)
}

/// Whether the movie shows its subtitle.
fn subtitle_visible(r: &mut Headless) -> bool {
    let hud = r.session.ui_mut().and_then(|u| u.hud()).expect("hud");
    let m = hud.menu_mut();
    let root = "_root.HUDMovieBaseInstance.HudElements";
    let Value::Number(n) = m.get(&format!("{root}.length")) else {
        panic!("no HudElements");
    };
    (0..n as usize)
        .find(|i| m.get(&format!("{root}.{i}._name")) == Value::String("SubtitleTextHolder".into()))
        .map(|i| m.get(&format!("{root}.{i}._visible")) == Value::Bool(true))
        .expect("the subtitle's part")
}

fn subtitle(r: &mut Headless) -> Option<String> {
    let hud = r.session.ui_mut().and_then(|u| u.hud()).expect("hud");
    hud.shown_subtitle().map(str::to_owned)
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn a_line_waits_under_the_inventory_and_ends_after_its_voice() {
    let Ok(data) = std::env::var("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let mut r = flagon(data);
    r.until("the start", 180, |s, _| s.runtime().is_some() && s.stands());
    r.until("the menus", 60, |s, _| s.talk_to(VEX));
    r.until("her line", 30, |s, _| {
        audio(s)
            .playing
            .values()
            .any(|p| p.1.category == VOICE_CATEGORY)
    });
    steps(&mut r, 20);
    let voice = her_voice(&r).expect("speaking");
    let said = subtitle(&mut r).expect("a subtitle");
    assert!(subtitle_visible(&mut r));
    tap(&mut r, KeyCode::KeyI);
    assert!(r.session.world_paused(), "the inventory");
    steps(&mut r, 2);
    assert!(!subtitle_visible(&mut r), "put away");
    let at = audio(&r.session).played_seconds(voice).expect("playing");
    // Far longer than any line.
    steps(&mut r, 1800);
    assert_eq!(audio(&r.session).played_seconds(voice), Some(at), "held");
    assert!(audio(&r.session).categories[&VOICE_CATEGORY].1);
    tap(&mut r, KeyCode::Tab);
    r.until("the inventory gone", 10, |s, _| !s.world_paused());
    steps(&mut r, 2);
    assert_eq!(subtitle(&mut r).as_ref(), Some(&said), "given back");
    assert!(subtitle_visible(&mut r));
    let on = audio(&r.session).played_seconds(voice).expect("playing on");
    assert!(on > at, "{on} {at}");
    // The voice ends, and the line 0.5 s after it.
    let mut frames = 0;
    while audio(&r.session).playing.contains_key(&voice) {
        r.step(&Input::default());
        frames += 1;
        assert!(frames < 1800, "the voice never ended");
    }
    let mut after = 0;
    while subtitle(&mut r).as_ref() == Some(&said) {
        r.step(&Input::default());
        after += 1;
        assert!(after < 600, "the line never ended");
    }
    let pause = after as f32 * DT;
    assert!(
        (pause - sky_game::dialogue::LINE_PAUSE).abs() < 0.05,
        "{pause}"
    );
}
