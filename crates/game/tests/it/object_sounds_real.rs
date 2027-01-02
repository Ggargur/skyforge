//! Doors, containers and the loops of placed objects heard, over the game's data: what is asked of the
//! mixer.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it object_sounds_real:: -- --ignored --nocapture
//! ```

use std::sync::Arc;

use glam::Vec3;
use sky_papyrus::ObjRef;
use sky_ui::{UiAssets, UiLayer, UiOptions};
use sky_vfs::Vfs;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{Place, start};

/// An upstairs door of the Bannered Mare (`WRDoor02`: no sound of its
/// record, its model names one).
const DOOR: &str = "000C8FB9";
/// A barrel there (`BarrelFood01`: the record's `SNAM` and `QNAM`).
const BARREL: &str = "00060351";
/// A small chest there (`PersonalChestSmall`: nothing in its
/// record, its model names the sounds).
const CHEST: &str = "000CA028";

/// The files asked of the mixer since `from` that have `part` in their
/// path, each with its place.
fn played(r: &Headless, from: usize, part: &str) -> Vec<(String, Option<[f32; 3]>)> {
    let out = &r.session.audio().expect("audio").out;
    (out.played.iter().skip(from))
        .filter(|(_, path)| path.to_ascii_lowercase().contains(part))
        .map(|(id, path)| {
            let at = out.playing.get(id).and_then(|p| p.1.position);
            (path.clone(), at)
        })
        .collect()
}

fn asked(r: &Headless) -> usize {
    r.session.audio().expect("audio").out.played.len()
}

/// Waits for one file with `part` in its path, then a while more for a
/// second that must not come.
fn once(r: &mut Headless, from: usize, part: &str) -> Option<[f32; 3]> {
    r.until(part, 60, |s, _| {
        let out = &s.audio().expect("audio").out;
        (out.played.iter().skip(from)).any(|p| p.1.to_ascii_lowercase().contains(part))
    });
    let first = played(r, from, part);
    r.wait(60);
    let all = played(r, from, part);
    assert_eq!(all.len(), 1, "{part}: {all:?}");
    first[0].1
}

fn place(r: &mut Headless, reference: &str) -> Vec3 {
    let axis = |r: &mut Headless, a: &str| -> f32 {
        let reply = r.console(&format!("{reference}.getpos {a}"));
        let last = reply.split_whitespace().last().expect("a number");
        last.parse().unwrap_or_else(|_| panic!("{reply}"))
    };
    Vec3::new(axis(r, "x"), axis(r, "y"), axis(r, "z"))
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_door_is_heard_at_its_place_as_it_opens_and_shuts_and_not_after_a_load() {
    let Some(mut r) = start(Place::Cell("WhiterunBanneredMare"), |_| {}) else {
        return;
    };
    r.wait(120);
    let at = place(&mut r, DOOR);
    let from = asked(&r);
    r.console(&format!("{DOOR}.activate"));
    let heard = once(&mut r, from, "fx/drs");
    let heard = Vec3::from(heard.expect("placed"));
    assert!(heard.distance(at) < 1.0, "{heard} for {at}");
    let from = asked(&r);
    r.console(&format!("{DOOR}.activate"));
    once(&mut r, from, "fx/drs");
    // Left open in the save: nothing swings for the load.
    r.console(&format!("{DOOR}.activate"));
    r.wait(120);
    r.quicksave();
    let from = asked(&r);
    r.quickload();
    r.wait(180);
    let again = played(&r, from, "fx/drs");
    assert!(again.is_empty(), "{again:?}");
    // Nor for a load that shuts it: the save had it closed. A script's
    // `SetOpen` is heard as the key is.
    let call = |r: &mut Headless, open: bool| {
        let id = sky_loadorder::GlobalFormId(0x000C_8FB9);
        let door = ObjRef::new(sky_runtime::form_handle(id), "ObjectReference");
        let rt = r.session.runtime_mut().expect("runtime");
        rt.vm_mut()
            .call_method(door, "SetOpen", vec![sky_papyrus::Value::Bool(open)]);
        r.wait(30);
    };
    call(&mut r, false);
    r.quicksave();
    let from = asked(&r);
    call(&mut r, true);
    once(&mut r, from, "fx/drs");
    let from = asked(&r);
    r.quickload();
    r.wait(180);
    let again = played(&r, from, "fx/drs");
    assert!(again.is_empty(), "{again:?}");
    // The load door out, which does not swing: its record's open sound.
    let from = asked(&r);
    r.console("00016072.activate");
    once(&mut r, from, "fx/drs");
}

/// Menus not loaded yet bring the loading screen, as in `loading_screen`.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_door_that_swings_under_the_loading_screen_is_not_heard_after_it() {
    let Some(mut r) = start(Place::Cell("WhiterunBanneredMare"), |_| {}) else {
        return;
    };
    r.wait(120);
    let vfs = Arc::new(Vfs::builder().build().expect("vfs"));
    r.session.set_ui(UiLayer::stepped(
        UiAssets::from_vfs(vfs),
        None,
        (1280, 720),
        UiOptions::default(),
    ));
    r.until("the screen", 60, |s, _| s.loading_screen_up());
    let from = asked(&r);
    let id = sky_loadorder::GlobalFormId(0x000C_8FB9);
    let rt = r.session.runtime_mut().expect("runtime");
    rt.activate(id, None);
    r.wait(30);
    assert!(r.session.loading_screen_up(), "it would prove nothing");
    while !r.session.ui_mut().expect("ui").load_next() {}
    r.until("the world", 60, |s, _| !s.loading_screen_up());
    r.wait(60);
    let late = played(&r, from, "fx/drs");
    assert!(late.is_empty(), "{late:?}");
    // It did swing: the next is its closing, heard.
    let from = asked(&r);
    r.console(&format!("{DOOR}.activate"));
    once(&mut r, from, "close");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_container_is_heard_as_its_menu_opens_and_closes() {
    for chest in [BARREL, CHEST] {
        let Some(mut r) = start(Place::Cell("WhiterunBanneredMare"), |c| c.ui.on = true) else {
            return;
        };
        r.wait(120);
        // Out of earshot nothing is heard: the chest is a floor up.
        r.console(&format!("player.moveto {chest}"));
        r.wait(60);
        let from = asked(&r);
        r.console(&format!("{chest}.activate"));
        r.until("the menu", 60, |s, _| {
            s.ui_mut().is_some_and(|u| u.open_item_menu().is_some())
        });
        r.wait(60);
        let open = played(&r, from, "fx/drs");
        assert_eq!(open.len(), 1, "{chest}: {open:?}");
        let from = asked(&r);
        r.tap(KeyCode::Tab);
        r.wait(120);
        let close = played(&r, from, "fx/drs");
        println!("{chest}: {open:?} {close:?}");
        assert_eq!(close.len(), 1, "{chest}: {close:?}");
        assert_ne!(open[0].0, close[0].0);
    }
}

/// A fireplace of the Bannered Mare (`FireplaceWood01Burning`, an `MSTT`).
const FIRE: u64 = 0x0006_02CB;

/// How many voices play a file with `part` in its path at `at`.
fn loops_at(r: &Headless, at: Vec3) -> usize {
    let out = &r.session.audio().expect("audio").out;
    (out.playing.values())
        .filter(|(_, p)| {
            p.position
                .map(Vec3::from)
                .is_some_and(|x| x.distance(at) < 1.0)
        })
        .count()
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_fire_is_heard_once_until_disabled_and_not_twice_after_a_load() {
    let Some(mut r) = start(Place::Cell("WhiterunBanneredMare"), |_| {}) else {
        return;
    };
    r.wait(120);
    let at = place(&mut r, "000602CB");
    assert_eq!(loops_at(&r, at), 1);
    let call = |r: &mut Headless, method: &str| {
        let id = sky_loadorder::GlobalFormId(FIRE);
        let fire = ObjRef::new(sky_runtime::form_handle(id), "ObjectReference");
        let rt = r.session.runtime_mut().expect("runtime");
        rt.vm_mut().call_method(fire, method, vec![]);
        r.wait(30);
    };
    call(&mut r, "Disable");
    assert_eq!(loops_at(&r, at), 0, "disabled");
    r.quicksave();
    call(&mut r, "Enable");
    assert_eq!(loops_at(&r, at), 1);
    r.quickload();
    r.wait(60);
    assert_eq!(loops_at(&r, at), 0, "the save has it off");
    call(&mut r, "Enable");
    r.quicksave();
    r.quickload();
    r.wait(60);
    assert_eq!(loops_at(&r, at), 1, "twice after a load");
}

/// How many placed loops play at once where many are.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn loops_within_earshot_are_counted() {
    let places = [
        Place::Cell("WhiterunBanneredMare"),
        Place::Spot("WhiterunWorld", Vec3::new(25669.7, -7632.93, -3237.44)),
        Place::Cell("BleakFallsBarrow01"),
    ];
    for (n, place) in places.into_iter().enumerate() {
        let Some(mut r) = start(place, |_| {}) else {
            return;
        };
        r.wait(600);
        let audio = r.session.audio().expect("audio");
        let (markers, voices) = (audio.ambience.markers_playing(), audio.out.playing.len());
        println!("place {n}: {markers} placed loops, {voices} voices");
        assert!(
            markers >= 1 && markers <= voices && voices < 128,
            "{markers}"
        );
    }
}
