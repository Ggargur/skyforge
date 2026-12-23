//! A follower on the game's own records: Jenassa, the hireling of the
//! Drunken Huntsman, hired by the vanilla `DialogueFollower` quest's own
//! function, offers her own topics, comes through the door to Whiterun,
//! arrives after a fast travel to Riverwood, waits when told to and is
//! dismissed. Needs SKYRIM_DATA.

use std::path::PathBuf;

use glam::Vec3;
use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::session::{Input, Session, SessionConfig};
use sky_game::sink::RecordingScene;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::form_handle;

use crate::common::Headless;

/// `DialogueFollower` and Riverwood's map marker in `Skyrim.esm`.
const DIALOGUE_FOLLOWER: GlobalFormId = GlobalFormId(0x750BA);
const RIVERWOOD: GlobalFormId = GlobalFormId(0x162A4);
/// `MQ201HiddenHoldingContainerREF`, the stand-in that holds the player's
/// gear and that `MQ201` makes a teammate, and the cell it waits in.
const HOLDER: GlobalFormId = GlobalFormId(0x39F1E);
const HOLDER_CELL: GlobalFormId = GlobalFormId(0x1037E7);

/// A session in the interior `cell`, its scripts running.
fn start(cell: sky_game::setup::CellSetup) -> Headless {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(|_| FakeAudio::default()));
    config.ui.on = false;
    config.lod = false;
    let mut r = Headless {
        session: Session::interior(cell, config),
        scene: RecordingScene::default(),
        dir,
    };
    r.until("the start", 120, |s, _| s.runtime().is_some() && s.stands());
    r
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_teammate_without_a_follow_package_stays_where_it_is() {
    let Ok(data) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let data = PathBuf::from(data);
    let cell =
        sky_game::setup::load_cell(&data, None, None, "WhiterunDrunkenHuntsman").expect("the inn");
    let mut r = start(cell);
    let rt = r.session.runtime_mut().expect("runtime");
    assert_eq!(rt.parent_cell(HOLDER), Some(HOLDER_CELL));
    rt.set_player_teammate(HOLDER, true);
    for _ in 0..240 {
        r.step(&Input::default());
    }
    let rt = r.session.runtime().expect("runtime");
    assert_eq!(rt.parent_cell(HOLDER), Some(HOLDER_CELL));
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_hireling_follows_through_a_door_and_a_fast_travel() {
    let Ok(data) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let data = PathBuf::from(data);
    let cell =
        sky_game::setup::load_cell(&data, None, None, "WhiterunDrunkenHuntsman").expect("the inn");
    let world = cell.world.clone();
    let jenassa = cell
        .refs
        .iter()
        .find(|r| {
            r.base
                .and_then(|b| world.edid_of(b))
                .is_some_and(|e| e.eq_ignore_ascii_case("HirelingJenassa"))
        })
        .expect("Jenassa")
        .id;
    // `PlayerFollowerPackage`'s follow keeps between 256 and 384.
    let package = sky_game::ai::load_package(&world, GlobalFormId(0x5C84B)).expect("package");
    let radii = package.tree.iter().flat_map(|t| &t.choices);
    assert!(radii.map(|c| c.allow.follow).any(|f| f == Some((256, 384))));
    let mut r = start(cell);

    let hire = |r: &mut Headless, name: &str, args: Vec<Value>| {
        let rt = r.session.runtime_mut().expect("runtime");
        let quest = ObjRef::new(form_handle(DIALOGUE_FOLLOWER), "DialogueFollowerScript");
        rt.vm_mut().call_method(quest, name, args);
        for _ in 0..30 {
            r.step(&Input::default());
        }
    };
    let topics = |r: &mut Headless| {
        let rt = r.session.runtime_mut().expect("runtime");
        let offered = rt.dialogue_topics(jenassa);
        offered.into_iter().map(|t| t.topic.0).collect::<Vec<_>>()
    };
    let before = topics(&mut r);
    let her = ObjRef::new(form_handle(jenassa), "Actor");
    hire(&mut r, "SetFollower", vec![Value::Object(her)]);
    let rt = r.session.runtime().expect("runtime");
    assert!(rt.is_player_teammate(jenassa), "hired");
    assert_eq!(rt.alias_ref(DIALOGUE_FOLLOWER, 0), Some(jenassa));
    let after = topics(&mut r);
    assert!(
        !before.contains(&0x5C80C) && after.contains(&0x5C80C),
        "her own topics"
    );

    // Where she is once she has come, and how far from the player.
    let comes = |r: &mut Headless, what: &str| {
        let space = r.session.space();
        r.until(what, 120, |s, _| {
            let eye = s.camera().position;
            let Some(rt) = s.runtime() else { return false };
            let at = rt.position(jenassa).map(Vec3::from);
            s.space() == space
                && s.stands()
                && at.is_some_and(|p| p.truncate().distance(eye.truncate()) < 512.0)
        });
        for _ in 0..60 {
            r.step(&Input::default());
        }
        let rt = r.session.runtime().expect("runtime");
        let at = Vec3::from(rt.position(jenassa).expect("placed"));
        let feet = r.session.camera().position - Vec3::Z * sky_game::adapt::EYE_HEIGHT;
        eprintln!("{what}: {at} by the player at {feet}");
        assert!(at.truncate().distance(feet.truncate()) > 30.0, "{what}");
        assert!((at.z - feet.z).abs() < 160.0, "{what}: on the floor");
        rt.parent_cell(jenassa)
    };

    let inn = r.session.space();
    r.session.use_nearest_door();
    r.until("Whiterun", 120, |s, _| s.space() != inn && s.stands());
    let outside = comes(&mut r, "through the door");

    let rt = r.session.runtime_mut().expect("runtime");
    let flags = rt.map_marker(RIVERWOOD).expect("a marker");
    rt.discover_map_marker(RIVERWOOD, flags);
    r.session
        .fast_travel(RIVERWOOD, &mut r.scene)
        .expect("travels");
    r.until("Riverwood", 180, |s, _| {
        s.fast_travels().0 == 1 && s.stands()
    });
    let riverwood = comes(&mut r, "after the fast travel");
    assert_ne!(outside, riverwood);

    // Told to wait, she stays when the player leaves.
    hire(&mut r, "FollowerWait", Vec::new());
    let tamriel = r.session.space();
    r.session.use_nearest_door();
    r.until("a house of Riverwood", 120, |s, _| {
        s.space() != tamriel && s.stands()
    });
    for _ in 0..120 {
        r.step(&Input::default());
    }
    let rt = r.session.runtime().expect("runtime");
    assert!(rt.is_waiting_for_player(jenassa));
    assert_eq!(rt.parent_cell(jenassa), riverwood, "she waits outside");

    hire(
        &mut r,
        "DismissFollower",
        vec![Value::Int(0), Value::Int(1)],
    );
    for _ in 0..180 {
        r.step(&Input::default());
    }
    let rt = r.session.runtime().expect("runtime");
    assert!(!rt.is_player_teammate(jenassa), "dismissed");
    assert_eq!(rt.alias_ref(DIALOGUE_FOLLOWER, 0), None);
}
