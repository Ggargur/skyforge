//! A new game on the real data (`--new-game`): the opening quest runs by
//! itself to the point where the carts would set off.

use std::path::Path;
use std::time::{Duration, Instant};

use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::exterior::open_worldspace;
use sky_game::session::new_game::OPENING_QUEST;
use sky_game::session::{Session, SessionConfig};
use sky_game::sink::RecordingScene;

use crate::common::Headless;

/// Stage 10 moves the player to the opening's start, stage 12 comes from
/// the horses' `OnCellLoad` once that cell is in, and the ride's scene
/// sets 15.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_new_game_reaches_stage_15_of_the_opening_by_itself() {
    let Ok(data) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let setup =
        open_worldspace(Path::new(&data), None, None, "Tamriel", (0, 0)).expect("Tamriel");
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.path().to_path_buf();
    config.saves.autosave = false;
    let log = GameLog::new(None).expect("log");
    config.scripts = Some(log.clone());
    config.audio = Some(Box::new(|_| FakeAudio::default()));
    config.ui.on = false;
    config.lod = false;
    let mut r = Headless {
        session: Session::exterior(setup, config),
        scene: RecordingScene::default(),
        dir,
    };
    r.session.start_opening_when_ready();

    let done = |s: &Session<FakeAudio>| {
        s.runtime()
            .and_then(|rt| rt.quest(OPENING_QUEST))
            .map_or_else(Vec::new, |q| q.stages_done)
    };
    let end = Instant::now() + Duration::from_secs(400);
    let mut seen = Vec::new();
    while !seen.contains(&15) {
        assert!(Instant::now() < end, "stuck at stages {seen:?}");
        r.step(&Default::default());
        seen = done(&r.session);
        std::thread::sleep(Duration::from_millis(8));
    }
    for stage in [0, 10, 12, 15] {
        assert!(seen.contains(&stage), "stage {stage} missing: {seen:?}");
    }
    // Stage 12's script waits for the carts' 3D, then ties them to the
    // horses: it got past the wait (the native itself is not bound yet).
    let tether = "ObjectReference.TetherToHorse";
    while !log.summary().unbound_natives.contains_key(tether) {
        assert!(Instant::now() < end, "still waiting for the carts");
        r.step(&Default::default());
        std::thread::sleep(Duration::from_millis(8));
    }
    // The script's move took the player out of the cells it started in.
    let at = r.session.camera().position;
    assert!(at.truncate().length() > 20_000.0, "{at}");
    let summary = log.summary();
    eprintln!("stages {seen:?}, player at {at}\n{summary:#?}");
}
