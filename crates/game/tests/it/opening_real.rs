//! A new game on the real data (`--new-game`): the opening quest runs by
//! itself to the point where the carts would set off.

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, Instant};

use sky_game::adapt::actor_key;
use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::exterior::open_worldspace;
use sky_game::session::new_game::OPENING_QUEST;
use sky_game::session::{Input, Pointer, Session, SessionConfig};
use sky_game::sink::RecordingScene;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::form_handle;
use sky_runtime::tether::Tether;
use winit::keyboard::KeyCode;

use crate::common::Headless;

/// `SittingAngleLimit` in `Skyrim.esm`.
const SITTING_ANGLE_LIMIT: GlobalFormId = GlobalFormId(0x0007_F8F0);

/// Natives the opening's scripts call from stage 15 to 160 that are bound.
const BOUND: &[&str] = &[
    "Cell.IsInterior",
    "FormList.Find",
    "Game.SetPlayerAIDriven",
    "Game.RequestAutoSave",
    "Game.RequestSave",
    "Game.UsingGamepad",
    "Message.ShowAsHelpMessage",
    "ObjectReference.GetWorldSpace",
    "ObjectReference.MoveToMyEditorLocation",
    "ObjectReference.getDistance",
];

/// The stages from the ride to the block, forced one after another, and
/// the save the scripts ask for on the way.
fn the_arrival_and_the_block_save_and_say_how_to_move(r: &mut Headless) {
    let stages = [
        20, 22, 30, 32, 35, 37, 40, 41, 42, 45, 50, 54, 55, 58, 60, 62, 65, 70, 75, 80, 85, 90, 95,
        100, 120, 130, 140, 145, 150,
    ];
    for stage in stages {
        let rt = r.session.runtime_mut().expect("scripts");
        // 55 is not a stage of the quest; the others are.
        rt.set_stage(OPENING_QUEST, stage);
        for _ in 0..90 {
            r.step(&Default::default());
            std::thread::sleep(Duration::from_millis(4));
        }
    }
    let save = r.dir.path().join("save-1.skysave");
    r.until("the save the script asks for", 60, |_, _| save.exists());
}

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
    // horses.
    while r.session.runtime().is_none_or(|rt| rt.tethers().len() < 2) {
        assert!(Instant::now() < end, "still waiting for the carts");
        let fade = r.step(&Default::default()).fade;
        assert!(fade <= black, "{black} then {fade}");
        black = fade;
        std::thread::sleep(Duration::from_millis(8));
    }
    riders_and_horses_are_run_and_drawn(&mut r, end);
    the_carts_follow_the_horses(&mut r, end);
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

    // The movement keys do nothing: the player stays where it sits.
    let me = r.session.runtime().expect("scripts").player();
    let seat_of = |r: &mut Headless, input: Input| {
        let at = r.step(&input).camera.position;
        let cart = r.session.ride_pose(me).expect("riding");
        cart.inverse().transform_point3(at)
    };
    let feet = seat_of(&mut r, Input::default());
    seat_of(&mut r, Input::press(KeyCode::KeyW));
    for _ in 0..60 {
        seat_of(&mut r, Input::default());
    }
    let after = seat_of(&mut r, Input::release(KeyCode::KeyW));
    assert!(after.distance(feet) < 3.0, "{feet} {after}");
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

    riders_get_out(&mut r);
    the_arrival_and_the_block_save_and_say_how_to_move(&mut r);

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

    r.until("the help message", 60, |s, _| {
        s.help_message() == Some("Use WASD to move.")
    });
    // Its key ends it.
    r.step(&Input::press(KeyCode::KeyW));
    r.step(&Input::release(KeyCode::KeyW));
    assert_eq!(r.session.help_message(), None);

    let summary = log.summary();
    for name in summary.unbound_natives.keys() {
        let lower = name.to_ascii_lowercase();
        assert!(
            !name.contains("Controls")
                && !name.contains("FadeOutGame")
                && !BOUND.iter().any(|b| b.to_ascii_lowercase() == lower),
            "{name}"
        );
    }
    eprintln!("stages {seen:?}, player at {at}\n{summary:#?}");
}

/// The riders the script moved in from Windhelm, Solitude and elsewhere
/// stand at their markers, and the cart horses, disabled until the quest
/// starts, set out along the road.
fn riders_and_horses_are_run_and_drawn(r: &mut Headless, end: Instant) {
    let world = std::sync::Arc::clone(r.session.world());
    let aliases = world
        .with_record(OPENING_QUEST, |_, body| {
            <sky_records::Qust as sky_records::RecordView>::decode(body, false)
                .map(|q| {
                    let of = |a: &sky_records::quest::QuestAlias| (a.name.to_string(), a.id);
                    q.aliases.iter().map(of).collect::<HashMap<_, _>>()
                })
                .expect("MQ101")
        })
        .expect("MQ101")
        .expect("MQ101");
    let of = |s: &Session<FakeAudio>, name: &str| {
        s.runtime()
            .and_then(|rt| rt.alias_ref(OPENING_QUEST, aliases[name]))
            .unwrap_or_else(|| panic!("{name} is not filled"))
    };
    let riders = [
        "Hadvar",
        "Ralof",
        "GeneralTullius",
        "Ulfric",
        "Prisoner01",
        "StormcloakPrisoner01",
        "StormcloakPrisoner02",
        "StormcloakPrisoner03",
        "StormcloakPrisoner04",
        "ImperialSoldier01",
        "ImperialSoldier02",
    ];
    // The two that pull the carts, and their references' placed spots.
    let horses = [761_330, 768_369].map(|id| GlobalFormId::new(0, id));
    let mut everyone: Vec<GlobalFormId> = riders.iter().map(|n| of(&r.session, n)).collect();
    everyone.extend(horses);
    let at = |s: &Session<FakeAudio>, id| {
        let p = s.runtime().and_then(|rt| rt.position(id));
        glam::Vec3::from(p.expect("placed"))
    };
    let from = horses.map(|h| at(&r.session, h));
    loop {
        let missing: Vec<&GlobalFormId> = everyone
            .iter()
            .filter(|&&id| {
                let key = actor_key(id);
                !r.scene.motions.contains_key(&key)
                    || !r.scene.instances.iter().any(|i| i.model == key)
            })
            .collect();
        let walked = horses
            .iter()
            .zip(from)
            .all(|(&h, f)| at(&r.session, h).distance(f) > 200.0);
        if missing.is_empty() && walked {
            break;
        }
        assert!(
            Instant::now() < end,
            "not run and drawn: {missing:?}, horses walked: {walked}"
        );
        r.step(&Default::default());
        std::thread::sleep(Duration::from_millis(8));
    }
    // All at the column of carts, at whichever marker the script sent them.
    let start = at(&r.session, of(&r.session, "PlayerStartMarker"));
    for name in riders {
        let apart = at(&r.session, of(&r.session, name)).distance(start);
        assert!(apart < 2048.0, "{name} is {apart} from the start");
        // The quest's truce holds: nobody fights (`ALFC`).
        let id = of(&r.session, name);
        let foe = r.session.runtime().and_then(|rt| rt.combat_target(id));
        assert_eq!(foe, None, "{name} fights");
    }
}

/// The ten riders sit on their carts' origins, playing the cart idles,
/// whose clips hold each body at its seat; the player sees from its own.
fn riders_stay_in_their_seats(r: &mut Headless, ties: &[(GlobalFormId, Tether)]) {
    for _ in 0..60 {
        r.step(&Default::default());
        std::thread::sleep(Duration::from_millis(2));
    }
    let riders = r.session.runtime().expect("scripts").riders();
    assert_eq!(riders.len(), 10, "{riders:?}");
    let me = r.session.runtime().expect("scripts").player();
    for &(rider, cart) in &riders {
        assert!(ties.iter().any(|(c, _)| *c == cart), "{cart:?}");
        let cart = r.session.cart_pose(cart).expect("driven");
        let seat = r.session.ride_pose(rider).expect("seated");
        let apart = seat.w_axis.distance(cart.w_axis);
        assert!(apart < 1.0, "{rider:?} is {apart} from its cart");
        let playing = r.session.playing(rider);
        assert!(
            playing
                .iter()
                .any(|p| p.contains("cartprisoner") || p.contains("cartdriver")),
            "{rider:?} plays {playing:?}"
        );
    }
    // The eye is on the seat at the cart's back right, not at its origin.
    let view = r.step(&Default::default()).camera;
    let cart = r.session.ride_pose(me).expect("seated");
    let eye = cart.inverse().transform_point3(view.position);
    eprintln!("eye on the cart at {eye}, yaw {}", r.session.camera().yaw);
    assert!(eye.y < -60.0 && eye.y > -160.0 && eye.z > 150.0, "{eye}");
    // The view turns with the cart.
    let turned = |r: &Headless| {
        let way = r
            .session
            .ride_pose(me)
            .expect("seated")
            .transform_vector3(glam::Vec3::Y);
        r.session.camera().yaw - way.y.atan2(way.x)
    };
    let before = turned(r);
    for _ in 0..300 {
        r.step(&Default::default());
        std::thread::sleep(Duration::from_millis(2));
    }
    let off = turned(r) - before;
    assert!(off.sin().atan2(off.cos()).abs() < 0.05, "{off}");
}

/// Stages 50 and 54 play the exit idles: each passenger walks out behind
/// its cart, the ride ends on the ground and the quest counts it.
fn riders_get_out(r: &mut Headless) {
    let riders = r.session.runtime().expect("scripts").riders();
    assert_eq!(riders.len(), 10, "{riders:?}");
    let done = |r: &Headless| {
        let rt = r.session.runtime().expect("scripts");
        rt.quest(OPENING_QUEST).expect("MQ101").stages_done
    };
    let before = done(r);
    for stage in [50, 54] {
        assert!(
            r.session
                .runtime_mut()
                .expect("scripts")
                .set_stage(OPENING_QUEST, stage)
        );
    }
    // The drivers stay until the carts stop (another stage). Each passenger
    // is measured in the frame its ride ends: behind its cart, on the ground.
    let end = Instant::now() + Duration::from_secs(300);
    let mut seated = riders.clone();
    while seated.len() > 2 {
        assert!(Instant::now() < end, "{seated:?}");
        r.step(&Default::default());
        std::thread::sleep(Duration::from_millis(2));
        let now = r.session.runtime().expect("scripts").riders();
        for &(rider, cart) in seated.iter().filter(|x| !now.contains(x)) {
            let rt = r.session.runtime().expect("scripts");
            let at = glam::Vec3::from(rt.position(rider).expect("placed"));
            // On the ground (the cart's own frame tilts with the road).
            let ground = r.session.cart_ground(at + glam::Vec3::Z * 100.0);
            let above = at.z - ground.expect("ground");
            assert!(above.abs() < 10.0, "{rider:?} is {above} above the ground");
            let cart = r.session.cart_pose(cart).expect("driven");
            let at = cart.inverse().transform_point3(at);
            eprintln!("{rider:?} got out at {at}");
            // The exit clips walk 288 to 385 units back; on a slope the
            // drop to the ground moves that along the tilted cart by up
            // to a few dozen.
            assert!(at.y < -250.0 && at.y > -420.0 && at.x.abs() < 60.0, "{at}");
        }
        seated = now;
    }
    let new: Vec<u16> = done(r)
        .into_iter()
        .filter(|s| !before.contains(s))
        .collect();
    eprintln!("stages after the exits {new:?}");
    assert!(
        new.iter().any(|s| [45, 46, 52, 56, 60, 64].contains(s)),
        "{new:?}"
    );
    // A ride that ends any other way (`SetVehicle(None)`, a load) leaves no
    // graph sitting.
    let driver = seated[0].0;
    let rt = r.session.runtime_mut().expect("scripts");
    rt.leave_vehicle(driver);
    for _ in 0..120 {
        r.step(&Default::default());
        std::thread::sleep(Duration::from_millis(2));
    }
    let playing = r.session.playing(driver);
    assert!(
        !playing.iter().any(|p| p.contains("cartdriver")),
        "{playing:?}"
    );
}

/// Each cart trails its horse along the road at the pole's length, on the
/// ground and turned the way it goes; a disabled horse leaves it standing.
fn the_carts_follow_the_horses(r: &mut Headless, end: Instant) {
    let ties = r.session.runtime().expect("scripts").tethers();
    let at = |s: &Session<FakeAudio>, id| {
        glam::Vec3::from(s.runtime().and_then(|rt| rt.position(id)).expect("placed"))
    };
    let from: Vec<glam::Vec3> = ties.iter().map(|(c, _)| at(&r.session, *c)).collect();
    loop {
        r.step(&Default::default());
        let gone = ties
            .iter()
            .zip(&from)
            .all(|((c, _), f)| at(&r.session, *c).distance(*f) > 500.0);
        if gone {
            break;
        }
        assert!(Instant::now() < end, "the carts did not move");
        std::thread::sleep(Duration::from_millis(8));
    }
    for &(cart, tie) in &ties {
        let pose = r.session.cart_pose(cart).expect("driven");
        let origin = pose.transform_point3(glam::Vec3::ZERO);
        let horse = at(&r.session, tie.horse);
        let to_horse = (horse - origin).truncate();
        // The pole is 280 long; the horse has walked a frame further.
        assert!((250.0..295.0).contains(&to_horse.length()), "{to_horse}");
        let ahead = pose.transform_vector3(glam::Vec3::Y).truncate().normalize();
        assert!(ahead.dot(to_horse.normalize()) > 0.85, "{ahead} {to_horse}");
        // Nothing sinks and nothing floats: the underside of each wheel
        // of the mesh is at the ground.
        let wheels = [
            (-73.4, 0.0, 5.1),
            (80.0, 0.0, 5.1),
            (-72.2, -214.8, 6.4),
            (73.6, -214.8, 6.4),
        ];
        let gaps = wheels.map(|(x, y, z)| {
            let under = pose.transform_point3(glam::Vec3::new(x, y, z));
            let above = under + glam::Vec3::Z * 100.0;
            under.z - r.session.cart_ground(above).expect("ground")
        });
        eprintln!(
            "cart {cart:?}: {} from its horse, wheels {gaps:?}",
            to_horse.length()
        );
        assert!(gaps.iter().all(|g| g.abs() < 20.0), "{gaps:?}");
        assert!(at(&r.session, cart).distance(origin) < 8.0);
    }
    riders_stay_in_their_seats(r, &ties);
    a_cart_stands_without_its_horse_and_follows_from_where_it_is_put(r, ties[0]);
}

/// A dead or disabled horse leaves its cart standing (the opening's carts
/// have their horses as enable parents, so a disabled one takes it out);
/// a cart a script moves trails on from where it was put.
fn a_cart_stands_without_its_horse_and_follows_from_where_it_is_put(
    r: &mut Headless,
    (cart, tie): (GlobalFormId, Tether),
) {
    let at = |r: &Headless, id| {
        let rt = r.session.runtime().expect("scripts");
        glam::Vec3::from(rt.position(id).expect("placed"))
    };
    let run = |r: &mut Headless, frames: u32| {
        for _ in 0..frames {
            r.step(&Default::default());
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    let stood = at(r, cart);
    r.session
        .runtime_mut()
        .expect("scripts")
        .set_disabled(tie.horse, true);
    run(r, 90);
    assert_eq!(r.session.cart_pose(cart), None);
    assert!(at(r, cart).distance(stood) < 1.0);
    r.session
        .runtime_mut()
        .expect("scripts")
        .set_disabled(tie.horse, false);
    run(r, 90);
    let back = r.session.cart_pose(cart).expect("driven again");
    let apart = back.transform_point3(glam::Vec3::ZERO).distance(stood);
    assert!(apart < 400.0, "{apart}");

    // Put beside its horse, as `CartDriverScript.ResetLocation` puts a
    // cart elsewhere: it trails from there, not from where it was.
    let beside = |r: &mut Headless| {
        let away = at(r, cart) - at(r, tie.horse);
        let side = glam::vec2(-away.y, away.x).normalize() * away.truncate().length();
        (away, side)
    };
    let (away, side) = beside(r);
    let rt = r.session.runtime_mut().expect("scripts");
    let object = |id| ObjRef::new(form_handle(id), "ObjectReference");
    let args = vec![
        Value::Object(object(tie.horse)),
        Value::Float(side.x),
        Value::Float(side.y),
        Value::Float(away.z),
        Value::Bool(false),
    ];
    rt.vm_mut().call_method(object(cart), "MoveTo", args);
    run(r, 20);
    let pose = r.session.cart_pose(cart).expect("driven on");
    let from_horse = (pose.transform_point3(glam::Vec3::ZERO) - at(r, tie.horse)).truncate();
    assert!(
        from_horse.normalize().dot(side.normalize()) > 0.8,
        "{from_horse} {side}"
    );

    // A dead horse pulls nothing.
    let rt = r.session.runtime_mut().expect("scripts");
    rt.vm_mut()
        .call_method(ObjRef::new(form_handle(tie.horse), "Actor"), "Kill", vec![]);
    run(r, 20);
    let rt = r.session.runtime().expect("scripts");
    assert!(rt.is_dead(tie.horse), "the horse lives");
    let stood = at(r, cart);
    run(r, 60);
    assert!(at(r, cart).distance(stood) < 1.0);
}

/// `ExecutionerChoppingBlock`, the block of the alias package
/// `MQ101PlayerToChoppingBlock`.
const CHOPPING_BLOCK: GlobalFormId = GlobalFormId(0x000A_A7CC);

/// Stage 70 hands the player to the AI, and from stage 95 its alias
/// package walks it from the line to the block. The cart ride is skipped:
/// the player is taken off the cart at 15 and put in the square.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_player_is_walked_to_the_block() {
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
    config.audio = Some(Box::new(|_| FakeAudio::default()));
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
    rt.leave_vehicle(me);
    let object = |id| ObjRef::new(form_handle(id), "ObjectReference");
    let block = glam::Vec3::from(rt.position(CHOPPING_BLOCK).expect("the block"));
    // Where the line-up of an unbroken run leaves the player, on the
    // ground.
    let line = glam::vec3(15216.0, -81424.0, 8203.0);
    let off = line - block;
    let args = vec![
        Value::Object(object(CHOPPING_BLOCK)),
        Value::Float(off.x),
        Value::Float(off.y),
        Value::Float(off.z),
        Value::Bool(false),
    ];
    rt.vm_mut().call_method(object(me), "MoveTo", args);
    let at = |s: &Session<FakeAudio>| {
        let rt = s.runtime().expect("scripts");
        glam::Vec3::from(rt.position(me).expect("placed"))
    };
    r.until("the player in the square", 120, |s, _| {
        at(s).truncate().distance(line.truncate()) < 200.0 && !s.world_paused()
    });
    assert!(
        r.session
            .runtime_mut()
            .expect("scripts")
            .set_stage(OPENING_QUEST, 70)
    );
    r.until("the AI to have the player", 60, |s, _| {
        s.player_controls().ai_driven
    });
    let c = r.session.player_controls();
    assert!(c.movement && c.looking && !c.fighting, "{c:?}");
    // The movement keys do nothing while the AI has the player.
    for _ in 0..30 {
        r.step(&Default::default());
    }
    let stood = at(&r.session);
    r.step(&Input::press(KeyCode::KeyS));
    for _ in 0..60 {
        r.step(&Default::default());
    }
    r.step(&Input::release(KeyCode::KeyS));
    let now = at(&r.session);
    assert!(
        now.truncate().distance(stood.truncate()) < 8.0,
        "{stood} {now}"
    );

    let far = now.truncate().distance(block.truncate());
    let near = |s: &Session<FakeAudio>, d| at(s).truncate().distance(block.truncate()) < d;
    let rt = r.session.runtime_mut().expect("scripts");
    // The stages were skipped, so saving is still refused.
    rt.edit_controls(|c| c.chargen = 0);
    assert!(rt.set_stage(OPENING_QUEST, 95));
    r.until("the walk to set out", 60, |s, _| near(s, far - 40.0));
    assert!(r.session.player_grounded(), "it walks, it does not fall");
    r.step(&Input::press(KeyCode::F5));
    let save = r.save_path();
    r.until("the save to be written", 30, |_, _| save.exists());
    r.until("the player at the block", 100, |s, _| near(s, 130.0));
    eprintln!("walked {far} units to the block, now at {}", at(&r.session));
    assert!(far > 150.0, "{far}");
    // Loaded over the running game: from where it saved, it walks again.
    r.step(&Input::press(KeyCode::F9));
    r.until("the save to load", 60, |s, _| !near(s, 200.0));
    assert!(r.session.player_controls().ai_driven);
    // Onto the block the view goes over frames, as the body turns to the
    // marker's heading: never in one.
    let mut last = r.step(&Default::default()).camera.forward();
    let (mut most, mut on_it) = (0.0_f32, 0);
    let end = Instant::now() + Duration::from_secs(100);
    while on_it < 120 {
        assert!(Instant::now() < end, "the walk was not taken up");
        let now = r.step(&Default::default()).camera.forward();
        most = most.max(now.angle_between(last).to_degrees());
        last = now;
        on_it += u32::from(near(&r.session, 130.0));
        std::thread::sleep(Duration::from_millis(8));
    }
    assert!(most < 10.0, "the view turned {most} degrees in one frame");
    // Stage 140 gives the player back.
    let rt = r.session.runtime_mut().expect("scripts");
    assert!(rt.set_stage(OPENING_QUEST, 140));
    r.until("the player back", 60, |s, _| !s.player_controls().ai_driven);
}
