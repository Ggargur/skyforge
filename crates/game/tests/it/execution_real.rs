//! The first execution in Helgen's square on the real data: from the
//! line-up, `MQ101Scene4`, the alias packages, the block's script and the
//! block's clips take the opening on to stage 160 with nothing set by hand
//! after the line. Saves made on the way load and go on.

use std::path::Path;

use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::exterior::open_worldspace;
use sky_game::session::new_game::OPENING_QUEST;
use sky_game::session::{Input, Session, SessionConfig};
use sky_game::sink::{NoRender, RecordingScene, SceneSink};
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::form_handle;
use winit::keyboard::KeyCode;

use crate::common::Headless;

/// `ExecutionerChoppingBlock` in Helgen's square.
const BLOCK: GlobalFormId = GlobalFormId(0x000A_A7CC);
/// Aliases of `MQ101`.
const PRISONER: u32 = 38;
const CAPTAIN: u32 = 36;
const LOKIR: u32 = 14;
const HEADSMAN: u32 = 47;
/// `MQ101Scene4`, the execution.
const EXECUTION_SCENE: GlobalFormId = GlobalFormId(0x000C_D68E);
/// Over half an hour of play: the longest leg takes under 25,000.
const MAX_FRAMES: u32 = 40_000;

fn done(s: &Session<FakeAudio>, stage: u16) -> bool {
    s.runtime()
        .and_then(|rt| rt.quest(OPENING_QUEST))
        .is_some_and(|q| q.stages_done.contains(&stage))
}

fn alias(r: &Headless, id: u32) -> GlobalFormId {
    let rt = r.session.runtime().expect("scripts");
    rt.alias_ref(OPENING_QUEST, id).expect("alias filled")
}

/// Frames of a fifteenth of a second until `stage` is done: the scene
/// talks for minutes before the execution.
fn run_to(r: &mut Headless, stage: u16) {
    let mut frames = 0;
    while !done(&r.session, stage) {
        let rt = r.session.runtime().expect("scripts");
        if frames >= MAX_FRAMES {
            let lokir = alias(r, LOKIR);
            panic!(
                "no stage {stage}: the scene is at {:?}; Lokir dead {} at {:?} plays {:?}",
                rt.scene_phase(EXECUTION_SCENE),
                rt.is_dead(lokir),
                rt.position(lokir),
                r.session.playing(lokir)
            );
        }
        step(r);
        frames += 1;
    }
}

fn step(r: &mut Headless) {
    r.session
        .step(1.0 / 15.0, &Default::default(), &mut r.scene, &mut NoRender);
    r.session.presented(r.scene.load_stats());
    std::thread::sleep(std::time::Duration::from_millis(2));
}

fn plays(r: &Headless, actor: GlobalFormId, clip: &str) -> bool {
    let playing = r.session.playing(actor);
    playing
        .iter()
        .any(|p| p.to_ascii_lowercase().contains(clip))
}

fn on_block(r: &Headless) -> bool {
    r.session.player_on_furniture() == Some(BLOCK)
}

fn save(r: &mut Headless) -> std::time::SystemTime {
    let path = r.save_path();
    let before = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    r.step(&Input::press(KeyCode::F5));
    r.until("the save to be written", 30, |_, _| {
        std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .is_some_and(|t| Some(t) != before)
    });
    std::fs::metadata(&path)
        .expect("saved")
        .modified()
        .expect("time")
}

/// Loads over the running game, and waits for the walk to have put the
/// player back on the block.
fn load_and_lie_down(r: &mut Headless) {
    r.step(&Input::press(KeyCode::F9));
    r.until("the load to take the player off", 60, |s, _| {
        s.player_on_furniture().is_none()
    });
    let mut frames = 0;
    while !on_block(r) {
        assert!(frames < 3000, "not on the block again: {}", at(r));
        step(r);
        frames += 1;
    }
}

/// The frame's camera, the game standing still.
fn view(r: &mut Headless) -> sky_render::FlyCamera {
    r.session
        .step(0.0, &Default::default(), &mut r.scene, &mut NoRender)
        .camera
}

fn seen_from_the_block(r: &mut Headless) {
    let seen = view(r);
    let feet = at(r);
    let over = seen.position.z - feet.z;
    assert!((20.0..60.0).contains(&over), "the eye {over} over the feet");
    let along = seen.position.truncate().distance(feet.truncate());
    assert!((60.0..130.0).contains(&along), "{along}");
    // The first person camera's: some 40 degrees over and 27 up.
    assert!((0.5..0.9).contains(&seen.roll.abs()), "roll {}", seen.roll);
    assert!((0.3..0.65).contains(&seen.pitch), "pitch {}", seen.pitch);
    let body = sky_game::player_body::PLAYER_KEY;
    assert!(!r.scene.instances.iter().any(|i| i.model == body));
}

fn at(r: &Headless) -> glam::Vec3 {
    let rt = r.session.runtime().expect("scripts");
    rt.position(rt.player()).expect("placed").into()
}

fn at_of(r: &Headless, id: GlobalFormId) -> Option<[f32; 3]> {
    r.session.runtime().and_then(|rt| rt.position(id))
}

/// Frames until `what`.
fn wait(r: &mut Headless, name: &str, what: impl Fn(&Headless) -> bool) {
    let mut frames = 0;
    while !what(r) {
        assert!(frames < 6000, "no {name}: {}", at(r));
        step(r);
        frames += 1;
    }
}

/// From stage 95, no stage set by hand: the player's package has it take
/// the block, its clips and the block's script set 98, the scene 100.
/// Alduin flies over (#288), the next scene sets 120 to 150 and the events
/// of the player's own clips 145 and 160.
fn the_player_goes_down_on_the_block(r: &mut Headless) {
    wait(r, "player on the block", on_block);
    let me = r.session.runtime().expect("scripts").player();
    // Going down, before the scripts have 98: a load lies down again.
    assert!(!done(&r.session, 98));
    save(r);
    wait(r, "stage 98", |r| done(&r.session, 98));
    load_and_lie_down(r);
    assert!(!done(&r.session, 98), "the load is from before");
    wait(r, "chop", |r| plays(r, me, "executioneechop"));
    wait(r, "stage 100", |r| done(&r.session, 100));
    assert!(plays(r, me, "executioneechop"));
    wait(r, "the head on its side", |r| {
        plays(r, me, "idleonblockplayer")
    });
    for _ in 0..15 {
        step(r);
    }
    // `FurnitureForce1stPerson`: low over the block, rolled and looking up
    // at the headsman, with no body to fill the view.
    seen_from_the_block(r);

    // Lying there, the AI still driving.
    save(r);
    // Death on the block lets go of it. Here, before the dragon's part:
    // later its shouts throw the player about and others talk to it.
    r.session.runtime_mut().expect("scripts").kill(me, None);
    wait(r, "the dead off it", |r| {
        r.session.player_on_furniture().is_none() && !r.session.player_controls().ai_driven
    });
    assert_eq!(view(r).roll, 0.0, "the dead keep the head's view");
    load_and_lie_down(r);
    wait(r, "chop", |r| plays(r, me, "executioneechop"));
    wait(r, "the head on its side again", |r| {
        plays(r, me, "idleonblockplayer")
    });
    for _ in 0..15 {
        step(r);
    }
    seen_from_the_block(r);
    wait(r, "stage 140", |r| done(&r.session, 140));
    assert!(on_block(r), "up before the pose ended");
    // Handed back on the block: a save now could not be gone on from.
    let saved = std::fs::metadata(r.save_path())
        .and_then(|m| m.modified())
        .ok();
    r.step(&Input::press(KeyCode::F5));
    for _ in 0..30 {
        step(r);
    }
    let now = std::fs::metadata(r.save_path())
        .and_then(|m| m.modified())
        .ok();
    assert_eq!(saved, now, "saved on the block");
    wait(r, "stage 145", |r| done(&r.session, 145));
    wait(r, "stage 160", |r| done(&r.session, 160));
    wait(r, "player up", |r| {
        r.session.player_on_furniture().is_none()
    });
    for _ in 0..90 {
        step(r);
    }
    let c = r.session.player_controls();
    assert!(c.movement && c.looking && !c.ai_driven, "{c:?}");
    // The view from before is back: level, from the standing eye.
    let up = view(r);
    let over = up.position.z - at(r).z;
    assert!(up.roll == 0.0 && over > 90.0, "{over} {}", up.roll);
    assert!(up.pitch.abs() < 0.1, "left looking {} up", up.pitch);
    // A shout of the dragon's may have him in the air just now.
    wait(r, "player on the ground", |r| r.session.player_grounded());
    let up = at(r);
    r.step(&Input::press(KeyCode::KeyS));
    for _ in 0..30 {
        step(r);
    }
    r.step(&Input::release(KeyCode::KeyS));
    assert!(at(r).distance(up) > 20.0, "stuck at {up}");

    // Just after 160.
    save(r);
    r.step(&Input::press(KeyCode::F9));
    for _ in 0..300 {
        step(r);
    }
    assert!(done(&r.session, 160) && r.session.player_on_furniture().is_none());
    assert!(r.session.player_controls().movement);
}

/// The opening with the ride skipped: the player off its cart and set
/// where an unbroken run lines it up, at stage 70.
pub(crate) fn lined_up(data: &Path) -> Headless {
    let setup = open_worldspace(data, None, None, "Tamriel", (0, 0)).expect("Tamriel");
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
    r.until("the carts to be boarded", 400, |s, _| {
        s.runtime().is_some_and(|rt| !rt.riders().is_empty())
    });
    let rt = r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    let object = |id| ObjRef::new(form_handle(id), "ObjectReference");
    let block = glam::Vec3::from(rt.position(BLOCK).expect("the block"));
    // Everybody off the carts, about where an unbroken run lines up.
    let line = glam::vec3(15216.0, -81424.0, 8203.0);
    let lokir = rt.alias_ref(OPENING_QUEST, LOKIR);
    let riders: Vec<_> = rt.riders().iter().map(|&(rider, _)| rider).collect();
    for (i, &rider) in riders.iter().enumerate() {
        rt.leave_vehicle(rider);
        let spread = glam::vec3((i % 4) as f32 * 80.0, (i / 4) as f32 * 80.0, 0.0);
        let off = line - block
            + if rider == me {
                glam::Vec3::ZERO
            } else {
                spread
            };
        let args = vec![
            Value::Object(object(BLOCK)),
            Value::Float(off.x),
            Value::Float(off.y),
            Value::Float(off.z),
            Value::Bool(false),
        ];
        rt.vm_mut().call_method(object(rider), "MoveTo", args);
    }
    r.until("the player in the square", 120, |s, _| !s.world_paused());
    for _ in 0..120 {
        r.step(&Default::default());
    }
    // A stage of the ride: the headsman takes the block from 30 on.
    let rt = r.session.runtime_mut().expect("scripts");
    assert!(rt.set_stage(OPENING_QUEST, 30));
    for _ in 0..60 {
        r.step(&Default::default());
    }
    // The cart idles a leg of the ride would have ended. Lokir is left as
    // he is: he runs from the line and is shot.
    let rt = r.session.runtime_mut().expect("scripts");
    for &rider in riders.iter().filter(|&&a| Some(a) != lokir) {
        let _ = rt.vm_mut().call_static(
            "Debug",
            "SendAnimationEvent",
            vec![
                Value::Object(object(rider)),
                Value::from("IdleForceDefaultState"),
            ],
        );
    }
    let rt = r.session.runtime_mut().expect("scripts");
    assert!(rt.set_stage(OPENING_QUEST, 70));
    // The stage's fragment starts the arrival's scene, which would wait for
    // the carts' stages this start skipped, the headsman held where it put
    // him for as long.
    for _ in 0..60 {
        r.step(&Default::default());
    }
    let rt = r.session.runtime_mut().expect("scripts");
    assert!(rt.stop_scene(GlobalFormId(0x0004_679B)));
    r
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_first_prisoner_is_beheaded_and_the_scene_goes_on() {
    let Ok(data) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let mut r = lined_up(Path::new(&data));
    run_to(&mut r, 85);
    let [prisoner, captain, headsman] = [PRISONER, CAPTAIN, HEADSMAN].map(|a| alias(&r, a));

    // The script's one `PlayIdle` on the prisoner reaches the other two.
    let mut frames = 0;
    while !(plays(&r, prisoner, "executioneechop")
        && plays(&r, headsman, "executionerchop")
        && plays(&r, captain, "executionguardchop"))
    {
        assert!(
            frames < MAX_FRAMES,
            "no chop: {:?}",
            [prisoner, headsman, captain].map(|a| (r.session.playing(a), at_of(&r, a)))
        );
        step(&mut r);
        frames += 1;
    }
    // The stages were skipped, so saving is still refused.
    let rt = r.session.runtime_mut().expect("scripts");
    rt.edit_controls(|c| c.chargen = 0);
    r.step(&Input::press(KeyCode::F5));
    let save = r.save_path();
    r.until("the save to be written", 30, |_, _| save.exists());
    assert!(!r.session.runtime().expect("scripts").is_dead(prisoner));

    // The headsman's swing is as long as the prisoner's part in it: he is
    // still at it when the head has come off and the prisoner is dead.
    let mut frames = 0;
    while !r.session.runtime().expect("scripts").is_dead(prisoner) {
        assert!(frames < MAX_FRAMES, "the prisoner lives");
        step(&mut r);
        frames += 1;
    }
    assert!(plays(&r, headsman, "executionerchop"), "no swing");
    run_to(&mut r, 90);
    // Loaded over the running game, mid-swing: the axe comes down again.
    r.step(&Input::press(KeyCode::F9));
    r.until("the save to load", 120, |s, _| {
        s.runtime().is_some_and(|rt| !rt.is_dead(prisoner))
    });
    run_to(&mut r, 90);
    let rt = r.session.runtime().expect("scripts");
    assert!(rt.is_dead(prisoner), "the prisoner lives");
    assert!(!rt.is_dead(captain) && !rt.is_dead(headsman));
    run_to(&mut r, 95);
    let rt = r.session.runtime().expect("scripts");
    for id in [captain, headsman, rt.player()] {
        assert_eq!(rt.combat_target(id), None, "{id:?} fights");
    }
    the_player_goes_down_on_the_block(&mut r);
}
