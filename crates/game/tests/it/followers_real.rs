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
use winit::keyboard::KeyCode;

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

/// The trade line of the vanilla dialogue opens her things; she wears the
/// armor and holds the sword she is given, over a cell left and entered,
/// and takes off what is taken back. She keeps her own armor.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_hireling_wears_what_a_trade_gives_her() {
    const TRADE: GlobalFormId = GlobalFormId(0x60020);
    const CUIRASS: GlobalFormId = GlobalFormId(0x1396B);
    const SWORD: GlobalFormId = GlobalFormId(0x139B9);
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
    let mut r = start(cell);
    let steps = |r: &mut Headless| {
        for _ in 0..60 {
            r.step(&Input::default());
        }
        let key = sky_game::adapt::actor_key(jenassa);
        assert_eq!(r.scene.count(&key), 1, "drawn once");
    };
    steps(&mut r);
    let own = r.session.worn_by(jenassa);
    let rt = r.session.runtime_mut().expect("runtime");
    let quest = ObjRef::new(form_handle(DIALOGUE_FOLLOWER), "DialogueFollowerScript");
    let her = ObjRef::new(form_handle(jenassa), "Actor");
    rt.vm_mut()
        .call_method(quest, "SetFollower", vec![Value::Object(her)]);
    steps(&mut r);
    let rt = r.session.runtime_mut().expect("runtime");
    let lines = rt.dialogue_choose(jenassa, TRADE);
    for line in &lines {
        rt.dialogue_line_ended(line);
    }
    steps(&mut r);
    let rt = r.session.runtime_mut().expect("runtime");
    assert_eq!(rt.dressed_actors(), [jenassa], "the line opened the trade");
    let me = rt.player();
    assert_eq!(
        rt.relationship_rank(jenassa, me),
        3,
        "a follower is an ally"
    );
    let max = rt.actor_value(jenassa, "carryweight").expect("carries");
    assert!(max >= 100.0, "{max}");
    let outfit = world.npc_outfit(rt.base_of(jenassa).expect("base"), jenassa);
    let armor: Vec<_> = own.iter().filter(|f| outfit.contains(f)).copied().collect();
    assert!(!armor.is_empty(), "{own:x?} {outfit:x?}");
    for &f in &armor {
        let refused = sky_game::follower_trade::refuses_take(&world, rt, jenassa, f);
        assert!(refused.is_some());
    }
    for f in [CUIRASS, SWORD] {
        rt.add_item(me, f, 1);
    }
    r.step(&Input::press(KeyCode::F5));
    r.step(&Input::release(KeyCode::F5));
    let quick = r.save_path();
    r.until("the quicksave", 60, |_, _| quick.exists());
    let give = |r: &mut Headless| {
        let rt = r.session.runtime_mut().expect("runtime");
        for f in [CUIRASS, SWORD] {
            assert_eq!(rt.transfer(me, jenassa, f, 1), 1);
        }
        for _ in 0..60 {
            r.step(&Input::default());
        }
    };
    // A load over that game takes it off again.
    give(&mut r);
    assert!(r.session.worn_by(jenassa).contains(&CUIRASS));
    r.step(&Input::press(KeyCode::F9));
    r.step(&Input::release(KeyCode::F9));
    r.until("the load", 120, |s, _| {
        s.stands() && !s.worn_by(jenassa).is_empty() && !s.worn_by(jenassa).contains(&CUIRASS)
    });
    steps(&mut r);
    let worn = r.session.worn_by(jenassa);
    assert!(
        armor.iter().all(|f| worn.contains(f)),
        "{worn:x?} {armor:x?}"
    );
    give(&mut r);
    let worn = r.session.worn_by(jenassa);
    assert!(
        worn.contains(&CUIRASS) && worn.contains(&SWORD),
        "{worn:x?}"
    );
    // Out of the cell and back, she still does.
    let inn = r.session.space();
    r.session.use_nearest_door();
    r.until("Whiterun", 120, |s, _| s.space() != inn && s.stands());
    // She runs there once the AI has read her again.
    r.until("her", 120, |s, _| !s.worn_by(jenassa).is_empty());
    steps(&mut r);
    let worn = r.session.worn_by(jenassa);
    assert!(
        worn.contains(&CUIRASS) && worn.contains(&SWORD),
        "{worn:x?}"
    );
    let rt = r.session.runtime_mut().expect("runtime");
    for f in [CUIRASS, SWORD] {
        assert_eq!(rt.transfer(jenassa, me, f, 1), 1);
    }
    steps(&mut r);
    let worn = r.session.worn_by(jenassa);
    assert!(
        !worn.contains(&CUIRASS) && !worn.contains(&SWORD),
        "{worn:x?}"
    );
    assert!(
        armor.iter().all(|f| worn.contains(f)),
        "{worn:x?} {armor:x?}"
    );
}

/// A trade opened leaves on a follower what its record gives it that no
/// one can carry (Ahtar's executioner's clothes, a riekling's spear), and
/// armor the player enchanted is drawn as the armor it was.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_trade_leaves_on_what_no_one_can_carry() {
    use sky_game::follower_trade::best_gear;
    let Ok(data) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let data = PathBuf::from(data);
    let cell =
        sky_game::setup::load_cell(&data, None, None, "WhiterunDrunkenHuntsman").expect("the inn");
    let world = cell.world.clone();
    let log = GameLog::new(None).expect("log");
    let mut rt =
        sky_runtime::Runtime::new(world.clone(), sky_papyrus::MemorySource::default(), log);
    let robes = GlobalFormId(0xCF8B3);
    let spear = GlobalFormId::new(4, 0x1B935);
    for (actor, form) in [
        (GlobalFormId(0x198B0), robes),
        (GlobalFormId::new(4, 0x38C09), spear),
    ] {
        rt.fill_inventory(actor);
        assert_eq!(rt.item_count(actor, form), 0, "not to be carried");
        let gear = best_gear(&world, &rt, actor, false);
        let armor = gear.armor.iter().filter_map(|a| a.form);
        let mut worn = armor.chain(gear.weapon.iter().map(|w| w.form));
        assert!(worn.any(|f| f == form), "{actor:?} {gear:?}");
    }
    let made = GlobalFormId::new(sky_runtime::CREATED_PLUGIN, 0x900);
    let cuirass = GlobalFormId(0x1396B);
    let mut snap = rt.snapshot();
    snap.crafting.items = vec![sky_runtime::crafting::CreatedItem {
        id: made,
        base: cuirass,
        enchantment: GlobalFormId(0x7A0F9),
        charge: 0,
        name: String::new(),
        value: 1,
    }];
    rt.restore(&snap);
    let ahtar = GlobalFormId(0x198B0);
    rt.add_item(ahtar, made, 1);
    let gear = best_gear(&world, &rt, ahtar, false);
    assert!(gear.armor.iter().any(|a| a.form == Some(made)), "{gear:?}");
    let drawn = sky_game::follower_trade::armor_records(&rt, &gear);
    assert!(drawn.contains(&cuirass) && !drawn.contains(&made));
}
