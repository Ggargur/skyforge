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
use sky_game::session::{Session, SessionConfig};
use sky_game::sink::RecordingScene;
use sky_loadorder::GlobalFormId;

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
    riders_and_horses_are_run_and_drawn(&mut r, end);
    // The script's move took the player out of the cells it started in.
    let at = r.session.camera().position;
    assert!(at.truncate().length() > 20_000.0, "{at}");
    let summary = log.summary();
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
