//! What scripts make with `PlaceAtMe`, on the game's own records, in the
//! Bannered Mare: a treasure map quest's chest (`dunTreasMapScript`), a
//! civil war catapult's blast (`CWCatapultStrikeScript`) and the summoning light of a quest
//! fight (`dlc2_qf_DLC2dunKarstaagQST`). Needs SKYRIM_DATA.

use std::path::PathBuf;

use glam::Vec3;
use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::scripted::Script;
use sky_game::session::{Input, Session, SessionConfig};
use sky_game::sink::RecordingScene;
use sky_loadorder::GlobalFormId;

use crate::common::Headless;

fn start() -> Option<Headless> {
    start_with(None)
}

/// In the Bannered Mare, with the plugins of `plugins`.
fn start_with(plugins: Option<&std::path::Path>) -> Option<Headless> {
    let Ok(data) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return None;
    };
    let data = PathBuf::from(data);
    let cell =
        sky_game::setup::load_cell(&data, plugins, None, "WhiterunBanneredMare").expect("the Mare");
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
    r.until("the start", 180, |s, _| s.runtime().is_some() && s.stands());
    Some(r)
}

fn steps(r: &mut Headless, n: u32) {
    for _ in 0..n {
        r.step(&Input::default());
    }
}

fn made(r: &mut Headless, edid: &str) -> (GlobalFormId, GlobalFormId) {
    let rt = r.session.runtime_mut().expect("runtime");
    let world = rt.world();
    let base = [b"CONT", b"EXPL", b"ACTI"]
        .iter()
        .flat_map(|sig| world.ids_with_signature(**sig))
        .find(|&id| world.edid_of(id).as_deref() == Some(edid))
        .expect("the base");
    let me = rt.player();
    (rt.place_at(base, me, 1).expect("made"), base)
}

fn drive(r: &mut Headless, script: Script, frames: u32) {
    let mut input = sky_game::scripted::ScriptedInput::new(script);
    for _ in 0..frames {
        let i = input.drive(&mut r.session);
        r.step(&i);
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn what_a_script_places_is_seen_used_and_stays() {
    let Some(mut r) = start() else { return };
    steps(&mut r, 60);
    let feet = r.session.camera().position - Vec3::Z * sky_game::adapt::EYE_HEIGHT;

    let (chest, _) = made(&mut r, "dunTreasMapTreasChest");
    let (light, _) = made(&mut r, "SummonTargetFXActivator");
    let (blast, _) = made(&mut r, "CWCatapultExp");
    let effects = r.scene.effects.len();
    steps(&mut r, 3);
    assert!(r.scene.keyed.contains(&chest.0), "the chest is shown");
    assert!(r.scene.keyed.contains(&light.0), "the light is shown");
    assert!(!r.scene.keyed.contains(&blast.0), "a blast is no object");
    assert!(r.scene.effects.len() > effects, "the blast is drawn");
    let rt = r.session.runtime().expect("runtime");
    let at = Vec3::from(rt.placement(chest).expect("placed").position);
    assert!(at.distance(feet) < 2.0, "at his feet: {at} {feet}");

    // Opened: the chest has its record's contents.
    let rt = r.session.runtime_mut().expect("runtime");
    let me = rt.player();
    rt.activate(chest, Some(me));
    rt.fill_inventory(chest);
    let holds = rt.inventory(chest).items.len();
    assert!(holds > 0, "a treasure chest holds something");

    // Out and in, then a save and a load: one of each.
    let door = |r: &mut Headless| {
        let from = r.session.space();
        let script = Script {
            door_at: Some(r.session.frame()),
            ..Script::default()
        };
        drive(r, script, 2);
        r.until("the far side of the door", 180, |s, _| {
            s.space() != from && s.stands()
        });
        steps(r, 120);
    };
    door(&mut r);
    assert!(!r.scene.keyed.contains(&chest.0), "not in the street");
    door(&mut r);
    assert!(r.scene.keyed.contains(&chest.0), "shown again");
    // Moved by a script: it shows where it was taken to.
    door(&mut r);
    let outside = r.session.camera().position - Vec3::Z * sky_game::adapt::EYE_HEIGHT;
    let rt = r.session.runtime_mut().expect("runtime");
    let me = sky_papyrus::ObjRef::new(sky_runtime::form_handle(me), "ObjectReference");
    let this = sky_papyrus::ObjRef::new(sky_runtime::form_handle(chest), "ObjectReference");
    let to = vec![sky_papyrus::Value::Object(me)];
    rt.vm_mut().call_method(this, "MoveTo", to);
    steps(&mut r, 10);
    assert!(r.scene.keyed.contains(&chest.0), "shown in the street");
    let rt = r.session.runtime().expect("runtime");
    let at = Vec3::from(rt.placement(chest).expect("placed").position);
    assert!(at.distance(outside) < 100.0, "{at} {outside}");
    door(&mut r);
    assert!(!r.scene.keyed.contains(&chest.0), "gone from the Mare");
    door(&mut r);
    assert!(r.scene.keyed.contains(&chest.0), "still in the street");

    let quick = r.save_path();
    let save = Script {
        quicksave_at: Some(r.session.frame()),
        ..Script::default()
    };
    drive(&mut r, save, 2);
    r.until("the quicksave", 60, |_, _| quick.exists());
    // A mark the load must undo.
    let gone = made(&mut r, "dunTreasMapTreasChest").0;
    steps(&mut r, 3);
    let load = Script {
        quickload_at: Some(r.session.frame()),
        ..Script::default()
    };
    drive(&mut r, load, 2);
    r.until("the load", 180, |s, _| {
        s.stands() && s.runtime().is_some_and(|rt| rt.base_of(gone).is_none())
    });
    steps(&mut r, 120);
    assert!(r.scene.keyed.contains(&chest.0), "the chest after the load");
    // The light's own script has run on it and put it out.
    let rt = r.session.runtime().expect("runtime");
    assert!(rt.is_disabled(light), "put out by its script");
    assert!(!r.scene.keyed.contains(&light.0), "and gone from sight");
    let rt = r.session.runtime().expect("runtime");
    assert_eq!(rt.inventory(chest).items.len(), holds);
    assert_eq!(rt.base_of(blast), None, "a blast is not saved");
    assert!(!r.scene.keyed.contains(&gone.0), "made after the save");
}

/// What the disintegrate scripts do to a body (`magicAttachAshPileOnDeath`),
/// on an actor of the Mare: see-through, then the default ash pile in its
/// place, searched as the body.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_body_turned_to_ash_leaves_a_pile_that_is_searched() {
    use sky_papyrus::{ObjRef, Value};
    let Some(mut r) = start() else { return };
    steps(&mut r, 60);
    let rt = r.session.runtime().expect("runtime");
    let world = rt.world();
    let named = |edid: &str| {
        world
            .ids_with_signature(*b"ACHR")
            .into_iter()
            .find(|&a| rt.base_of(a).and_then(|b| world.edid_of(b)).as_deref() == Some(edid))
            .expect("placed")
    };
    let hulda = named("Hulda");
    let key = sky_game::adapt::actor_key(hulda);
    assert!(r.scene.keyed.contains(&hulda.0), "she is there");
    let call = |r: &mut Headless, name: &str, args: Vec<Value>| {
        let rt = r.session.runtime_mut().expect("runtime");
        let this = ObjRef::new(sky_runtime::form_handle(hulda), "Actor");
        rt.vm_mut().call_method(this, name, args);
        steps(r, 3);
    };
    call(&mut r, "SetAlpha", vec![Value::Float(0.5)]);
    assert_eq!(r.scene.alphas, [(key, 0.5)]);
    call(&mut r, "Kill", vec![Value::None]);
    call(&mut r, "AttachAshPile", vec![]);
    call(&mut r, "SetCriticalStage", vec![Value::Int(4)]);
    let rt = r.session.runtime().expect("runtime");
    let pile = rt.bodies()[0].pile.expect("a pile");
    let base = rt.base_of(pile).and_then(|b| rt.world().edid_of(b));
    assert_eq!(base.as_deref(), Some("DefaultAshPile1"));
    assert!(r.scene.keyed.contains(&pile.0), "the pile is shown");
    assert!(!r.scene.keyed.contains(&hulda.0), "and the body is not");
    let rt = r.session.runtime_mut().expect("runtime");
    let (me, body) = (rt.player(), rt.behind_pile(pile));
    assert_eq!(body, hulda);
    let found = rt.activate(body, Some(me)).action;
    assert_eq!(found, sky_runtime::DefaultAction::Container);
}

/// Survival Mode's heat trigger, a sphere its alias script moves from a
/// holding cell to a fire: it is sensed where it stands, also after the
/// player leaves the cell and comes back.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_trigger_box_a_script_moved_is_sensed_where_it_stands() {
    const ESL: &str = "ccqdrsse001-survivalmode.esl";
    let has = std::env::var_os("SKYRIM_DATA").is_some_and(|d| PathBuf::from(d).join(ESL).exists());
    if !has {
        eprintln!("{ESL} absent; skipping");
        return;
    }
    let list = tempfile::NamedTempFile::new().expect("temp file");
    std::fs::write(list.path(), format!("*{ESL}\n")).expect("plugins");
    let Some(mut r) = start_with(Some(list.path())) else {
        return;
    };
    steps(&mut r, 60);
    let rt = r.session.runtime_mut().expect("runtime");
    // `Survival_HeatSourceTriggerRef1`.
    let world = rt.world();
    let plugin = world.load_order().index_of(ESL).expect("loaded");
    let trigger = GlobalFormId::new(plugin.try_into().expect("index"), 0x8C0);
    let me = rt.player();
    let inside = |r: &mut Headless| {
        let rt = r.session.runtime_mut().expect("runtime");
        rt.snapshot().triggers.inside.contains(&(trigger, me))
    };
    assert!(!inside(&mut r));
    let rt = r.session.runtime_mut().expect("runtime");
    let this = sky_papyrus::ObjRef::new(sky_runtime::form_handle(trigger), "ObjectReference");
    let to = sky_papyrus::ObjRef::new(sky_runtime::form_handle(me), "ObjectReference");
    let args = vec![sky_papyrus::Value::Object(to)];
    rt.vm_mut().call_method(this, "MoveTo", args);
    steps(&mut r, 30);
    assert!(inside(&mut r), "not sensed");

    // The cell it was taken to shows it again after the player was gone.
    for leaving in [true, false] {
        let from = r.session.space();
        let script = Script {
            door_at: Some(r.session.frame()),
            ..Script::default()
        };
        drive(&mut r, script, 2);
        r.until("the far side of the door", 180, |s, _| {
            s.space() != from && s.stands()
        });
        steps(&mut r, 60);
        assert_eq!(inside(&mut r), !leaving);
    }

    // Put back in its own cell, which is not loaded, it leaves this one.
    let rt = r.session.runtime_mut().expect("runtime");
    assert!(rt.is_reference_loaded(trigger));
    let this = sky_papyrus::ObjRef::new(sky_runtime::form_handle(trigger), "ObjectReference");
    rt.vm_mut()
        .call_method(this, "MoveToMyEditorLocation", vec![]);
    steps(&mut r, 30);
    assert!(!inside(&mut r));
    let rt = r.session.runtime().expect("runtime");
    assert!(!rt.is_reference_loaded(trigger), "still in the Mare");
}
