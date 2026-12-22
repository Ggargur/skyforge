//! Sleeping and waiting on the real game data, headless: a day in
//! Whiterun passes and the market traders are where their schedules have
//! them; a night in the Bannered Mare's bed gives the inn's rest.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it sleep_real:: -- --ignored --nocapture --test-threads 1
//! ```

use std::path::PathBuf;
use std::sync::Arc;

use crate::common;

use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::session::{Input, Session, SessionConfig};
use sky_game::sink::RecordingScene;
use sky_game::sky::SkyClock;
use sky_loadorder::GlobalFormId;
use sky_world::World;
use winit::keyboard::KeyCode;

/// Market traders with a stall: the interior cell they live in and their
/// placed references in `Skyrim.esm`.
const TRADERS: [(&str, &str, u32); 2] = [
    (
        "Carlotta Valentia",
        "WhiterunCarlottaValentiasHouse",
        0x1a675,
    ),
    ("Anoriath", "WhiterunDrunkenHuntsman", 0x1a680),
];

fn data_dir() -> Option<PathBuf> {
    let d = std::env::var_os("SKYRIM_DATA").map(PathBuf::from);
    if d.is_none() {
        eprintln!("SKYRIM_DATA not set; skipping");
    }
    d
}

fn config(dir: &std::path::Path, hour: f32) -> SessionConfig<FakeAudio> {
    let mut c = SessionConfig::<FakeAudio>::default();
    c.saves.dir = dir.to_path_buf();
    c.saves.autosave = false;
    c.scripts = Some(GameLog::new(Some(&dir.join("papyrus.log"))).expect("log"));
    c.audio = Some(Box::new(|_| FakeAudio::default()));
    c.ui.on = false;
    c.lod = false;
    c.clock = SkyClock::new(hour, 20.0);
    c
}

/// Frames until the scripts run and the actors around have been read.
fn settle(r: &mut common::Headless) {
    r.until("the scripts to start", 120, |s, _| s.runtime().is_some());
    for _ in 0..400 {
        r.step(&Input::default());
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn after_waiting_whiteruns_traders_are_where_their_schedules_have_them() {
    let Some(data) = data_dir() else { return };
    for (name, home, id) in TRADERS {
        let dir = tempfile::tempdir().expect("temp dir");
        let cell = sky_game::setup::load_cell(&data, None, None, home).expect("their home");
        let world = Arc::clone(&cell.world);
        let house = world
            .ids_with_signature(*b"CELL")
            .into_iter()
            .find(|&c| {
                world
                    .edid_of(c)
                    .is_some_and(|e| e.eq_ignore_ascii_case(home))
            })
            .expect("the cell");
        let mut r = common::Headless {
            session: Session::interior(cell, config(dir.path(), 10.0)),
            scene: RecordingScene::default(),
            dir,
        };
        settle(&mut r);
        r.step(&Input::press(KeyCode::F1));
        let actor = GlobalFormId::new(0, id);
        let see = |r: &common::Headless, when: &str| {
            let rt = r.session.runtime().expect("runtime");
            let cell = rt.parent_cell(actor).expect("a cell");
            let p = rt.position(actor).expect("placed");
            eprintln!(
                "{when}: {name} in {:?} at {p:?}",
                world.edid_of(cell).unwrap_or_default()
            );
            (cell, glam::Vec3::from(p))
        };
        let market = see(&r, "10:00");
        assert_ne!(market.0, house, "{name} trades at 10:00");
        r.session.rest(false, 13).expect("may wait");
        r.step(&Input::default());
        assert_eq!(see(&r, "23:00").0, house, "{name} is home at night");
        r.session.rest(false, 24).expect("may wait");
        for _ in 0..30 {
            r.step(&Input::default());
        }
        assert_eq!(see(&r, "23:00 the next day").0, house);
        r.session.rest(false, 11).expect("may wait");
        for _ in 0..30 {
            r.step(&Input::default());
        }
        let again = see(&r, "10:00 two days on");
        assert_ne!(again.0, house, "{name} trades again");
        assert!(
            again.1.distance(market.1) < 600.0,
            "{name} is {} from the stall",
            again.1.distance(market.1)
        );
    }
}

/// The spell `edid` of the load order.
fn spell(world: &World<'_>, edid: &str) -> GlobalFormId {
    world
        .ids_with_signature(*b"SPEL")
        .into_iter()
        .find(|&s| {
            world
                .edid_of(s)
                .is_some_and(|e| e.eq_ignore_ascii_case(edid))
        })
        .expect("the spell")
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_night_in_the_bannered_mare_leaves_the_player_well_rested() {
    let Some(data) = data_dir() else { return };
    let dir = tempfile::tempdir().expect("temp dir");
    let mare =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("the Mare");
    let world = Arc::clone(&mare.world);
    let mut r = common::Headless {
        session: Session::interior(mare, config(dir.path(), 22.0)),
        scene: RecordingScene::default(),
        dir,
    };
    settle(&mut r);
    r.step(&Input::press(KeyCode::F1));
    let rested = spell(&world, "WellRested");
    let has = |r: &common::Headless| {
        let rt = r.session.runtime().expect("runtime");
        rt.actor_spells(rt.player()).contains(&rested)
    };
    assert!(!has(&r));
    r.session.rest(true, 8).expect("may sleep");
    r.until("the sleep quest's script", 30, |s, _| {
        s.runtime()
            .is_some_and(|rt| rt.actor_spells(rt.player()).contains(&rested))
    });
    // The bonus stays through a save and a load.
    r.step(&Input::press(KeyCode::F5));
    let path = r.save_path();
    r.until("the save to be written", 30, |_, _| path.exists());
    r.step(&Input::press(KeyCode::F9));
    for _ in 0..200 {
        r.step(&Input::default());
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(has(&r));
}
