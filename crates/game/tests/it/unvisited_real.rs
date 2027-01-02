//! Issue #337 on the real data: people of places never visited.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it unvisited_real:: -- --ignored --nocapture --test-threads 1
//! ```

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use sky_ai::GameTime;
use sky_game::ai::CellAi;
use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::live::Census;
use sky_game::session::{Input, Session, SessionConfig};
use sky_game::sink::RecordingScene;
use sky_game::sky::SkyClock;
use sky_loadorder::GlobalFormId;
use sky_world::World;

use crate::common::Headless;
use crate::live_real::{DT, TIME_SCALE, Town, mare_door_outside};

/// The persistent actor of the base named `base`.
fn actor(world: &World<'_>, base: &str) -> GlobalFormId {
    world
        .persistent_actors()
        .into_iter()
        .find(|a| {
            world.edid_of(a.base).as_deref() == Some(base)
                && a.position.iter().all(|v| v.is_finite())
        })
        .unwrap_or_else(|| panic!("no {base}"))
        .reference
}

/// Carlotta, Fralia and Anoriath keep stalls in Whiterun's market.
const TRADERS: [&str; 3] = ["CarlottaValentia", "FraliaGrayMane", "Anoriath"];

/// Whiterun at `hour` for the first time, the player outside the Mare,
/// its cells and the AI's reads in and a second of frames run.
fn whiterun(hour: f32) -> Option<Town<RecordingScene>> {
    let mut town = Town::in_space(
        |_| RecordingScene::default(),
        "WhiterunWorld",
        mare_door_outside,
    )?;
    town.clock = SkyClock::new(hour, TIME_SCALE);
    town.settle();
    town.read_ai();
    for _ in 0..(1.0 / DT) as usize {
        town.frame(true);
    }
    Some(town)
}

/// Who of the traders is out in Whiterun, running and drawn.
fn out(town: &Town<RecordingScene>) -> Vec<&'static str> {
    TRADERS
        .into_iter()
        .filter(|name| {
            let id = actor(&town.world, name);
            town.ai.driver.ai.actor(id).is_some() && town.host.is_shown(id)
        })
        .collect()
}

/// Waits `hours` as sleeping and waiting do: the clock jumps and the
/// actors are put where their packages have them.
fn wait(town: &mut Town<RecordingScene>, hours: f32) {
    town.host.sync_clock(&town.clock);
    town.clock.game_seconds += f64::from(hours) * 3600.0;
    town.clock.hour = sky_world::sky::wrap_hour(town.clock.hour + hours);
    town.host.sync_clock(&town.clock);
    let days = town.host.game_days().expect("days");
    let time = GameTime::from_days_since_start(days);
    let moved = town.ai.skip_time(&town.world, Some(&mut town.host), &time);
    eprintln!("waited {hours} h: {moved} moved");
    town.read_ai();
    for _ in 0..(1.0 / DT) as usize {
        town.frame(true);
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_first_visit_to_whiterun_has_its_people() {
    let Some(town) = whiterun(12.0) else { return };
    let running: BTreeSet<GlobalFormId> = (town.ai.driver.ai.actors().iter())
        .map(|a| a.reference)
        .collect();
    eprintln!(
        "noon: {} run, {} known, {} unseen, traders out {:?}",
        running.len(),
        town.ai.known(),
        town.ai.unseen(),
        out(&town)
    );
    assert_eq!(out(&town), TRADERS, "noon");
    // At their stalls, not heaped where they came in.
    for name in TRADERS {
        let id = actor(&town.world, name);
        let feet = town.ai.driver.ai.actor(id).expect("runs").feet();
        let stall = town.ai.offstage(id).expect("a visitor").target;
        eprintln!(
            "{name}: {:.0} from the stall at {stall}",
            feet.distance(stall)
        );
        assert!(feet.distance(stall) < 768.0, "{name}: {feet} {stall}");
    }
    // The same people the second time.
    let Some(again) = whiterun(12.0) else { return };
    let second: BTreeSet<GlobalFormId> = (again.ai.driver.ai.actors().iter())
        .map(|a| a.reference)
        .collect();
    assert_eq!(running, second);
    // Who is elsewhere is not in the save: the runtime was not told.
    let rt = town.host.runtime().expect("runtime");
    let unseen: Vec<_> = (town.world.persistent_actors().into_iter())
        .filter(|a| town.ai.is_unseen(a.reference))
        .collect();
    assert!(!unseen.is_empty());
    assert!(unseen.iter().all(|a| rt.moved_actor(a.reference).is_none()));
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_market_empties_at_night_and_fills_while_one_waits() {
    let Some(mut town) = whiterun(22.0) else {
        return;
    };
    assert_eq!(out(&town), Vec::<&str>::new(), "22 h");
    wait(&mut town, 12.0);
    assert_eq!(out(&town), TRADERS, "after waiting to 10 h");
    // Home at night, and a load by day: the runtime has them at home.
    wait(&mut town, 12.0);
    assert_eq!(out(&town), Vec::<&str>::new(), "22 h again");
    town.ai.loaded(Vec::new());
    town.clock.game_seconds += 12.0 * 3600.0;
    town.clock.hour = 10.0;
    town.read_ai();
    for _ in 0..(1.0 / DT) as usize {
        town.frame(true);
    }
    assert_eq!(out(&town), TRADERS, "10 h, after a load");
}

/// Who runs in the interior `cell` at `hour`, the session starting there.
fn inside(cell: &str, hour: f32) -> Option<Vec<String>> {
    let Ok(data) = std::env::var("SKYRIM_DATA").map(PathBuf::from) else {
        return None;
    };
    let cell = sky_game::setup::load_cell(&data, None, None, cell).expect("load");
    let world = Arc::clone(&cell.world);
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(|_| FakeAudio::default()));
    config.clock = SkyClock::new(hour, TIME_SCALE);
    config.ui.on = false;
    config.lod = false;
    let mut r = Headless {
        session: Session::interior(cell, config),
        scene: RecordingScene::default(),
        dir,
    };
    r.until("the start", 120, |s, _| s.runtime().is_some() && s.stands());
    r.until("the AI's reads", 120, |s, _| {
        s.ai().is_some_and(|ai| ai.pending() == 0)
    });
    for _ in 0..240 {
        r.step(&Input::default());
    }
    let ai = r.session.ai().expect("ai");
    let mut guests: Vec<String> = (ai.driver.ai.actors().iter())
        .filter_map(|a| {
            let base = r.session.runtime()?.base_of(a.reference)?;
            world.edid_of(base)
        })
        .collect();
    guests.sort();
    eprintln!("at {hour} h: {guests:?}");
    Some(guests)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_bannered_mare_has_its_guests_in_the_evening() {
    let Some(guests) = inside("WhiterunBanneredMare", 20.0) else {
        return;
    };
    // Jon from the Battle-Borns' and Uthgerd, neither of them of the
    // Mare's own cell.
    for who in ["JonBattleBorn", "Uthgerd"] {
        assert!(guests.iter().any(|g| g == who), "{who}: {guests:?}");
    }
}

/// Dragonsreach's cell places no guard; Commander Caius, whose record is
/// the barracks', is up there at noon.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn dragonsreach_has_the_commander_at_noon() {
    let Some(inside) = inside("WhiterunDragonsreach", 12.0) else {
        return;
    };
    for who in ["BalgruuftheGreater", "CommanderCaius"] {
        assert!(inside.iter().any(|g| g == who), "{who}: {inside:?}");
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA; a report"]
fn the_ais_frame_in_whiterun_at_noon() {
    let Some(mut town) = Town::in_space(
        |_| RecordingScene::default(),
        "WhiterunWorld",
        mare_door_outside,
    ) else {
        return;
    };
    town.clock = SkyClock::new(12.0, TIME_SCALE);
    let grids = town.settle();
    let t = Instant::now();
    let census = Census::read(&town.world);
    eprintln!("census: {:.1?}", t.elapsed());
    let capsule = Default::default();
    let t = Instant::now();
    let read: usize = (grids.iter())
        .filter_map(|g| town.world.exterior_id(town.ws, g.0, g.1))
        .map(|c| {
            CellAi::read_people(&town.world, c, census.of(c), capsule)
                .actors
                .len()
        })
        .sum();
    eprintln!(
        "{read} people of {} cells read in {:.1?}",
        grids.len(),
        t.elapsed()
    );
    // The frames while the AI's reads come in.
    let (mut worst, t) = (town.frame(true), Instant::now());
    while town.ai.pending() > 0 && t.elapsed().as_secs() < 60 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        worst = worst.max(town.frame(true));
    }
    eprintln!("worst AI frame while reading: {worst:.1?}");
    for _ in 0..(1.0 / DT) as usize {
        town.frame(true);
    }
    let mut times: Vec<_> = (0..3000).map(|_| town.frame(true)).collect();
    times.sort_unstable();
    let ms = |i: usize| times[i].as_secs_f64() * 1e3;
    eprintln!(
        "AI: p50 {:.3} ms, p99 {:.3} ms, max {:.3} ms; {} run, {} known, {} unseen",
        ms(1500),
        ms(2970),
        ms(2999),
        town.ai.driver.ai.actors().len(),
        town.ai.known(),
        town.ai.unseen()
    );
}
