//! Sitting down in the Bannered Mare (point 41 of issue #525): the body
//! starts beside the chair, where the enter clip begins, and the clip
//! carries it in.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it chair_entry_real:: -- --ignored --nocapture
//! ```

use std::path::PathBuf;

use glam::Vec3;
use sky_ai::furniture::{Marker, Seat, Side};
use sky_game::adapt::EYE_HEIGHT;
use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::keys::KeyAction;
use sky_game::player_body::{PLAYER_KEY, VIEW_MODEL_KEY};
use sky_game::session::{Input, Session, SessionConfig};
use sky_game::sink::RecordingScene;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use winit::keyboard::KeyCode;

use crate::common::Headless;

/// `CommonChair02F`, by the fire: entered from the front only.
const CHAIR: GlobalFormId = GlobalFormId(0x000C_8FC0);
/// `CommonChair02LR`: from the left or the right.
const SIDE_CHAIR: GlobalFormId = GlobalFormId(0x000C_8FC3);
/// The cooking spit.
const SPIT: GlobalFormId = GlobalFormId(0x0010_C201);

fn in_the_mare() -> Option<Headless> {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return None;
    };
    let dir = tempfile::tempdir().expect("temp dir");
    let cell =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("the Mare");
    let mut c = SessionConfig::<FakeAudio>::default();
    c.saves.dir = dir.path().to_path_buf();
    c.saves.autosave = false;
    c.scripts = Some(GameLog::new(None).expect("log"));
    c.audio = Some(Box::new(|_| FakeAudio::default()));
    c.ui.on = false;
    c.lod = false;
    let mut r = Headless {
        session: Session::interior(cell, c),
        scene: RecordingScene::default(),
        dir,
    };
    r.until("the player's graphs and the chairs", 180, |s, scene| {
        scene.motions.contains_key(VIEW_MODEL_KEY) && marker(s, CHAIR).is_some()
    });
    run(&mut r, 200);
    Some(r)
}

fn run(r: &mut Headless, frames: usize) {
    for _ in 0..frames {
        r.step(&Input::default());
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

fn marker(s: &Session<FakeAudio>, furniture: GlobalFormId) -> Option<Marker> {
    let seat = Seat {
        furniture,
        marker: 0,
    };
    s.ai()?.driver.ai.furniture.marker(seat).copied()
}

fn seated(r: &Headless, furniture: GlobalFormId) -> bool {
    let me = GlobalFormId(0x14);
    let seat = Seat {
        furniture,
        marker: 0,
    };
    r.session
        .ai()
        .is_some_and(|a| a.driver.ai.furniture.user(seat) == Some(me))
}

/// Stands the player at `feet` (by the furniture `by`, as a script's
/// `MoveTo`).
fn stand_at(r: &mut Headless, by: GlobalFormId, feet: Vec3) {
    let rt = r.session.runtime_mut().expect("runtime");
    let off = feet - Vec3::from(rt.placement(by).expect("placed").position);
    let object = |id| ObjRef::new(sky_runtime::form_handle(id), "ObjectReference");
    let mut args = vec![Value::Object(object(by))];
    args.extend(off.to_array().map(Value::Float));
    args.push(Value::Bool(false));
    let me = object(rt.player());
    rt.vm_mut().call_method(me, "MoveTo", args);
    run(r, 90);
    let now = self::feet(r);
    assert!(now.distance(feet) < 40.0, "moved to {now}, not {feet}");
}

/// In front of `side` of the marker of `furniture`, `far` units from it.
fn stand_by(r: &mut Headless, furniture: GlobalFormId, side: Side, far: f32) -> Marker {
    let m = marker(&r.session, furniture).expect("marker");
    let way = (m.entry_for(side) - m.at)
        .truncate()
        .normalize()
        .extend(0.0);
    stand_at(r, furniture, m.at + way * far);
    m
}

type Path = Vec<(Vec3, f32)>;

/// The body drawn: feet and yaw.
fn body(r: &Headless) -> Option<(Vec3, f32)> {
    let (m, _) = r.scene.motions.get(PLAYER_KEY)?;
    let ahead = m.transform_vector3(Vec3::Y);
    Some((m.w_axis.truncate(), ahead.y.atan2(ahead.x)))
}

fn turned(a: f32, b: f32) -> f32 {
    let tau = std::f32::consts::TAU;
    ((a - b + tau / 2.0).rem_euclid(tau) - tau / 2.0).abs()
}

fn clips(r: &Headless) -> Vec<String> {
    let Some(g) = r.session.ai().and_then(|a| a.driver.player_graph()) else {
        return Vec::new();
    };
    let project = g.project();
    g.clips()
        .iter()
        .filter_map(|c| project.animation_path(c.animation))
        .map(|p| p.to_ascii_lowercase())
        .collect()
}

/// The body every frame from the one that takes the seat, `seconds` long,
/// and the clips it played.
fn sit(r: &mut Headless, furniture: GlobalFormId, seconds: f32) -> (Path, Vec<String>) {
    r.session.sit(furniture);
    let mut path = Vec::new();
    let mut playing: Vec<String> = Vec::new();
    for _ in 0..(seconds * 60.0) as usize + 120 {
        r.step(&Input::default());
        std::thread::sleep(std::time::Duration::from_millis(2));
        if !seated(r, furniture) {
            assert!(path.is_empty(), "off the seat after {} frames", path.len());
            continue;
        }
        let at = body(r).expect("the body is drawn on furniture");
        let eye = r.session.camera().position;
        assert!(
            eye.distance(at.0 + Vec3::Z * EYE_HEIGHT) < 2.0,
            "the eye at {eye}, the body at {}",
            at.0
        );
        path.push(at);
        for c in clips(r) {
            if !playing.contains(&c) {
                playing.push(c);
            }
        }
        if path.len() >= (seconds * 60.0) as usize {
            break;
        }
    }
    eprintln!("clips {playing:?}");
    assert!(!path.is_empty(), "never sat");
    (path, playing)
}

/// No frame moves farther than the slide from `from` to the clip's start,
/// and once the slide is over (the clip followed) by more than 8 units.
fn smooth(path: &[(Vec3, f32)], from: Vec3) {
    let slide = from.distance(path[30].0) / (0.35 * 60.0) + 8.0;
    let mut last = from;
    for (i, &(at, _)) in path.iter().enumerate() {
        let step = at.distance(last);
        let most = if i < 24 { slide } else { 8.0 };
        assert!(step <= most, "frame {i}: a step of {step} ({last} to {at})");
        last = at;
    }
}

fn feet(r: &Headless) -> Vec3 {
    r.session.camera().position - Vec3::Z * EYE_HEIGHT
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_body_starts_in_front_of_the_chair_and_the_clip_carries_it_in() {
    let Some(mut r) = in_the_mare() else { return };
    let m = stand_by(&mut r, CHAIR, Side::Front, 120.0);
    let from = feet(&r);
    let (path, _) = sit(&mut r, CHAIR, 8.0);
    let off = |p: Vec3| p.truncate().distance(m.at.truncate());
    eprintln!(
        "from {from}, marker {}, frame 0 {} off, frame 30 {} off",
        m.at,
        off(path[0].0),
        off(path[30].0)
    );
    assert!(off(path[0].0) > 40.0, "in the chair at once");
    assert!(
        (55.0..70.0).contains(&off(path[25].0)),
        "{}",
        off(path[25].0)
    );
    // Facing the chair as the clip starts.
    assert!(turned(path[25].1, m.yaw + std::f32::consts::PI) < 0.3);
    smooth(&path, from);
    let end = path[path.len() - 1];
    assert!(off(end.0) < 1.0, "{} off the marker", off(end.0));
    assert!(turned(end.1, m.yaw) < 0.02, "{} {}", end.1, m.yaw);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_side_chair_is_entered_from_the_side_the_player_is_on() {
    for (side, clip) in [(Side::Left, "left"), (Side::Right, "right")] {
        let Some(mut r) = in_the_mare() else { return };
        let m = stand_by(&mut r, SIDE_CHAIR, side, 110.0);
        let from = feet(&r);
        let way = (m.entry_for(side) - m.at).truncate().normalize();
        let (path, playing) = sit(&mut r, SIDE_CHAIR, 6.0);
        for (i, &(at, _)) in path.iter().enumerate() {
            let along = (at - m.at).truncate().dot(way);
            assert!(along > -8.0, "{clip} frame {i}: across the chair, {along}");
        }
        let start = (path[22].0 - m.at).truncate();
        assert!((35.0..60.0).contains(&start.dot(way)), "{clip}: {start}");
        smooth(&path, from);
        let end = path[path.len() - 1].0;
        assert!(end.truncate().distance(m.at.truncate()) < 1.0);
        let enter = format!("chair_{clip}enter");
        assert!(playing.iter().any(|c| c.contains(&enter)), "{playing:?}");
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_weapon_is_put_away_before_the_body_leaves_where_it_stood() {
    let Some(mut r) = in_the_mare() else { return };
    let m = stand_by(&mut r, CHAIR, Side::Front, 120.0);
    r.step(&Input::press(KeyCode::KeyR));
    r.step(&Input::release(KeyCode::KeyR));
    run(&mut r, 180);
    let from = feet(&r);
    let (path, _) = sit(&mut r, CHAIR, 10.0);
    let stayed = path
        .iter()
        .take_while(|(at, _)| at.distance(from) < 1.0)
        .count();
    eprintln!("stayed {stayed} frames while sheathing");
    assert!(stayed > 10, "left at once");
    let end = path[path.len() - 1].0;
    assert!(end.truncate().distance(m.at.truncate()) < 1.0);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_move_key_still_held_gets_up_only_once_seated() {
    let Some(mut r) = in_the_mare() else { return };
    let m = stand_by(&mut r, CHAIR, Side::Front, 120.0);
    r.step(&Input::press(KeyCode::KeyW));
    r.session.sit(CHAIR);
    let mut on = 0;
    let mut took = false;
    for _ in 0..600 {
        r.step(&Input::default());
        std::thread::sleep(std::time::Duration::from_millis(2));
        if seated(&r, CHAIR) {
            took = true;
            on += 1;
        } else if took {
            break;
        }
    }
    r.step(&Input::release(KeyCode::KeyW));
    eprintln!("seated {on} frames with W held");
    assert!(took, "never sat");
    assert!((150..400).contains(&on), "seated {on} frames");
    run(&mut r, 400);
    assert!(feet(&r).distance(m.at) > 20.0, "up, off the chair");
}

/// The key pressed again while the exit clip plays: the seat is taken as
/// soon as the player is up, while the graph still fades out of the exit.
/// The body waits for the enter clip and is not carried into the chair.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_seat_taken_again_while_getting_up_is_entered_from_beside_it() {
    for (chair, side) in [(CHAIR, Side::Front), (SIDE_CHAIR, Side::Left)] {
        let Some(mut r) = in_the_mare() else { return };
        let m = stand_by(&mut r, chair, side, 120.0);
        sit(&mut r, chair, 6.0);
        r.step(&Input::press(KeyCode::KeyE));
        r.step(&Input::release(KeyCode::KeyE));
        run(&mut r, 10);
        assert!(!seated(&r, chair), "getting up");
        let (path, _) = sit(&mut r, chair, 6.0);
        for (i, w) in path.windows(2).enumerate() {
            let step = w[0].0.distance(w[1].0);
            assert!(step < 8.0, "{side:?} frame {i}: a step of {step}");
        }
        for (i, (at, _)) in path[..30].iter().enumerate() {
            let off = at.truncate().distance(m.at.truncate());
            assert!(off > 38.0, "{side:?} frame {i}: {off} off the marker");
        }
        let end = path[path.len() - 1].0;
        assert!(end.truncate().distance(m.at.truncate()) < 1.0);
    }
}

/// Sits on the front chair and runs half a second of the enter.
fn half_way(r: &mut Headless) -> Marker {
    let m = stand_by(r, CHAIR, Side::Front, 120.0);
    r.session.sit(CHAIR);
    run(r, 30);
    assert!(seated(r, CHAIR));
    m
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn activating_and_jumping_do_not_break_the_enter_off() {
    let Some(mut r) = in_the_mare() else { return };
    half_way(&mut r);
    for key in [KeyCode::KeyE, KeyCode::Space] {
        r.step(&Input::press(key));
        r.step(&Input::release(key));
        run(&mut r, 10);
        assert!(seated(&r, CHAIR), "up by {key:?}");
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_save_or_a_scripted_move_half_way_leaves_the_player_standing_and_free() {
    for load in [true, false] {
        let Some(mut r) = in_the_mare() else { return };
        let m = half_way(&mut r);
        if load {
            r.step(&Input::action(KeyAction::QuickSave));
            run(&mut r, 120);
            r.step(&Input::action(KeyAction::QuickLoad));
            run(&mut r, 300);
        } else {
            let to = feet(&r) - (m.at - feet(&r)).truncate().normalize().extend(0.0) * 60.0;
            stand_at(&mut r, CHAIR, to);
        }
        assert!(!seated(&r, CHAIR), "load {load}");
        let before = feet(&r);
        assert!(
            before.truncate().distance(m.at.truncate()) > 30.0,
            "{before}"
        );
        run(&mut r, 30);
        assert!(
            feet(&r).distance(before) < 2.0,
            "load {load}: still carried"
        );
        r.step(&Input::press(KeyCode::KeyS));
        run(&mut r, 60);
        r.step(&Input::release(KeyCode::KeyS));
        assert!(feet(&r).distance(before) > 20.0, "load {load}: held");
    }
}

/// `--sit` from across the room: no slide from there.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_seat_taken_from_far_off_is_not_slid_to() {
    let Some(mut r) = in_the_mare() else { return };
    let m = marker(&r.session, SPIT).expect("the spit");
    assert!(feet(&r).distance(m.at) > 400.0);
    let (path, _) = sit(&mut r, SPIT, 1.0);
    assert!(path[0].0.distance(m.at) < 1.0, "{}", path[0].0);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_crafting_station_is_not_jumped_onto() {
    let Some(mut r) = in_the_mare() else { return };
    let m = marker(&r.session, SPIT).expect("the spit");
    let way = Vec3::new(m.yaw.cos(), m.yaw.sin(), 0.0);
    stand_at(&mut r, SPIT, m.at - way * 100.0);
    let from = feet(&r);
    let (path, _) = sit(&mut r, SPIT, 4.0);
    let off = |p: Vec3| p.truncate().distance(m.at.truncate());
    eprintln!("from {} off, frame 0 {} off", off(from), off(path[0].0));
    assert!(off(path[0].0) > 40.0, "on the marker at once");
    smooth(&path, from);
    assert!(off(path[path.len() - 1].0) < 1.0);
}
