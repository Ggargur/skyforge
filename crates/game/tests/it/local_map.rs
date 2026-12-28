//! The local map in a session, on the game's data.

use glam::Vec3;
use std::time::{Duration, Instant};

use sky_game::audio::fake::FakeAudio;
use sky_game::keys::KeyAction;
use sky_game::session::{Input, Pointer, PointerButton, Session};
use sky_game::setup::load_cell;
use sky_game::sink::RecordingScene;
use sky_game::travel::SpaceKey;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value as Arg};
use sky_runtime::{PlayerMarker, form_handle};
use sky_ui::Value;
use sky_ui::{PLAYER_SET_FRAME, QUEST_DOOR_ICON, QUEST_ICON};
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::world_map::{config, data, give_menus, seek_the_jarl, tap, wait, whiterun};

const TAMRIEL: GlobalFormId = GlobalFormId(0x3C);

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

/// Until the local map has its picture. Indoors it comes once a thread has
/// read the cell's north, some frames after the map on a busy machine.
pub(crate) fn picture_up(r: &mut Headless) {
    let end = Instant::now() + Duration::from_secs(60);
    while r.step(&Input::default()).local_map.is_none() {
        assert!(Instant::now() < end, "no picture of the local map");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn doors(r: &mut Headless) -> Vec<(String, Vec3)> {
    r.until("the local map", 120, |s, _| !s.local_map_doors().is_empty());
    picture_up(r);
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
    // At another size, to the world map and back, then closed and opened.
    r.session.ui_mut().expect("ui").resize(2000, 720);
    wait(&mut r, 3);
    let rect = |r: &mut Headless| r.step(&Input::default()).local_map.map(|s| s.rect);
    let at_size = rect(&mut r).expect("a picture");
    tap(&mut r, KeyCode::KeyL);
    tap(&mut r, KeyCode::KeyL);
    doors(&mut r);
    assert_eq!(rect(&mut r), Some(at_size));
    tap(&mut r, KeyCode::KeyM);
    wait(&mut r, 5);
    tap(&mut r, KeyCode::KeyM);
    wait(&mut r, 10);
    tap(&mut r, KeyCode::KeyL);
    doors(&mut r);
    assert_eq!(rect(&mut r), Some(at_size));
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

/// A left click at `share` of the screen.
fn click_at(r: &mut Headless, [x, y]: [f32; 2]) {
    let button = |pressed| Pointer::Button {
        button: PointerButton::Left,
        pressed,
    };
    let cursor = Pointer::Cursor {
        x: f64::from(x) * 1280.0,
        y: f64::from(y) * 720.0,
    };
    for p in [cursor, button(true), button(false)] {
        r.step(&Input {
            pointer: vec![p],
            ..Input::default()
        });
        r.step(&Input::default());
    }
    wait(r, 3);
}

fn box_up(r: &mut Headless) -> Option<String> {
    let ui = r.session.ui_mut()?;
    let open = ui.message_open();
    let text = ui.message_box()?.current()?.text.clone();
    open.then_some(text)
}

fn mark(r: &mut Headless, space: GlobalFormId, at: Vec3) {
    let marker = PlayerMarker {
        space,
        position: at.to_array(),
    };
    let rt = r.session.runtime_mut().expect("runtime");
    rt.set_player_marker(Some(marker));
}

fn marker_of(r: &Headless) -> Option<[f32; 3]> {
    Some(r.session.runtime()?.player_marker()?.position)
}

/// A click beside every marker and P: the player's marker stays as it was.
fn nothing_places_a_marker_here(r: &mut Headless) {
    let before = marker_of(r);
    let shot = r.step(&Input::default()).local_map.expect("a picture");
    let [left, top, ..] = shot.rect;
    click_at(r, [left + 0.01, top + 0.01]);
    tap(r, KeyCode::KeyP);
    wait(r, 30);
    assert_eq!(box_up(r), None);
    assert_eq!(marker_of(r), before);
    assert!(r.step(&Input::default()).local_map.is_some());
}

/// Indoors a target in the cell is marked at its place, the player's
/// marker outside at the door on the way, and both again at the next
/// opening.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn bleak_falls_barrow_marks_a_target_and_the_players_marker() {
    let mut r = inside("BleakFallsBarrow01");
    mark(&mut r, TAMRIEL, Vec3::new(0.0, 0.0, 0.0));
    seek_the_jarl(&mut r, true);
    // The Jarl comes to the player.
    let rt = r.session.runtime_mut().expect("runtime");
    let jarl = rt.objective_targets(GlobalFormId(0x4E50D), 30)[0].reference;
    let object = |id| Arg::Object(ObjRef::new(form_handle(id), "ObjectReference"));
    let player = object(rt.player());
    let args = vec![player, Arg::Float(100.0), Arg::Float(0.0), Arg::Float(0.0)];
    let jarl_ref = ObjRef::new(form_handle(jarl), "ObjectReference");
    rt.vm_mut().call_method(jarl_ref, "MoveTo", args);
    r.until("the Jarl here", 120, |s, _| {
        let here = s.space();
        s.runtime()
            .and_then(|rt| rt.parent_cell(jarl))
            .is_some_and(|c| here == SpaceKey::Interior(c))
    });
    for round in 0..2 {
        tap(&mut r, KeyCode::KeyM);
        doors(&mut r);
        wheel(&mut r, -10.0);
        r.until("the target", 120, |s, _| {
            s.map_quest_markers().iter().any(|m| m.2.is_some())
                && s.map_player_marker_on_screen().is_some()
        });
        let targets = r.session.map_quest_markers();
        assert_eq!(targets.len(), 1, "{round}");
        assert_eq!(targets[0].1, QUEST_ICON, "{round}");
        // The clip in the movie has the quest's name.
        let count = r.session.local_map_doors().len();
        let ui = r.session.ui_mut().expect("ui");
        let menu = ui.map().expect("map").menu_mut();
        let name = menu.get(&format!("{LIST}.{count}.textField.text"));
        assert_eq!(name, Value::String("Before the Storm".into()), "{round}");
        nothing_places_a_marker_here(&mut r);
        tap(&mut r, KeyCode::KeyM);
        wait(&mut r, 5);
        assert!(r.session.map_quest_markers().is_empty());
    }
    assert!(
        r.session
            .hud_compass()
            .iter()
            .any(|m| m.frame == PLAYER_SET_FRAME)
    );
}

/// Out of doors the map markers of the loaded cells are on it and ask for
/// fast travel; a target indoors is marked at its door.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn whiterun_marks_places_a_target_and_the_players_marker() {
    let mut r = whiterun();
    let SpaceKey::Exterior(city) = r.session.space() else {
        panic!("outdoors");
    };
    let world = r.session.world().clone();
    let markers = world.map_markers(city);
    let rt = r.session.runtime_mut().expect("runtime");
    for m in markers.all() {
        rt.discover_map_marker(m.id, m.flags);
    }
    let at = r.session.camera().position + Vec3::new(600.0, 600.0, 0.0);
    mark(&mut r, city, at);
    seek_the_jarl(&mut r, true);
    tap(&mut r, KeyCode::KeyM);
    wait(&mut r, 10);
    tap(&mut r, KeyCode::KeyL);
    doors(&mut r);
    // Out, so that the Dragonsreach door is on the picture.
    wheel(&mut r, -10.0);
    r.until("the target's door", 120, |s, _| {
        s.map_quest_markers().iter().any(|m| m.2.is_some())
    });
    assert_eq!(r.session.map_quest_markers()[0].1, QUEST_DOOR_ICON);
    assert!(r.session.map_player_marker_on_screen().is_some());
    let shown: Vec<_> = markers
        .all()
        .iter()
        .filter_map(|m| r.session.map_marker_on_screen(m.id))
        .collect();
    assert!(!shown.is_empty() && shown.len() < markers.all().len());
    nothing_places_a_marker_here(&mut r);
    click_at(&mut r, shown[0]);
    let question = box_up(&mut r).expect("asked");
    assert!(question.starts_with("Fast travel to "), "{question}");
    tap(&mut r, KeyCode::Escape);
    wait(&mut r, 5);
    assert_eq!(box_up(&mut r), None);
    assert!(r.step(&Input::default()).local_map.is_some());
}

/// With no door out, a movie taking over from one that misbehaves shows
/// the local map again, not the world.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn another_movie_with_no_way_out_keeps_the_local_map() {
    let mut r = inside("WhiterunJorrvaskrBasement");
    tap(&mut r, KeyCode::KeyM);
    doors(&mut r);
    tap(&mut r, KeyCode::KeyL);
    wait(&mut r, 3);
    assert!(!r.session.local_map_doors().is_empty(), "no way out");
    // As a movie that took over: the world's list is up.
    let ui = r.session.ui_mut().expect("ui");
    ui.map().expect("map").show_local(false);
    wait(&mut r, 3);
    picture_up(&mut r);
}

/// A click on the player's marker places nothing, one on a marker not
/// found only says why, and what the journal tracks is marked as it
/// closes.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_local_map_refuses_and_is_read_again_after_the_journal() {
    let mut r = whiterun();
    let SpaceKey::Exterior(city) = r.session.space() else {
        panic!("outdoors");
    };
    let at = r.session.camera().position + Vec3::new(600.0, 600.0, 0.0);
    mark(&mut r, city, at);
    // `AddToMap(false)`: seen on the map, not to be travelled to.
    let world = r.session.world().clone();
    let markers = world.map_markers(city);
    let rt = r.session.runtime_mut().expect("runtime");
    for m in markers.all() {
        let marker = ObjRef::new(form_handle(m.id), "ObjectReference");
        rt.vm_mut()
            .call_method(marker, "AddToMap", vec![Arg::Bool(false)]);
    }
    seek_the_jarl(&mut r, false);
    tap(&mut r, KeyCode::KeyM);
    wait(&mut r, 10);
    tap(&mut r, KeyCode::KeyL);
    doors(&mut r);
    wheel(&mut r, -10.0);
    r.until("the player's marker", 120, |s, _| {
        s.map_player_marker_on_screen().is_some()
    });
    let own = r.session.map_player_marker_on_screen().expect("shown");
    click_at(&mut r, own);
    wait(&mut r, 30);
    assert_eq!(box_up(&mut r), None);
    assert_eq!(marker_of(&r), Some(at.to_array()));

    let marker = markers
        .all()
        .iter()
        .find_map(|m| r.session.map_marker_on_screen(m.id))
        .expect("a marker on the picture");
    click_at(&mut r, marker);
    let said = box_up(&mut r).expect("told");
    assert!(!said.contains("Place marker?"), "{said}");
    tap(&mut r, KeyCode::Enter);
    wait(&mut r, 20);
    assert_eq!(marker_of(&r), Some(at.to_array()));

    assert!(r.session.map_quest_markers().is_empty(), "not tracked");
    tap(&mut r, KeyCode::KeyJ);
    wait(&mut r, 30);
    let rt = r.session.runtime_mut().expect("runtime");
    assert!(rt.set_quest_active(GlobalFormId(0x4E50D), true));
    tap(&mut r, KeyCode::KeyJ);
    r.until("the target", 120, |s, _| {
        s.map_quest_markers().iter().any(|m| m.2.is_some())
    });
    assert!(!r.session.local_map_doors().is_empty(), "still local");
    assert!(r.session.map_player_marker_on_screen().is_some());
}

/// With no door out, "Show on Map" stays on the local map and centres on
/// the way to the target, its quest not tracked.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn show_on_map_with_no_way_out_centres_the_local_map() {
    let mut r = inside("WhiterunJorrvaskrBasement");
    seek_the_jarl(&mut r, false);
    tap(&mut r, KeyCode::KeyM);
    doors(&mut r);
    assert!(r.session.map_quest_markers().is_empty(), "not tracked");
    tap(&mut r, KeyCode::KeyJ);
    wait(&mut r, 30);
    tap(&mut r, KeyCode::KeyM);
    r.until("the target", 120, |s, _| {
        s.map_quest_markers().iter().any(|m| m.2.is_some())
    });
    wait(&mut r, 3);
    let at = r.session.map_quest_markers()[0].2.expect("shown");
    let shot = r.step(&Input::default()).local_map.expect("a picture");
    let [left, top, right, bottom] = shot.rect;
    let middle = [(left + right) / 2.0, (top + bottom) / 2.0];
    let off = (at[0] - middle[0]).hypot(at[1] - middle[1]);
    assert!(off < 0.01, "{at:?} is not {middle:?}");
}
