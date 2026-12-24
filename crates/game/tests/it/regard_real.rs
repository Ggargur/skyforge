//! Who fights whom on the game's own people: by day the three cities keep
//! their peace, a blow on Adrianne brings Ulfberth, her husband by their
//! relationship, and a friend by a script's rank forgives in a fight as
//! often as the masters' `iFriendHitCombatAllowed` says (4). Needs
//! SKYRIM_DATA.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::exterior::open_worldspace;
use sky_game::player::Act;
use sky_game::session::{Input, Pointer, Session, SessionConfig};
use sky_game::sink::RecordingScene;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::form_handle;

use crate::common::Headless;

const GAME_HOUR: GlobalFormId = GlobalFormId(0x38);
const ADRIANNE: GlobalFormId = GlobalFormId(0x1A67C);
const ULFBERTH: GlobalFormId = GlobalFormId(0xD15B0);

fn config(saves: &std::path::Path) -> SessionConfig<FakeAudio> {
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = saves.to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(|_| FakeAudio::default()));
    config.ui.on = false;
    config.lod = false;
    config
}

/// A session in `worldspace` at cell `at`, at noon, its people there.
fn noon(worldspace: &str, at: (i32, i32)) -> Option<Headless> {
    let Ok(data) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return None;
    };
    let setup =
        open_worldspace(&PathBuf::from(data), None, None, worldspace, at).expect("worldspace");
    let dir = tempfile::tempdir().expect("temp dir");
    let mut r = Headless {
        session: Session::exterior(setup, config(dir.path())),
        scene: RecordingScene::default(),
        dir,
    };
    r.until("the start", 180, |s, _| s.runtime().is_some() && s.stands());
    let rt = r.session.runtime_mut().expect("runtime");
    rt.set_global(GAME_HOUR, 12.0);
    r.until("the people", 180, |s, _| {
        s.ai().is_some_and(|ai| ai.pending() == 0 && ai.known() > 0)
    });
    Some(r)
}

fn actors(s: &Session<FakeAudio>) -> Vec<GlobalFormId> {
    let ai = s.ai().expect("AI");
    ai.driver.ai.actors().iter().map(|a| a.reference).collect()
}

fn name(s: &mut Session<FakeAudio>, id: GlobalFormId) -> String {
    let rt = s.runtime_mut().expect("runtime");
    let base = rt.base_of(id).unwrap_or(id);
    let world = rt.world();
    format!("{} {:x}", world.edid_of(base).unwrap_or_default(), id.0)
}

/// Half a minute of play: nobody in the city takes on anybody.
fn keeps_the_peace(worldspace: &str, at: (i32, i32)) {
    let Some(mut r) = noon(worldspace, at) else {
        return;
    };
    let mut fights = BTreeSet::new();
    let (mut worst, mut worst_step) = (Duration::ZERO, Duration::ZERO);
    let mut most = 0;
    for frame in 0..1800 {
        let t = Instant::now();
        r.step(&Input::default());
        // The first frames still spawn people.
        if frame > 120 {
            worst_step = worst_step.max(t.elapsed());
            let ai = r.session.ai().expect("AI");
            worst = worst.max(ai.driver.combat.last_time);
        }
        let ids = actors(&r.session);
        most = most.max(ids.len());
        let rt = r.session.runtime().expect("runtime");
        fights.extend(
            ids.iter()
                .filter_map(|&a| Some((a, rt.combat_target(a)?))),
        );
    }
    let named: Vec<(String, String)> = fights
        .into_iter()
        .map(|(a, b)| (name(&mut r.session, a), name(&mut r.session, b)))
        .collect();
    eprintln!("{worldspace}: {most} actors, worst combat {worst:?}, worst step {worst_step:?}");
    assert!(most >= 8, "{most} actors");
    assert!(named.is_empty(), "{named:?}");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn whiterun_by_day_keeps_the_peace() {
    keeps_the_peace("WhiterunWorld", (5, -3));
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn riften_by_day_keeps_the_peace() {
    keeps_the_peace("RiftenWorld", (43, -23));
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn windhelm_by_day_keeps_the_peace() {
    keeps_the_peace("WindhelmWorld", (32, 7));
}

/// Turns the player's eye to `point` with the mouse.
fn look_at(r: &mut Headless, point: Vec3) {
    let motion = |dx, dy| Input {
        pointer: vec![Pointer::Motion { dx, dy }],
        ..Input::default()
    };
    let yaw = r.session.camera().yaw;
    r.step(&motion(10.0, 0.0));
    let per = (yaw - r.session.camera().yaw) / 10.0;
    for _ in 0..3 {
        let eye = r.session.camera();
        let to = point - eye.position;
        let turn = to.y.atan2(to.x) - eye.yaw;
        let turn = turn.sin().atan2(turn.cos());
        let tilt = to.z.atan2(to.truncate().length()) - eye.pitch;
        r.step(&motion(-turn / per, -tilt / per));
    }
}

fn position(r: &Headless, id: GlobalFormId) -> Vec3 {
    let rt = r.session.runtime().expect("runtime");
    Vec3::from(rt.position(id).expect("placed"))
}

/// Whiterun at noon with the player beside Adrianne at her forge, and
/// her husband called out of the shop to her side, as a script's `MoveTo`
/// does it.
fn by_adrianne() -> Option<Headless> {
    let mut r = noon("WhiterunWorld", (5, -3))?;
    let rt = r.session.runtime_mut().expect("runtime");
    let player = rt.player();
    rt.set_actor_value(player, "Health", 10_000.0);
    let her = ObjRef::new(form_handle(ADRIANNE), "ObjectReference");
    for (who, x, y) in [(player, 60.0, 0.0), (ULFBERTH, 0.0, 150.0)] {
        let it = ObjRef::new(form_handle(who), "Actor");
        let at = vec![
            Value::Object(her.clone()),
            Value::Float(x),
            Value::Float(y),
            Value::Float(0.0),
            Value::Bool(true),
        ];
        rt.vm_mut().call_method(it, "MoveTo", at);
    }
    r.until("Adrianne and her husband", 60, |s, _| {
        let ids = actors(s);
        ids.contains(&ADRIANNE) && ids.contains(&ULFBERTH)
    });
    for _ in 0..90 {
        r.step(&Input::default());
    }
    eprintln!(
        "Adrianne {}, Ulfberth {}, player {}",
        position(&r, ADRIANNE),
        position(&r, ULFBERTH),
        r.session.camera().position
    );
    Some(r)
}

/// One blow at Adrianne: whether it landed (her health fell).
fn strike(r: &mut Headless) -> bool {
    let health = |r: &Headless| {
        let rt = r.session.runtime().expect("runtime");
        rt.actor_value(ADRIANNE, "health").expect("health")
    };
    let before = health(r);
    for _ in 0..3 {
        let chest = position(r, ADRIANNE) + Vec3::Z * 80.0;
        look_at(r, chest);
        r.step(&Input::act(Act::Attack));
        for _ in 0..60 {
            r.step(&Input::default());
            if health(r) < before {
                return true;
            }
        }
    }
    false
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_blow_on_adrianne_brings_ulfberth() {
    let Some(mut r) = by_adrianne() else { return };
    assert!(strike(&mut r), "no blow landed");
    let player = r.session.runtime().expect("runtime").player();
    r.until("Ulfberth's help", 60, |s, _| {
        let rt = s.runtime().expect("runtime");
        rt.combat_target(ULFBERTH) == Some(player)
    });
    let rt = r.session.runtime().expect("runtime");
    assert_eq!(rt.combat_target(ADRIANNE), Some(player));
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_friend_by_a_scripts_rank_forgives_in_a_fight() {
    let Some(mut r) = by_adrianne() else { return };
    let rt = r.session.runtime_mut().expect("runtime");
    let player = rt.player();
    rt.set_relationship_rank(ADRIANNE, player, 1);
    rt.set_actor_value(ADRIANNE, "Health", 10_000.0);
    rt.set_actor_value(ULFBERTH, "Health", 10_000.0);
    rt.set_actor_value(ADRIANNE, "Confidence", 4.0);
    // A fight of her own, as a script starts one.
    let it = ObjRef::new(form_handle(ADRIANNE), "Actor");
    let foe = ObjRef::new(form_handle(ULFBERTH), "Actor");
    rt.vm_mut()
        .call_method(it, "StartCombat", vec![Value::Object(foe)]);
    for _ in 0..30 {
        r.step(&Input::default());
    }
    let target = |r: &Headless| {
        let rt = r.session.runtime().expect("runtime");
        rt.combat_target(ADRIANNE)
    };
    assert_eq!(target(&r), Some(ULFBERTH));
    let mut turned = None;
    for blow in 1..=5 {
        assert!(strike(&mut r), "blow {blow} did not land");
        for _ in 0..60 {
            r.step(&Input::default());
        }
        if target(&r) == Some(player) {
            turned = Some(blow);
            break;
        }
    }
    // The masters allow four blows in a fight, not the page's three.
    assert_eq!(turned, Some(5));
}
