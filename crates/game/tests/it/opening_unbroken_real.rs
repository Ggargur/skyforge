//! The opening from a new game to stage 160 on the real data, with no load
//! and no stage set: the ride, the line, the first execution, the block,
//! Alduin's flight and landing and the player up again. Then the same run
//! is taken up from saves made on the way.

use std::path::Path;

use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::exterior::open_worldspace;
use sky_game::session::new_game::OPENING_QUEST;
use sky_game::session::{Input, Session, SessionConfig};
use sky_game::sink::{NoRender, RecordingScene, SceneSink};
use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

use crate::common::Headless;

/// Aliases of `MQ101`.
const ALDUIN: u32 = 30;
const HEADSMAN: u32 = 47;
const RALOF: u32 = 12;
/// `GameHour` in `Skyrim.esm`.
const GAME_HOUR: GlobalFormId = GlobalFormId(0x38);
/// Where `MQ101AlduinPerch1` lands the dragon, on the tower.
const PERCH: glam::Vec3 = glam::Vec3::new(16642.99, -81298.53, 9143.19);
/// Over an hour of play at fifteen frames a second: the run takes 60,000.
const MAX_FRAMES: u32 = 120_000;

fn done(s: &Session<FakeAudio>, stage: u16) -> bool {
    s.runtime()
        .and_then(|rt| rt.quest(OPENING_QUEST))
        .is_some_and(|q| q.stages_done.contains(&stage))
}

fn alias(r: &Headless, id: u32) -> GlobalFormId {
    let rt = r.session.runtime().expect("scripts");
    rt.alias_ref(OPENING_QUEST, id).expect("alias filled")
}

fn position(r: &Headless, id: GlobalFormId) -> glam::Vec3 {
    let rt = r.session.runtime().expect("scripts");
    rt.position(id).expect("placed").into()
}

/// A frame of a fifteenth of a second.
fn step(r: &mut Headless, input: &Input) {
    r.session
        .step(1.0 / 15.0, input, &mut r.scene, &mut NoRender);
    r.session.presented(r.scene.load_stats());
    std::thread::sleep(std::time::Duration::from_millis(2));
}

fn run_to(r: &mut Headless, stage: u16) {
    let mut frames = 0;
    while !done(&r.session, stage) {
        let stages = r
            .session
            .runtime()
            .and_then(|rt| rt.quest(OPENING_QUEST))
            .map(|q| q.stages_done);
        assert!(frames < MAX_FRAMES, "no stage {stage}: {stages:?}");
        step(r, &Input::default());
        frames += 1;
    }
}

/// F5 once the save is written, kept aside as `name`. The chargen lock the
/// opening has on saving is lifted, and put back.
fn save_as(r: &mut Headless, name: &str) {
    let rt = r.session.runtime_mut().expect("scripts");
    let mut chargen = 0;
    rt.edit_controls(|c| {
        chargen = c.chargen;
        c.chargen = 0;
    });
    let path = r.save_path();
    let _ = std::fs::remove_file(&path);
    step(r, &Input::press(KeyCode::F5));
    r.until("the save to be written", 30, |_, _| path.exists());
    let kept = r.dir.path().join(name);
    std::fs::copy(&path, kept).expect("kept");
    let rt = r.session.runtime_mut().expect("scripts");
    rt.edit_controls(|c| c.chargen = chargen);
}

/// Loads the save kept as `name` over the running game.
fn load(r: &mut Headless, name: &str, before: u16) {
    std::fs::copy(r.dir.path().join(name), r.save_path()).expect("copied");
    step(r, &Input::press(KeyCode::F9));
    let mut frames = 0;
    while done(&r.session, before) || r.session.world_paused() {
        assert!(frames < 6000, "{name} did not load");
        step(r, &Input::default());
        frames += 1;
    }
}

/// Whether the dragon is at its perch. Its touch-down slides it a way over
/// the roof.
fn on_the_tower(r: &Headless) -> bool {
    let at = position(r, alias(r, ALDUIN));
    at.distance(PERCH) < 1000.0 && at.z > 9000.0
}

/// The dragon is on the tower by stage 140, where the reactions to it
/// begin. Stage 120 is only the sight of it.
fn the_dragon_lands(r: &mut Headless) {
    let (mut landed, mut frames) = (false, 0);
    while !done(&r.session, 140) {
        assert!(frames < MAX_FRAMES, "no stage 140");
        step(r, &Input::default());
        landed |= on_the_tower(r);
        frames += 1;
    }
    assert!(
        landed,
        "not on the tower: {}",
        position(r, alias(r, ALDUIN))
    );
}

/// The headsman raises his axe at the dragon's landing: the quest's
/// `NextClip`, which its registration for `FlightLanding` plays.
fn the_dragon_lands_and_the_headsman_hears_it(r: &mut Headless) {
    let headsman = alias(r, HEADSMAN);
    let raised = |r: &Headless| {
        let playing = r.session.playing(headsman);
        playing.iter().any(|c| c.contains("raiseaxe"))
    };
    let mut frames = 0;
    while !(raised(r) && on_the_tower(r)) {
        assert!(
            frames < MAX_FRAMES && !done(&r.session, 140),
            "no axe raised on the tower: {:?}",
            r.session.playing(headsman)
        );
        step(r, &Input::default());
        frames += 1;
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_new_game_reaches_stage_160_with_no_load_and_from_saves_on_the_way() {
    let Ok(data) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let setup = open_worldspace(Path::new(&data), None, None, "Tamriel", (0, 0)).expect("Tamriel");
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(FakeAudio::timed));
    config.ui.on = false;
    config.lod = false;
    let mut r = Headless {
        session: Session::exterior(setup, config),
        scene: RecordingScene::default(),
        dir,
    };
    r.session.start_opening_when_ready();

    // Stage 0's script sets the morning: it holds against the clock.
    run_to(&mut r, 12);
    let rt = r.session.runtime().expect("scripts");
    let hour = rt.global(GAME_HOUR).expect("GameHour");
    assert!((7.0..7.5).contains(&hour), "{hour}");

    run_to(&mut r, 95);
    save_as(&mut r, "walking");
    // The one the player is under no truce with must not turn on it.
    let ralof = alias(&r, RALOF);
    run_to(&mut r, 99);
    save_as(&mut r, "flying");
    the_dragon_lands_and_the_headsman_hears_it(&mut r);
    save_as(&mut r, "on-the-tower");
    let me = r.session.runtime().expect("scripts").player();
    let up = |r: &mut Headless| {
        run_to(r, 160);
        let mut frames = 0;
        while r.session.player_on_furniture().is_some() || !r.session.player_controls().movement {
            assert!(frames < 3000, "not up");
            step(r, &Input::default());
            frames += 1;
        }
        for _ in 0..90 {
            step(r, &Input::default());
        }
        let rt = r.session.runtime().expect("scripts");
        assert!(!rt.is_dead(me), "the player died");
        assert_ne!(rt.combat_target(ralof), Some(me), "Ralof turned");
    };
    up(&mut r);

    load(&mut r, "flying", 120);
    // The save keeps the quest's registration for the landing. The clip is
    // not looked at: the headsman's graph is not saved, and may not be back
    // in its wait by the time the dragon lands.
    let alduin = alias(&r, ALDUIN);
    let rt = r.session.runtime().expect("scripts");
    assert!(rt.wants_animation_events(alduin), "registration lost");
    the_dragon_lands(&mut r);
    up(&mut r);
    load(&mut r, "on-the-tower", 140);
    up(&mut r);
    load(&mut r, "walking", 99);
    the_dragon_lands_and_the_headsman_hears_it(&mut r);
    up(&mut r);
}
