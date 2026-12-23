//! What the player drops, on the game's own records: in the Bannered Mare
//! and in Whiterun's street it appears in front of him, falls, rests on the
//! ground and is still there after walking out and in, a save and a load,
//! and is taken again. Needs SKYRIM_DATA.

use std::path::PathBuf;

use glam::Vec3;
use sky_game::audio::fake::FakeAudio;
use sky_game::boot::GameLog;
use sky_game::scripted::{Script, ScriptedInput};
use sky_game::session::{Gifts, Input, Session, SessionConfig};
use sky_game::sink::RecordingScene;
use sky_loadorder::GlobalFormId;

use crate::common::Headless;

/// `IronSword`, `IronDagger` and `IronArrow` in `Skyrim.esm`.
const SWORD: GlobalFormId = GlobalFormId(0x12EB7);
const DAGGER: GlobalFormId = GlobalFormId(0x1397E);
const ARROW: GlobalFormId = GlobalFormId(0x1397D);

fn start() -> Option<Headless> {
    let Ok(data) = std::env::var("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return None;
    };
    let cell = sky_game::setup::load_cell(&PathBuf::from(data), None, None, "WhiterunBanneredMare")
        .expect("the Mare");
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

fn drive(r: &mut Headless, script: Script, frames: u32) {
    let mut input = ScriptedInput::new(script);
    for _ in 0..frames {
        let i = input.drive(&mut r.session);
        r.step(&i);
    }
}

fn count(r: &Headless, form: GlobalFormId) -> u32 {
    let rt = r.session.runtime().expect("runtime");
    rt.item_count(rt.player(), form)
}

fn at(r: &Headless, id: GlobalFormId) -> Vec3 {
    let rt = r.session.runtime().expect("runtime");
    rt.placement(id).expect("placed").position.into()
}

/// Waits until all of `ids` have lain asleep for a second: not only
/// hardly moved between two looks, which a rocking dagger passes and then
/// goes on. A dropped heap takes some seconds (the longest of 48 runs:
/// about ten after the last drop).
fn rest(r: &mut Headless, ids: &[GlobalFormId]) {
    let mut still = 0;
    for _ in 0..30 * 60 {
        r.step(&Input::default());
        still = if ids.iter().all(|&id| r.session.lies_still(id)) {
            still + 1
        } else {
            0
        };
        if still == 60 {
            return;
        }
    }
    let lies: Vec<Vec3> = ids.iter().map(|&id| at(r, id)).collect();
    panic!("never rests: {lies:?}");
}

/// Through the nearest load door, until the player stands on the far side.
fn door(r: &mut Headless) {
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
}

fn feet(r: &Headless) -> Vec3 {
    r.session.camera().position - Vec3::Z * sky_game::adapt::EYE_HEIGHT
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn what_is_dropped_falls_rests_and_stays() {
    let Some(mut r) = start() else { return };
    let gifts = Gifts {
        give: vec![
            ("IronSword".into(), 1),
            ("IronDagger".into(), 10),
            ("IronArrow".into(), 20),
        ],
        ..Gifts::default()
    };
    r.until("the gifts", 60, |s, _| s.give(&gifts));
    steps(&mut r, 120);

    // As the inventory menu's drop key does (menus need a window).
    let first = r.session.drop_item(SWORD, 1).expect("the sword");
    assert_eq!(count(&r, SWORD), 0);
    steps(&mut r, 2);
    let ahead = feet(&r);
    rest(&mut r, &[first]);
    let resting = at(&r, first);
    eprintln!("menu drop {first:?}: rests at {resting}, feet {ahead}");
    assert!(resting.truncate().distance(ahead.truncate()) > 10.0);
    assert!(
        (resting.z - ahead.z).abs() < 30.0,
        "on the floor: {resting}"
    );

    // Ten in one spot and a stack: they neither fly apart nor sink.
    let mut ids = vec![first];
    for _ in 0..10 {
        ids.push(r.session.drop_item(DAGGER, 1).expect("dagger"));
        steps(&mut r, 20);
    }
    ids.push(r.session.drop_item(ARROW, 20).expect("arrows"));
    let mine = feet(&r);
    rest(&mut r, &ids);
    // A script's `PlaceAtMe` of an item appears too.
    let rt = r.session.runtime_mut().expect("runtime");
    let me = rt.player();
    let made = rt.place_at(DAGGER, me, 1).expect("made");
    steps(&mut r, 2);
    assert!(r.scene.keyed.contains(&made.0), "made at play");
    // The thing just made may have nudged the heap.
    rest(&mut r, &ids);
    let rested: Vec<Vec3> = ids.iter().map(|&id| at(&r, id)).collect();
    for (id, p) in ids.iter().zip(&rested) {
        eprintln!("{id:?} rests at {p}");
        assert!(p.distance(mine) < 200.0, "flew: {p}");
        assert!(p.z > mine.z - 30.0, "sank: {p}");
    }

    // Out and in again.
    door(&mut r);
    door(&mut r);
    for (&id, &p) in ids.iter().zip(&rested) {
        assert!(r.scene.keyed.contains(&id.0), "{id:?} shown again");
        let now = at(&r, id);
        assert!(
            now.distance(p) < 8.0,
            "where it came to rest: {p} now {now}"
        );
    }
    // The street: dropped, left, found again, saved and loaded.
    door(&mut r);
    let outside = feet(&r);
    let taken = ids.remove(0);
    for &id in &ids {
        assert!(!r.scene.keyed.contains(&id.0), "not in the street");
    }
    let rt = r.session.runtime_mut().expect("runtime");
    let me = rt.player();
    rt.pick_up(taken, me);
    let street = r.session.drop_item(SWORD, 1).expect("the sword again");
    rest(&mut r, &[street]);
    let lies = at(&r, street);
    eprintln!("street: {street:?} rests at {lies}, feet {outside}");
    assert!(
        lies.truncate().distance(outside.truncate()) < 600.0 && lies.z > outside.z - 300.0,
        "{lies}"
    );
    door(&mut r);
    assert!(!r.scene.keyed.contains(&street.0));
    door(&mut r);
    assert!(r.scene.keyed.contains(&street.0), "shown again outside");

    // A save and a load keep them; taken after it, they are gone.
    let (swords, daggers) = (count(&r, SWORD), count(&r, DAGGER));
    let now = r.session.frame();
    let quick = r.save_path();
    let save = Script {
        quicksave_at: Some(now),
        ..Script::default()
    };
    drive(&mut r, save, 2);
    r.until("the quicksave", 60, |_, _| quick.exists());
    let rt = r.session.runtime_mut().expect("runtime");
    let me = rt.player();
    rt.pick_up(street, me);
    steps(&mut r, 10);
    assert_eq!(count(&r, SWORD), swords + 1);
    assert!(!r.scene.keyed.contains(&street.0), "taken");
    let load = Script {
        quickload_at: Some(r.session.frame()),
        ..Script::default()
    };
    drive(&mut r, load, 2);
    r.until("the load", 120, |s, _| {
        s.stands() && s.runtime().is_some_and(|rt| !rt.is_held(street))
    });
    steps(&mut r, 120);
    assert_eq!((count(&r, SWORD), count(&r, DAGGER)), (swords, daggers));
    assert!(r.scene.keyed.contains(&street.0), "back in the street");
    assert!(at(&r, street).distance(lies) < 2.0);

    // Ten picked up: the counts are right, and nothing is left lying.
    door(&mut r);
    let rt = r.session.runtime_mut().expect("runtime");
    let me = rt.player();
    for &id in &ids {
        assert!(rt.pick_up(id, me).is_some(), "{id:?}");
    }
    steps(&mut r, 30);
    assert_eq!(count(&r, DAGGER), 10);
    assert_eq!(count(&r, ARROW), 20);
    let rt = r.session.runtime().expect("runtime");
    let left = rt.loose_items();
    assert!(ids.iter().all(|&id| left.iter().all(|l| l.id != id)));
    assert!(
        left.iter().any(|l| l.id == street),
        "the sword in the street"
    );
}
