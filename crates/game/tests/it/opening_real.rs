//! A new game on the real data (`--new-game`): the opening quest runs by
//! itself to the point where the carts would set off.

use std::path::Path;
use std::time::{Duration, Instant};

use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::exterior::open_worldspace;
use sky_game::session::new_game::OPENING_QUEST;
use sky_game::session::{Input, Pointer, Session, SessionConfig};
use sky_game::sink::RecordingScene;
use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

use crate::common::Headless;

/// `SittingAngleLimit` in `Skyrim.esm`.
const SITTING_ANGLE_LIMIT: GlobalFormId = GlobalFormId(0x0007_F8F0);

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
    let setup = open_worldspace(Path::new(&data), None, None, "Tamriel", (0, 0)).expect("Tamriel");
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
    // A new game is black from its first frame.
    let mut black = r.step(&Default::default()).fade;
    assert_eq!(black, 1.0);

    let done = |s: &Session<FakeAudio>| {
        s.runtime()
            .and_then(|rt| rt.quest(OPENING_QUEST))
            .map_or_else(Vec::new, |q| q.stages_done)
    };
    let end = Instant::now() + Duration::from_secs(400);
    let mut seen = Vec::new();
    while !seen.contains(&15) {
        assert!(Instant::now() < end, "stuck at stages {seen:?}");
        let fade = r.step(&Default::default()).fade;
        // Never shown and black again: no frame of the world slips in
        // before the script's black.
        assert!(fade <= black, "{black} then {fade}");
        black = fade;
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
        let fade = r.step(&Default::default()).fade;
        assert!(fade <= black, "{black} then {fade}");
        black = fade;
        std::thread::sleep(Duration::from_millis(8));
    }
    // The script's move took the player out of the cells it started in.
    let at = r.session.camera().position;
    assert!(at.truncate().length() > 20_000.0, "{at}");
    // Stage 10 took the controls; looking is left, within the seat's limit.
    let rt = r.session.runtime().expect("scripts");
    let c = r.session.player_controls();
    assert!(!c.movement && !c.fighting && !c.menu && !c.cam_switch && !c.sneaking);
    assert!(c.looking && !c.saving && !c.waiting && !c.arms);
    let limit = rt.global(SITTING_ANGLE_LIMIT).expect("SittingAngleLimit");
    assert!((limit - 2.618).abs() < 1e-3, "{limit}");

    // The fade: 14 seconds black, then 15 to fade in.
    let mut levels = Vec::new();
    loop {
        assert!(Instant::now() < end, "still black: {:?}", levels.last());
        let fade = r.step(&Default::default()).fade;
        assert!(fade <= black, "{black} then {fade}");
        black = fade;
        levels.push(fade);
        if fade == 0.0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(levels.iter().any(|&l| l > 0.2 && l < 0.8), "no fade in");

    // The movement keys do nothing.
    let feet = r.step(&Default::default()).camera.position.truncate();
    r.step(&Input::press(KeyCode::KeyW));
    for _ in 0..60 {
        r.step(&Default::default());
    }
    let after = r.step(&Input::release(KeyCode::KeyW)).camera.position;
    assert!(after.truncate().distance(feet) < 1.0, "{after}");
    // The look stops at the limit.
    let seat = r.session.runtime().and_then(|rt| rt.seat_heading());
    let seat = seat.expect("a seat");
    let turn = Input {
        pointer: vec![Pointer::Motion {
            dx: 100_000.0,
            dy: 0.0,
        }],
        ..Input::default()
    };
    let yaw = r.step(&turn).camera.yaw;
    let off = (yaw - seat).sin().atan2((yaw - seat).cos()).abs();
    assert!(off <= limit + 1e-3, "{off} past {limit}");

    // Stage 160 (up from the block) gives movement back and ends the cart
    // HUD; stage 240 (hands cut free) gives everything.
    let rt = r.session.runtime_mut().expect("scripts");
    assert!(rt.set_stage(OPENING_QUEST, 160));
    r.until("movement to be given back", 60, |s, _| {
        let c = s.player_controls();
        c.movement && c.looking && c.sneaking && c.hud_mode.is_none()
    });
    let rt = r.session.runtime_mut().expect("scripts");
    assert!(rt.set_stage(OPENING_QUEST, 240));
    r.until("everything to be given back", 60, |s, _| {
        let c = s.player_controls();
        c.movement && c.fighting && c.cam_switch && c.menu && c.activate && c.journal_tabs && c.arms
    });

    let summary = log.summary();
    for name in summary.unbound_natives.keys() {
        assert!(
            !name.contains("Controls") && !name.contains("FadeOutGame"),
            "{name}"
        );
    }
    eprintln!("stages {seen:?}, player at {at}\n{summary:#?}");
}
