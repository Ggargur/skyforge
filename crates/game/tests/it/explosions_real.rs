//! Explosions that hurt, set off through the things' own triggers: the
//! ballista and the flame pillar of the test warehouse, and a catapult's
//! shot. `SKYRIM_DATA=... cargo test -p sky-game --test it
//! explosions_real:: -- --ignored --nocapture`.

use glam::Vec3;
use sky_game::adapt::EYE_HEIGHT;
use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::combat::Difficulty;
use sky_game::exterior::open_worldspace;
use sky_game::session::{Input, Session, SessionConfig};
use sky_game::sink::RecordingScene;
use sky_loadorder::GlobalFormId;
use sky_runtime::traps::Touch;

use crate::common::Headless;
use crate::live_real::data_dir;
use crate::traps_real::Walker;

/// The lever of the ballista of `WarehouseTraps` (ref `0006DA4B`, at
/// 2816, 2720, 256, facing -Y).
const BALLISTA_LEVER: GlobalFormId = GlobalFormId(0x000f_da77);
const BALLISTA: GlobalFormId = GlobalFormId(0x0006_da4b);
const CATAPULT_WEAPON: GlobalFormId = GlobalFormId(0x0007_3fe5);
const CATAPULT_AMMO: GlobalFormId = GlobalFormId(0x0007_3fe6);
const BEFORE_BALLISTA: Vec3 = Vec3::new(2816.0, 2320.0, 270.0);
/// "A Blade in the Dark" and the dragon its mound frees.
const MQ106: GlobalFormId = GlobalFormId(0x0003_2926);
const SAHLOKNIR: GlobalFormId = GlobalFormId(0x0003_2d9f);
/// `MQ106DragonMoundREF`.
const MOUND: GlobalFormId = GlobalFormId(0x000c_af88);
/// The warehouse's flame pillar.
const PILLAR_REF: GlobalFormId = GlobalFormId(0x0001_fb62);
const PILLAR: Vec3 = Vec3::new(6272.0, 1152.0, 480.0);

fn warehouse(at: Vec3, fps: u32) -> Option<Walker> {
    let data = data_dir()?;
    let mut w = Walker::cell(&data, "WarehouseTraps", at, 0.0, fps, Difficulty::Adept);
    let rt = w.r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.set_actor_value(me, "HealRate", 0.0);
    rt.set_actor_value(me, "Health", 5000.0);
    w.run(3.0);
    assert_eq!(w.health(), 5000.0, "nothing goes off by itself");
    Some(w)
}

fn activate(w: &mut Walker, what: GlobalFormId) {
    let rt = w.r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.activate(what, Some(me));
}

/// What `seconds` after `what` is activated take, standing at `at`.
fn takes(at: Vec3, what: GlobalFormId, seconds: f32, fps: u32) -> Option<f32> {
    let mut w = warehouse(at, fps)?;
    let start = w.health();
    activate(&mut w, what);
    let hits = w.run(seconds);
    let took = start - w.health();
    eprintln!("{fps} fps at {at}: {took} in {hits:?}");
    Some(took)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_dwemer_ballista_hits_who_stands_before_it_at_every_rate() {
    let Some(took): Option<Vec<f32>> = [30, 60, 144]
        .into_iter()
        .map(|fps| takes(BEFORE_BALLISTA, BALLISTA_LEVER, 8.0, fps))
        .collect()
    else {
        return;
    };
    // One bolt: its explosion's damage, 80 to 250 by level.
    assert!(took.iter().all(|t| *t >= 80.0), "{took:?}");
    assert!(took.iter().all(|t| (t - took[0]).abs() < 1.0), "{took:?}");
}

/// The flames of the port's pillar do not move (#478), so the touch their
/// moving part would make is sent by hand: `TrapDweFlamePillarHit` then
/// places its explosion at who touched it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_flame_pillar_burns_who_it_touches() {
    let Some(mut w) = warehouse(PILLAR + Vec3::new(0.0, -30.0, 0.0), 60) else {
        return;
    };
    let start = w.health();
    activate(&mut w, PILLAR_REF);
    w.run(0.1);
    let rt = w.r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.trap_touch(PILLAR_REF, me, Touch::Start, [0.0; 3], [0.0; 3]);
    w.run(6.0);
    let took = start - w.health();
    eprintln!("pillar: {took}");
    // 8 of the explosion and its enchantment's 10 a second for 3 s.
    assert!((8.0..=45.0).contains(&took), "{took}");
    assert!(took > 20.0, "the enchantment too: {took}");
}

/// No enabled catapult is within a test's reach, so the warehouse's
/// ballista is made to fire a catapult's weapon (`Weapon.Fire`).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_catapults_shot_bursts_and_leaves_nothing_behind() {
    let Some(mut w) = warehouse(BEFORE_BALLISTA, 60) else {
        return;
    };
    let start = w.health();
    let rt = w.r.session.runtime_mut().expect("scripts");
    rt.fire_from(CATAPULT_WEAPON, BALLISTA, CATAPULT_AMMO);
    let mut seen = 0;
    for _ in 0..60 {
        w.run(0.1);
        let combat = &w.r.session.ai().expect("ai").driver.combat;
        seen += combat.arrows().iter().filter(|a| a.burst.is_some()).count();
    }
    let left = w.r.session.ai().expect("ai").driver.combat.arrows();
    let left = left.iter().filter(|a| a.burst.is_some()).count();
    eprintln!(
        "catapult: took {}, in flight for {seen}",
        start - w.health()
    );
    assert!(seen > 0, "it flew");
    assert_eq!(left, 0, "nothing stuck");
    assert!(start > w.health(), "it burst in reach");
}

/// `PlaceAtMe` of the opening's three fake explosions, at the player's
/// feet, takes nothing.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_openings_fake_explosions_and_a_wisps_death_give_and_take_nothing() {
    let Some(mut w) = warehouse(BEFORE_BALLISTA, 60) else {
        return;
    };
    let start = w.health();
    let rt = w.r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    for fake in [0x000d_56ce, 0x000e_6d59, 0x000e_6d5d] {
        rt.place_at(GlobalFormId(fake), me, 1).expect("placed");
    }
    // The wisps' death names an armour's constant enchantment.
    let magicka = rt.actor_value(me, "Magicka").expect("magicka");
    rt.place_at(GlobalFormId(0x000f_1189), me, 1)
        .expect("placed");
    w.run(2.0);
    assert_eq!(w.health(), start);
    let rt = w.r.session.runtime().expect("scripts");
    assert_eq!(rt.actor_value(me, "Magicka"), Some(magicka));
}

/// "A Blade in the Dark" at Kynesgrove: `FXDragonMoundScript` frees the
/// dragon and then places knock-down explosions of force at the mound,
/// which its race, "Not Pushable", stands through.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_kynesgrove_dragon_is_not_thrown_down_by_its_mounds_explosion() {
    let Some(data) = data_dir() else {
        return;
    };
    // Beside and over `MQ106DragonMoundREF` (`000CAF88`).
    let mound = Vec3::new(146_095.0, 13_652.0, -8_669.0);
    let feet = mound + Vec3::new(-1500.0, -400.0, 400.0);
    let setup = open_worldspace(&data, None, None, "Tamriel", (35, 3)).expect("Tamriel");
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(|_| FakeAudio::default()));
    config.ui.on = false;
    config.lod = false;
    config.start_pos = Some(feet + Vec3::Z * EYE_HEIGHT);
    let mut r = Headless {
        session: Session::exterior(setup, config),
        scene: RecordingScene::default(),
        dir,
    };
    r.until("the player to stand", 120, |s, _| {
        s.runtime().is_some() && s.player_grounded() && !s.world_paused()
    });
    let rt = r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.set_actor_value(me, "Health", 100_000.0);
    assert!(rt.start_quest(MQ106));
    assert!(rt.set_stage(MQ106, 50));
    // The stage's fragment tells the mound its dragon is home.
    for _ in 0..300 {
        r.step(&Input::default());
    }
    // The mound readies its dragon when its cell loads, which in play
    // is after stage 50 was set away from here; here it has loaded
    // already, so it is told so again.
    let rt = r.session.runtime_mut().expect("scripts");
    rt.send_event(MOUND, "OnCellLoad", Vec::new());
    for _ in 0..300 {
        r.step(&Input::default());
    }
    let rt = r.session.runtime_mut().expect("scripts");
    assert!(rt.is_ghost(SAHLOKNIR), "the dragon waits in its mound");
    assert!(rt.set_stage(MQ106, 100));
    let mut down = None;
    for frame in 0..900 {
        r.step(&Input::default());
        let rt = r.session.runtime().expect("scripts");
        if rt.is_ragdolled(SAHLOKNIR) {
            down.get_or_insert(frame);
        }
    }
    let rt = r.session.runtime().expect("scripts");
    assert!(!rt.is_ghost(SAHLOKNIR), "the dragon is out");
    assert_eq!(down, None, "thrown down at that frame");
}
