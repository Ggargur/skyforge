//! A word wall played through on the real game data, as
//! `WordWallTriggerScript` has it: the player stands before the wall,
//! looks at it, learns the word, unlocks it with a dragon soul and shouts.
//! `SKYRIM_DATA=... cargo test -p sky-game --test it word_wall_real:: -- --ignored`

use std::path::PathBuf;
use std::time::Duration;

use glam::Vec3;
use sky_game::adapt::EYE_HEIGHT;
use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::keys::KeyAction;
use sky_game::session::{Input, Session, SessionConfig};
use sky_game::sink::RecordingScene;
use sky_loadorder::GlobalFormId;

use crate::common::Headless;

/// The wall of High Gate Ruins: its shout's global, the first word, the
/// marker the script looks for and the loop it enables by that word.
const SHOUT_GLOBAL: GlobalFormId = GlobalFormId(0x70976);
const WORD: GlobalFormId = GlobalFormId(0x6029A);
const MARKER: Vec3 = Vec3::new(10.6, -1206.5, -177.1);
const WORD_SOUND: GlobalFormId = GlobalFormId(0x70B16);
/// A spot on the floor before the marker.
const FEET: Vec3 = Vec3::new(31.0, -1263.0, -170.0);

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_word_wall_teaches_its_word_and_the_shout_can_be_used() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let cell = sky_game::setup::load_cell(&data, None, None, "HighGateRuins03").expect("load");
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(|_| FakeAudio::default()));
    config.ui.on = false;
    config.lod = false;
    // The player flies in and is set down once the scripts run, so that
    // the trigger sees it come in.
    let eye = FEET + Vec3::Z * EYE_HEIGHT;
    let to = MARKER - eye;
    config.fly = true;
    config.start_pos = Some(eye);
    let pitch = (to.z / to.length()).asin().to_degrees();
    config.look = Some((to.y.atan2(to.x).to_degrees(), pitch));
    let mut r = Headless {
        session: Session::interior(cell, config),
        scene: RecordingScene::default(),
        dir,
    };
    let steps = |r: &mut Headless, n: usize| {
        for _ in 0..n {
            r.step(&Input::default());
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    r.until("the scripts", 120, |s, _| s.runtime().is_some());
    steps(&mut r, 120);
    r.step(&Input::action(KeyAction::ToggleFly));
    r.until("the word", 60, |s, _| {
        std::thread::sleep(Duration::from_millis(2));
        s.runtime().is_some_and(|rt| rt.is_word_known(WORD))
    });
    steps(&mut r, 60);

    let rt = r.session.runtime_mut().expect("runtime");
    assert_eq!(rt.global(SHOUT_GLOBAL), Some(1.0), "the next wall's word");
    assert_eq!(rt.query_stat("Words Of Power Learned"), 1);
    assert!(rt.is_disabled(WORD_SOUND), "the chant ends");
    assert!(!rt.is_word_unlocked(WORD));
    let me = rt.player();
    rt.set_actor_value(me, "dragonsouls", 1.0);
    assert!(rt.unlock_word_with_soul(WORD), "a soul unlocks it");
    assert_eq!(rt.actor_value(me, "dragonsouls"), Some(0.0));
    let world = r.session.world().clone();
    let rt = r.session.runtime_mut().expect("runtime");
    let shout = world
        .ids_with_signature(*b"SHOU")
        .into_iter()
        .find(|&s| {
            rt.shout_def(s)
                .is_some_and(|d| d.words.first().is_some_and(|w| w.word == Some(WORD)))
        })
        .expect("the word's shout");
    assert!(rt.equip_shout(me, shout));
    assert_eq!(rt.voice_recovery(me), 0.0);
    r.step(&Input::action(KeyAction::Shout(true)));
    steps(&mut r, 6);
    r.step(&Input::action(KeyAction::Shout(false)));
    steps(&mut r, 60);
    let rt = r.session.runtime().expect("runtime");
    assert!(rt.voice_recovery(me) > 0.0, "shouted");
}
