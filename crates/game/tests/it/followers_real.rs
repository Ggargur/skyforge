//! A follower on the game's own records: Jenassa, the hireling of the
//! Drunken Huntsman, hired by the vanilla `DialogueFollower` quest's own
//! function, offers her own topics, comes through the door to Whiterun,
//! arrives after a fast travel to Riverwood, waits when told to and is
//! dismissed. Needs SKYRIM_DATA.

use std::path::PathBuf;

use glam::Vec3;
use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::player::Act;
use sky_game::session::{Input, Pointer, PointerButton, Session, SessionConfig};
use sky_game::sink::RecordingScene;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_runtime::favor::FavorOrder;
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

/// Walking on outdoors, she is drawn however far the cell she was first
/// shown in is left behind (#661: 19).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_hireling_stays_drawn_as_the_cells_behind_her_unload() {
    const WATCHTOWER_MARKER: GlobalFormId = GlobalFormId(0x000D_B889);
    let Ok(data) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let data = PathBuf::from(data);
    let cell =
        sky_game::setup::load_cell(&data, None, None, "WhiterunDrunkenHuntsman").expect("the inn");
    let jenassa = hireling(&cell);
    let mut r = start(cell);
    r.console("tgm");
    let rt = r.session.runtime_mut().expect("runtime");
    let quest = ObjRef::new(form_handle(DIALOGUE_FOLLOWER), "DialogueFollowerScript");
    let her = ObjRef::new(form_handle(jenassa), "Actor");
    rt.vm_mut()
        .call_method(quest, "SetFollower", vec![Value::Object(her)]);
    wait(&mut r, 30);

    let key = sky_game::adapt::actor_key(jenassa);
    // The marker, then 4300 units farther west each time: cells go at
    // distance 4.
    for step in 0..9 {
        let rt = r.session.runtime_mut().expect("runtime");
        let object = |id| ObjRef::new(form_handle(id), "ObjectReference");
        let player = rt.player();
        let args = vec![
            Value::Object(object(WATCHTOWER_MARKER)),
            Value::Float(-4300.0 * step as f32),
            Value::Float(0.0),
            Value::Float(50.0),
            Value::Bool(false),
        ];
        rt.vm_mut().call_method(object(player), "MoveTo", args);
        wait(&mut r, 400);
        assert_eq!(r.scene.count(&key), 1, "move {step}");
    }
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

/// A hired follower, reached and talked to as a player does it: the
/// activate key and the dialogue menu's keys. It stands and faces the
/// player, its favour state is entered by its line, the crosshair sends
/// it to a spot and has it pick a thing up, and a load ends the state.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn a_hireling_takes_orders_from_the_crosshair() {
    const DO_SOMETHING: GlobalFormId = GlobalFormId(0x26E0E);
    const KETTLE: GlobalFormId = GlobalFormId(381404);
    let Ok(data) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let data = PathBuf::from(data);
    let cell =
        sky_game::setup::load_cell(&data, None, None, "WhiterunDrunkenHuntsman").expect("the inn");
    let jenassa = hireling(&cell);
    let mut r = start_with_menus(cell, &data, jenassa);
    wait(&mut r, 60);
    let rt = r.session.runtime_mut().expect("runtime");
    let quest = ObjRef::new(form_handle(DIALOGUE_FOLLOWER), "DialogueFollowerScript");
    let her = ObjRef::new(form_handle(jenassa), "Actor");
    rt.vm_mut()
        .call_method(quest, "SetFollower", vec![Value::Object(her)]);
    wait(&mut r, 60);

    // "I need you to do something."
    order_talk(&mut r, jenassa, DO_SOMETHING);
    let favor = |r: &Headless| r.session.runtime().expect("runtime").favor();
    r.until("the favour state", 60, |s, _| {
        s.runtime().is_some_and(|rt| rt.favor().is_some()) && !s.menu_open()
    });
    assert_eq!(favor(&r).expect("state").actor, jenassa);

    // A spot of floor away from her: she walks there and waits.
    let at = |r: &Headless| {
        let rt = r.session.runtime().expect("runtime");
        Vec3::from(rt.position(jenassa).expect("placed"))
    };
    let from = at(&r);
    let player = r.session.camera().position;
    let feet = player - Vec3::Z * sky_game::adapt::EYE_HEIGHT;
    let spot = feet + (feet - from).with_z(0.0).normalize() * 220.0;
    look_at(&mut r, spot);
    r.step(&Input::press(KeyCode::KeyE));
    r.step(&Input::release(KeyCode::KeyE));
    let order = favor(&r).and_then(|f| f.order);
    let Some(FavorOrder::Go(sent)) = order else {
        panic!("sent to a place: {order:?}");
    };
    r.until("her there", 120, |s, _| {
        s.runtime().is_some_and(|rt| rt.favor().is_none())
    });
    let rt = r.session.runtime().expect("runtime");
    assert!(rt.is_waiting_for_player(jenassa), "arrived, not refused");
    let there = at(&r);
    assert!(there.distance(Vec3::from(sent)) < 170.0, "{there} {sent:?}");
    assert!(there.distance(from) > 60.0, "she walked");

    // A kettle on the inn's floor, the inn's own: she picks it up.
    let rt = r.session.runtime_mut().expect("runtime");
    rt.set_actor_value(jenassa, "waitingforplayer", 0.0);
    wait(&mut r, 120);
    let rt = r.session.runtime().expect("runtime");
    let kettle = rt.base_of(KETTLE).expect("a kettle");
    let had = rt.item_count(jenassa, kettle);
    assert!(rt.stolen_from(KETTLE, rt.player()).is_some(), "owned");
    order_talk(&mut r, jenassa, DO_SOMETHING);
    r.until("the favour state again", 60, |s, _| {
        s.runtime().is_some_and(|rt| rt.favor().is_some()) && !s.menu_open()
    });
    // Saved and loaded while she awaits the order: the load ends it.
    r.step(&Input::press(KeyCode::F5));
    r.step(&Input::release(KeyCode::F5));
    let quick = r.save_path();
    r.until("the quicksave", 60, |_, _| quick.exists());
    wait(&mut r, 30);
    r.step(&Input::press(KeyCode::F9));
    r.step(&Input::release(KeyCode::F9));
    r.until("the load", 120, |s, _| {
        s.stands() && s.runtime().is_some_and(|rt| rt.favor().is_none())
    });
    wait(&mut r, 120);
    order_talk(&mut r, jenassa, DO_SOMETHING);
    r.until("after the load", 60, |s, _| {
        s.runtime().is_some_and(|rt| rt.favor().is_some()) && !s.menu_open()
    });
    let lies = r.session.runtime().expect("runtime").position(KETTLE);
    let lies = Vec3::from(lies.expect("it lies there"));
    look_at(&mut r, lies + Vec3::Z * 8.0);
    wait(&mut r, 40);
    let prompt = r.session.crosshair_prompt().expect("a prompt");
    assert!(prompt.contains("Kettle"), "{prompt}");
    r.step(&Input::press(KeyCode::KeyE));
    r.step(&Input::release(KeyCode::KeyE));
    assert_eq!(
        favor(&r).and_then(|f| f.order),
        Some(FavorOrder::PickUp(KETTLE))
    );
    r.until("the kettle", 120, |s, _| {
        s.runtime().is_some_and(|rt| rt.favor().is_none())
    });
    let rt = r.session.runtime().expect("runtime");
    assert_eq!(rt.item_count(jenassa, kettle), had + 1, "into her things");
    assert_eq!(rt.item_count(rt.player(), kettle), 0);
    assert!(rt.is_held(KETTLE), "gone from the floor");

    // Tab lets her go without an order.
    order_talk_by(&mut r, jenassa, DO_SOMETHING, true);
    r.until("once more", 60, |s, _| {
        s.runtime().is_some_and(|rt| rt.favor().is_some()) && !s.menu_open()
    });
    // Looking about the floor behind the player, away from her, for a
    // place reads no settings again.
    let eye = r.session.camera().position;
    let away = (eye - at(&r)).with_z(0.0).normalize();
    let reads = r.session.world().settings_reads();
    let mut places = 0;
    for side in [-40.0, -20.0, 0.0, 20.0, 40.0] {
        let aside = Vec3::new(-away.y, away.x, 0.0) * side;
        look_at(&mut r, eye + away * 60.0 + aside - Vec3::Z * 120.0);
        places += usize::from(r.session.crosshair_prompt() == Some("Wait There"));
    }
    assert!(places > 1, "places in view: {places}");
    assert_eq!(r.session.world().settings_reads(), reads);
    r.step(&Input::press(KeyCode::Tab));
    r.step(&Input::release(KeyCode::Tab));
    wait(&mut r, 5);
    assert_eq!(favor(&r), None);
    assert!(!r.session.menu_open(), "no menu opened");

    // "Wait here." and "Follow me." by the same way.
    let waits = |s: &sky_game::session::Session<FakeAudio>| {
        s.runtime()
            .is_some_and(|rt| rt.is_waiting_for_player(jenassa))
    };
    order_talk(&mut r, jenassa, GlobalFormId(0x75084));
    r.until("she waits", 60, |s, _| waits(s) && !s.menu_open());
    order_talk(&mut r, jenassa, GlobalFormId(0x75083));
    r.until("she follows", 60, |s, _| !waits(s) && !s.menu_open());
}

/// `--talk-to` from across the inn stands the player by the speaker: the
/// conversation stays.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn talking_to_a_far_actor_does_not_end_as_walked_away() {
    let Ok(data) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let data = PathBuf::from(data);
    let cell =
        sky_game::setup::load_cell(&data, None, None, "WhiterunDrunkenHuntsman").expect("the inn");
    let jenassa = hireling(&cell);
    let mut r = start_with_menus(cell, &data, jenassa);
    wait(&mut r, 60);
    let far = |r: &Headless| {
        let rt = r.session.runtime().expect("runtime");
        let at = Vec3::from(rt.position(jenassa).expect("placed"));
        at.distance(r.session.camera().position)
    };
    assert!(far(&r) > sky_game::session::TALK_RANGE, "{}", far(&r));
    assert!(r.session.talk_to(jenassa));
    wait(&mut r, 120);
    assert!(r.session.menu_open(), "still talking");
    assert!(far(&r) < 200.0, "{}", far(&r));
}

fn hireling(cell: &sky_game::setup::CellSetup) -> GlobalFormId {
    let world = &cell.world;
    let is_her = |b| {
        world
            .edid_of(b)
            .is_some_and(|e| e.eq_ignore_ascii_case("HirelingJenassa"))
    };
    let her = cell.refs.iter().find(|r| r.base.is_some_and(is_her));
    her.expect("Jenassa").id
}

/// [`start`] with the game's menus; `Act::Meet` and `Face` pick `actor`.
fn start_with_menus(
    cell: sky_game::setup::CellSetup,
    data: &std::path::Path,
    actor: GlobalFormId,
) -> Headless {
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(|_| FakeAudio::default()));
    config.ui.data_dir = data.to_path_buf();
    config.lod = false;
    config.act_target.actor = Some(actor);
    config.act_target.distance = 120.0;
    let mut r = Headless {
        session: Session::interior(cell, config),
        scene: RecordingScene::default(),
        dir,
    };
    let gpu = pollster::block_on(sky_render::Gpu::headless()).expect("gpu");
    r.session.start_ui(sky_game::sink::UiTarget {
        gpu: sky_ui::UiGpu::new(&gpu.instance, &gpu.adapter, &gpu.device, &gpu.queue),
        format: wgpu::TextureFormat::Rgba8Unorm,
        size: (1280, 720),
    });
    r.until("the start", 120, |s, _| s.runtime().is_some() && s.stands());
    r
}

/// Frames at a pace the workers and movies keep up with.
fn wait(r: &mut Headless, frames: usize) {
    for _ in 0..frames {
        r.step(&Input::default());
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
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

/// Walks up to `actor`, faces it, activates it and chooses `topic` with
/// the menu's keys; while the menu is up it stands and faces the player.
fn order_talk(r: &mut Headless, actor: GlobalFormId, topic: GlobalFormId) {
    order_talk_by(r, actor, topic, false)
}

/// [`order_talk`], the topic chosen with a click when `click`.
fn order_talk_by(r: &mut Headless, actor: GlobalFormId, topic: GlobalFormId, click: bool) {
    let tap = |r: &mut Headless, key| {
        r.step(&Input::press(key));
        r.step(&Input::release(key));
        wait(r, 3);
    };
    r.step(&Input::act(Act::Meet));
    wait(r, 30);
    r.step(&Input::act(Act::Face));
    wait(r, 3);
    tap(r, KeyCode::KeyE);
    wait(r, 30);
    assert!(r.session.menu_open(), "talking");
    let at = |r: &Headless| {
        let rt = r.session.runtime().expect("runtime");
        Vec3::from(rt.position(actor).expect("placed"))
    };
    let stood = at(r);
    // The greeting is skipped.
    tap(r, KeyCode::Enter);
    wait(r, 120);
    let rt = r.session.runtime_mut().expect("runtime");
    let topics = rt.dialogue_topics(actor);
    let index = topics.iter().position(|t| t.topic == topic);
    for _ in 0..index.expect("the topic") {
        tap(r, KeyCode::ArrowDown);
    }
    let eye = r.session.camera().position;
    let rt = r.session.runtime().expect("runtime");
    let facing = rt.placement(actor).expect("placed").angle[2];
    let to = eye - at(r);
    let off = to.x.atan2(to.y) - facing;
    assert!(off.sin().atan2(off.cos()).abs() < 0.35, "faces: {off}");
    assert!(at(r).distance(stood) < 8.0, "stands");
    assert!(r.session.menu_open(), "not walked away");
    if click {
        // A click anywhere but on "Exit" chooses the selected topic.
        for pressed in [true, false] {
            let button = PointerButton::Left;
            r.step(&Input {
                pointer: vec![
                    Pointer::Cursor { x: 200.0, y: 200.0 },
                    Pointer::Button { button, pressed },
                ],
                ..Input::default()
            });
        }
    } else {
        tap(r, KeyCode::Enter);
    }
    wait(r, 30);
    tap(r, KeyCode::Enter);
    wait(r, 60);
}

/// An order to nowhere, an item gone before she gets there and a load
/// door each end the favour, and none leaves her waiting.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_order_that_cannot_be_done_is_given_up() {
    let Ok(data) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let data = PathBuf::from(data);
    let cell =
        sky_game::setup::load_cell(&data, None, None, "WhiterunDrunkenHuntsman").expect("the inn");
    let j = hireling(&cell);
    let mut r = start(cell);
    wait(&mut r, 60);
    let rt = r.session.runtime_mut().expect("runtime");
    rt.set_player_teammate(j, true);
    let order = |r: &mut Headless, order, frames| {
        let rt = r.session.runtime_mut().expect("runtime");
        rt.set_doing_favor(j, true);
        assert!(rt.favor().is_some(), "entered");
        rt.order_favor(order);
        wait(r, frames);
        let rt = r.session.runtime().expect("runtime");
        assert!(!rt.is_waiting_for_player(j));
        rt.favor()
    };
    for bad in [[f32::NAN; 3], [1e30; 3], [0.0, 0.0, -1e30]] {
        assert_eq!(order(&mut r, FavorOrder::Go(bad), 5), None, "{bad:?}");
    }
    // A book is fetched like anything else, unless it bars favours.
    let book = GlobalFormId(381418);
    let base = r.session.runtime().and_then(|rt| rt.base_of(book));
    let base = base.expect("a book");
    let bar = |r: &mut Headless, on: bool| {
        let rt = r.session.runtime_mut().expect("runtime");
        let it = ObjRef::new(form_handle(book), "ObjectReference");
        rt.vm_mut()
            .call_method(it, "SetNoFavorAllowed", vec![Value::Bool(on)]);
        wait(r, 10);
    };
    bar(&mut r, true);
    assert_eq!(order(&mut r, FavorOrder::PickUp(book), 600), None);
    let has = |r: &Headless| r.session.runtime().expect("runtime").item_count(j, base);
    assert_eq!(has(&r), 0, "refused");
    bar(&mut r, false);
    assert_eq!(order(&mut r, FavorOrder::PickUp(book), 2600), None);
    assert_eq!(has(&r), 1, "fetched");
    let kettle = GlobalFormId(381404);
    let rt = r.session.runtime_mut().expect("runtime");
    let me = rt.player();
    rt.pick_up(kettle, me);
    assert_eq!(order(&mut r, FavorOrder::PickUp(kettle), 5), None);
    let z = r
        .session
        .runtime()
        .and_then(|rt| rt.position(j))
        .expect("z")[2];
    let far = FavorOrder::Go([-800.0, -1100.0, z]);
    assert!(order(&mut r, far, 5).is_some(), "on its way");
    let inn = r.session.space();
    r.session.use_nearest_door();
    r.until("Whiterun", 120, |s, _| s.space() != inn && s.stands());
    wait(&mut r, 120);
    let rt = r.session.runtime().expect("runtime");
    assert_eq!(rt.favor(), None);
    assert!(!rt.is_waiting_for_player(j));
}
