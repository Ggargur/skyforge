//! A menu that stops the world holds the voices and their lines (issue
//! #525, playtest point 39): Vex's hello in the Ragged Flagon, with the
//! inventory opened halfway. Needs a GPU and SKYRIM_DATA.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it menu_voices_real:: -- --ignored --nocapture
//! ```

use sky_audio::VoiceId;
use sky_game::audio::AudioOut;
use sky_game::audio::bank::VOICE_CATEGORY;
use sky_game::audio::fake::FakeAudio;
use sky_game::session::{Input, Session};
use sky_loadorder::GlobalFormId;
use sky_ui::Value;
use winit::keyboard::KeyCode;

use crate::common::real::{Place, start};
use crate::common::{DT, Headless};

const VEX: GlobalFormId = GlobalFormId(0x0002_8938);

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
    let cell = Place::Cell("RiftenRaggedFlagon");
    let Some(mut r) = start(cell, |c| {
        c.ui.on = true;
        // Lines end after their files' length.
        c.audio = Some(Box::new(FakeAudio::timed));
    }) else {
        return;
    };
    r.until("the menus", 60, |s, _| s.talk_to(VEX));
    r.until("her line", 30, |s, _| {
        audio(s)
            .playing
            .values()
            .any(|p| p.1.category == VOICE_CATEGORY)
    });
    r.wait(20);
    let voice = her_voice(&r).expect("speaking");
    let said = subtitle(&mut r).expect("a subtitle");
    assert!(subtitle_visible(&mut r));
    r.tap(KeyCode::KeyI);
    assert!(r.session.world_paused(), "the inventory");
    r.wait(2);
    assert!(!subtitle_visible(&mut r), "put away");
    let at = audio(&r.session).played_seconds(voice).expect("playing");
    // Far longer than any line.
    r.wait(1800);
    assert_eq!(audio(&r.session).played_seconds(voice), Some(at), "held");
    assert!(audio(&r.session).categories[&VOICE_CATEGORY].1);
    r.tap(KeyCode::Tab);
    r.until("the inventory gone", 10, |s, _| !s.world_paused());
    r.wait(2);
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
