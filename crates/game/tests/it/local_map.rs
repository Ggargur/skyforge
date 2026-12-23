//! The local map in a session, on the game's data.

use glam::Vec3;
use sky_game::audio::fake::FakeAudio;
use sky_game::keys::KeyAction;
use sky_game::session::{Input, Pointer, Session};
use sky_game::setup::load_cell;
use sky_game::sink::RecordingScene;
use sky_ui::Value;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::world_map::{config, data, give_menus, seek_the_jarl, tap, wait, whiterun};

const LIST: &str = "_root.WorldMap.LocalMapMenu.IconDisplay.Markers";
/// The movie's picture, in its own units.
const PICTURE: [f64; 2] = [800.0, 450.0];

fn inside(cell: &str) -> Headless {
    let setup = load_cell(&data(), None, None, cell).expect(cell);
    let saves = tempfile::tempdir().expect("temp dir");
    let mut r = Headless {
        session: Session::<FakeAudio>::interior(setup, config(saves.path())),
        scene: RecordingScene::default(),
        dir: saves,
    };
    give_menus(&mut r);
    r.until("the floor", 120, |s, _| s.stands());
    r
}

fn doors(r: &mut Headless) -> Vec<(String, Vec3)> {
    r.until("the local map", 120, |s, _| !s.local_map_doors().is_empty());
    wait(r, 3);
    r.session.local_map_doors()
}

fn wheel(r: &mut Headless, notches: f32) {
    r.step(&Input {
        pointer: vec![Pointer::Wheel { notches }],
        ..Input::default()
    });
}

/// Each door's clip in the movie is where the picture's camera draws the
/// door.
fn doors_land_on_their_places(r: &mut Headless) -> Vec<String> {
    let all = doors(r);
    // Out, so that the doors are on the picture.
    wheel(r, -10.0);
    wait(r, 3);
    let shot = r.step(&Input::default()).local_map.expect("a picture");
    let [left, top, right, bottom] = shot.rect;
    let aspect = ((right - left) * 1280.0) / ((bottom - top) * 720.0);
    let mut names = Vec::new();
    for (i, (name, at)) in all.iter().enumerate() {
        let clip = shot.camera.view_projection(aspect) * at.extend(1.0);
        let drawn = [
            f64::from((clip.x / clip.w + 1.0) / 2.0),
            f64::from((1.0 - clip.y / clip.w) / 2.0),
        ];
        let ui = r.session.ui_mut().expect("ui");
        let menu = ui.map().expect("map").menu_mut();
        let mut of = |axis: &str| match menu.get(&format!("{LIST}.{i}.{axis}")) {
            Value::Number(n) => n,
            v => panic!("{name}: {axis} is {v:?}"),
        };
        if !drawn.iter().all(|v| (0.0..=1.0).contains(v)) {
            continue;
        }
        let clip = [of("_x") / PICTURE[0], of("_y") / PICTURE[1]];
        for k in 0..2 {
            assert!(
                (clip[k] - drawn[k]).abs() < 0.01,
                "{name}: {clip:?} {drawn:?}"
            );
        }
        names.push(name.clone());
    }
    names
}

/// Indoors M opens the local map; L goes to the world map and back; it
/// opens again, and a load takes it down.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_bannered_mare_shows_its_doors_on_the_local_map() {
    let mut r = inside("WhiterunBanneredMare");
    for round in 0..2 {
        tap(&mut r, KeyCode::KeyM);
        let names = doors_land_on_their_places(&mut r);
        assert!(names.iter().any(|n| n == "Whiterun"), "{round}: {names:?}");
        tap(&mut r, KeyCode::KeyL);
        r.until("the world map", 60, |s, _| s.local_map_doors().is_empty());
        assert!(r.step(&Input::default()).local_map.is_none());
        tap(&mut r, KeyCode::KeyL);
        doors_land_on_their_places(&mut r);
        tap(&mut r, KeyCode::KeyM);
        wait(&mut r, 5);
        assert!(!r.session.world_paused(), "{round}: closed");
    }
    let act = |r: &mut Headless, action| {
        r.step(&Input {
            actions: vec![action],
            ..Input::default()
        });
    };
    act(&mut r, KeyAction::QuickSave);
    let path = r.save_path();
    r.until("the save", 30, |_, _| path.exists());
    tap(&mut r, KeyCode::KeyM);
    doors(&mut r);
    act(&mut r, KeyAction::QuickLoad);
    r.until("the load", 60, |s, _| {
        s.local_map_doors().is_empty() && !s.world_paused()
    });
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn bleak_falls_barrow_shows_its_way_out_on_the_local_map() {
    let mut r = inside("BleakFallsBarrow01");
    tap(&mut r, KeyCode::KeyM);
    let names = doors_land_on_their_places(&mut r);
    assert!(!names.is_empty());
}

/// Outdoors M opens the world map, and L the local one.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn whiterun_shows_its_doors_on_the_local_map() {
    let mut r = whiterun();
    tap(&mut r, KeyCode::KeyM);
    wait(&mut r, 10);
    assert!(
        r.step(&Input::default()).local_map.is_none(),
        "the world first"
    );
    tap(&mut r, KeyCode::KeyL);
    let names = doors_land_on_their_places(&mut r);
    assert!(names.iter().any(|n| n == "The Bannered Mare"), "{names:?}");

    // Keys pan the picture, E comes back, and the wheel redraws it.
    let shot = |r: &mut Headless| r.step(&Input::default()).local_map.expect("a picture");
    let opened = shot(&mut r);
    r.step(&Input::press(KeyCode::KeyW));
    wait(&mut r, 20);
    r.step(&Input::release(KeyCode::KeyW));
    let panned = shot(&mut r);
    assert!(panned.camera.position.y > opened.camera.position.y + 100.0);
    assert_eq!(shot(&mut r), panned, "drawn once");
    tap(&mut r, KeyCode::KeyE);
    let back = shot(&mut r);
    assert!((back.camera.position.y - opened.camera.position.y).abs() < 1.0);
    wheel(&mut r, 3.0);
    assert!(shot(&mut r).camera.fov_y < back.camera.fov_y);
}

/// "Show on Map" from a journal over the local map goes to the world map,
/// which has the target; L comes back to the local one.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn show_on_map_leaves_the_local_map() {
    let mut r = inside("WhiterunBanneredMare");
    seek_the_jarl(&mut r, true);
    tap(&mut r, KeyCode::KeyM);
    doors(&mut r);
    tap(&mut r, KeyCode::KeyJ);
    wait(&mut r, 30);
    tap(&mut r, KeyCode::KeyM);
    r.until("the target on the world map", 120, |s, _| {
        !s.map_quest_markers().is_empty() && s.local_map_doors().is_empty()
    });
    assert!(r.step(&Input::default()).local_map.is_none());
    tap(&mut r, KeyCode::KeyL);
    doors(&mut r);
}

/// The window's shape changes under the open map: the picture stays under
/// the movie's doors.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_picture_follows_the_windows_size() {
    let mut r = whiterun();
    tap(&mut r, KeyCode::KeyM);
    wait(&mut r, 10);
    tap(&mut r, KeyCode::KeyL);
    let count = doors(&mut r).len();
    for size in [(1280, 1000), (2000, 720), (1280, 720)] {
        r.session.ui_mut().expect("ui").resize(size.0, size.1);
        wait(&mut r, 3);
        let shot = r.step(&Input::default()).local_map.expect("a picture");
        let [left, top, right, bottom] = shot.rect.map(f64::from);
        let menu = r.session.ui_mut().expect("ui").map().expect("map");
        let menu = menu.menu_mut();
        let mut shown = 0;
        for i in 0..count {
            let clip = format!("{LIST}.{i}");
            if menu.get(&format!("{clip}._visible")) != Value::Bool(true) {
                continue;
            }
            let (Value::Number(x), Value::Number(y)) = (
                menu.get(&format!("{clip}._x")),
                menu.get(&format!("{clip}._y")),
            ) else {
                panic!("{clip} has no place");
            };
            let on_picture = (
                (left + x / PICTURE[0] * (right - left)) * f64::from(size.0),
                (top + y / PICTURE[1] * (bottom - top)) * f64::from(size.1),
            );
            let drawn = menu.clip_center(&clip).expect("its bounds");
            let off = (drawn.0 - on_picture.0).hypot(drawn.1 - on_picture.1);
            assert!(off < 6.0, "{size:?}, {clip}: {drawn:?} on {on_picture:?}");
            shown += 1;
        }
        assert!(shown > 0, "{size:?}: no door on the picture");
    }
}

/// A door past the picture's edge is hidden: the cursor beside the picture
/// does not name it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn only_doors_on_the_picture_are_under_the_cursor() {
    let mut r = whiterun();
    tap(&mut r, KeyCode::KeyM);
    wait(&mut r, 10);
    tap(&mut r, KeyCode::KeyL);
    doors(&mut r);
    wheel(&mut r, 8.0);
    wait(&mut r, 3);
    let shot = r.step(&Input::default()).local_map.expect("a picture");
    let [left, top, right, bottom] = shot.rect;
    let aspect = ((right - left) * 1280.0) / ((bottom - top) * 720.0);
    let on = |share: [f32; 2]| share.iter().all(|v| (0.0..=1.0).contains(v));
    let (mut named, mut hidden) = (0, 0);
    for (name, at) in r.session.local_map_doors() {
        let clip = shot.camera.view_projection(aspect) * at.extend(1.0);
        let share = [(clip.x / clip.w + 1.0) / 2.0, (1.0 - clip.y / clip.w) / 2.0];
        let screen = [
            left + share[0] * (right - left),
            top + share[1] * (bottom - top),
        ];
        // Off the screen, or too near the edge for the test to tell.
        let edge = share
            .iter()
            .any(|v| v.abs() < 0.05 || (v - 1.0).abs() < 0.05);
        if !on(screen) || edge {
            continue;
        }
        r.step(&Input {
            pointer: vec![Pointer::Cursor {
                x: f64::from(screen[0]) * 1280.0,
                y: f64::from(screen[1]) * 720.0,
            }],
            ..Input::default()
        });
        wait(&mut r, 2);
        let menu = r.session.ui_mut().expect("ui").map().expect("map");
        assert_eq!(menu.selected().is_some(), on(share), "{name} at {share:?}");
        *(if on(share) { &mut named } else { &mut hidden }) += 1;
    }
    assert!(named > 0 && hidden > 0, "{named} named, {hidden} hidden");
}
