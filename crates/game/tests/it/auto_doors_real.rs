//! The load doors walked through, on the game data: into Helgen's keep and
//! out of its cave, the back exit of Bleak Falls Barrow, a mine. Never runs
//! in CI:
//!
//! ```text
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it auto_doors_real:: -- --ignored --nocapture
//! ```

use std::path::{Path, PathBuf};

use glam::{Mat4, Vec3};
use sky_game::adapt::EYE_HEIGHT;
use sky_game::audio::fake::FakeAudio;
use sky_game::auto_doors::{AREA_RADIUS, AutoDoors};
use sky_game::boot::GameLog;
use sky_game::exterior::open_worldspace;
use sky_game::keys::KeyAction;
use sky_game::session::new_game::OPENING_QUEST;
use sky_game::session::{Input, Session, SessionConfig};
use sky_game::setup::load_cell;
use sky_game::sink::RecordingScene;
use sky_game::travel::SpaceKey;
use sky_loadorder::GlobalFormId;
use sky_papyrus::{ObjRef, Value};
use sky_records::{RecordView, Refr};
use sky_runtime::player_controls::ACTIVATE;
use sky_runtime::{Teleport, form_handle};
use sky_world::{CellSpace, DOOR_AUTOMATIC, World, door_flags};
use winit::keyboard::KeyCode;

use crate::common::Headless;

const KEEP_IN_A: u32 = 0x0002_5FAE;
const KEEP_IN_B: u32 = 0x0002_5FB2;
const CAVE_OUT: u32 = 0x0009_1608;
const BARROW_OUT: u32 = 0x0003_1898;
/// Embershard Mine's way in.
const MINE_IN: u32 = 0x000B_6F29;

fn data_dir() -> Option<PathBuf> {
    let d = std::env::var_os("SKYRIM_DATA").map(PathBuf::from);
    if d.is_none() {
        eprintln!("SKYRIM_DATA not set; skipping");
    }
    d
}

/// Where the record of `door` puts it, and its `XTEL`: the linked door and
/// where going through it lets out.
fn record(world: &World<'_>, door: GlobalFormId) -> (Vec3, GlobalFormId, Vec3) {
    world
        .with_record(door, |info, body| {
            let p = Refr::decode(body, false).expect("REFR").0;
            let t = p.teleport.expect("a load door");
            let other = world
                .load_order()
                .resolve(info.plugin, t.destination.raw())
                .expect("its partner");
            let at = Vec3::from(p.placement.expect("placed").position);
            (at, other, Vec3::from(t.position))
        })
        .expect("record")
        .expect("decodes")
}

/// A new game, the player standing before Helgen's keep.
fn new_game(data: &Path) -> Headless {
    let start = Vec3::new(15793.0, -78026.0, 8226.0);
    let grid = sky_world::grid_of(start.x, start.y);
    let setup = open_worldspace(data, None, None, "Tamriel", grid).expect("Tamriel");
    let dir = tempfile::tempdir().expect("temp dir");
    let mut config = SessionConfig::<FakeAudio>::default();
    config.saves.dir = dir.path().to_path_buf();
    config.saves.autosave = false;
    config.scripts = Some(GameLog::new(None).expect("log"));
    config.audio = Some(Box::new(|_| FakeAudio::default()));
    config.ui.on = false;
    config.lod = false;
    config.start_pos = Some(start + Vec3::Z * EYE_HEIGHT);
    let mut r = Headless {
        session: Session::exterior(setup, config),
        scene: RecordingScene::default(),
        dir,
    };
    // The opening quest takes the player to its cart: let it, then stop
    // it and give the player back.
    // It does so once the player has been somewhere.
    let cart_road = Vec3::new(22500.0, -94863.0, 13906.0);
    r.until("the player to stand", 120, |s, _| {
        s.runtime().is_some() && s.player_grounded() && !s.world_paused()
    });
    let world = std::sync::Arc::clone(r.session.world());
    some_steps_before(&mut r, &world, CAVE_OUT);
    r.until("the opening to move the player", 120, |s, _| {
        feet(s).distance(cart_road) < 2000.0
    });
    let rt = r.session.runtime_mut().expect("scripts");
    rt.stop_quest(OPENING_QUEST);
    rt.edit_controls(|c| {
        c.disabled = 0;
        c.ai_driven = false;
        c.chargen = 0;
    });
    let player = rt.player();
    rt.leave_vehicle(player);
    for _ in 0..300 {
        r.step(&Input::default());
    }
    r
}

fn feet(s: &Session<FakeAudio>) -> Vec3 {
    s.camera().position - Vec3::Z * EYE_HEIGHT
}

/// Puts the player where `door`'s partner lets out beside it, moved along
/// that line to at least 450 units away, so that walking to the door enters
/// its area.
fn some_steps_before(r: &mut Headless, world: &World<'_>, door: u32) {
    let door = GlobalFormId(u64::from(door));
    let (at, other, _) = record(world, door);
    let (_, _, spot) = record(world, other);
    let away = (spot - at).truncate();
    let far = away.length().max(AREA_RADIUS + 150.0);
    let feet_at = (at.truncate() + away.normalize() * far).extend(spot.z);
    r.session.take_trip(Teleport {
        door: GlobalFormId::NULL,
        destination: world.reference_cell(door).expect("cell"),
        position: feet_at.into(),
        rotation: [0.0; 3],
    });
    let there = space_of(world, door);
    r.until("the trip before", 60, |s, _| {
        s.space() == there
            && s.player_grounded()
            && !s.world_paused()
            && feet(s).truncate().distance(feet_at.truncate()) < 100.0
    });
}

/// The space the reference `door` is in.
fn space_of(world: &World<'_>, door: GlobalFormId) -> SpaceKey {
    let cell = world.reference_cell(door).expect("cell");
    match world.cell_space(cell).expect("space") {
        CellSpace::Interior => SpaceKey::Interior(cell),
        CellSpace::Exterior { world, .. } => SpaceKey::Exterior(world),
    }
}

/// Faces `door` and runs until the player is through it.
fn walk_through(r: &mut Headless, world: &World<'_>, door: u32) {
    let door = GlobalFormId(u64::from(door));
    let (at, other, arrival) = record(world, door);
    let there = space_of(world, other);
    let from = feet(&r.session);
    let way = at - from;
    r.session.look(way.y.atan2(way.x), 0.0);
    r.until("the player to stand", 120, |s, _| s.player_grounded());
    eprintln!("{door:?}: from {from} to {at}");
    r.step(&Input::press(KeyCode::KeyW));
    let mut nearest = f32::INFINITY;
    r.until(&format!("{door:?}: the trip"), 30, |s, _| {
        if s.space() != there {
            nearest = nearest.min(feet(s).distance(at));
        }
        s.space() == there && feet(s).truncate().distance(arrival.truncate()) < 100.0
    });
    r.step(&Input::release(KeyCode::KeyW));
    eprintln!("{door:?}: through, last seen {nearest:.0} units from it");
    // He is not sent straight back.
    for _ in 0..120 {
        r.step(&Input::default());
    }
    assert_eq!(r.session.space(), there, "{door:?}: sent back");
}

/// Into the keep by both ways, activation switched off as the opening
/// leaves it (`MQ101` 10 to 240), then put outside and in again with it on.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_keep_is_walked_into_with_activation_off() {
    let Some(data) = data_dir() else {
        return;
    };
    let mut r = new_game(&data);
    let world = std::sync::Arc::clone(r.session.world());
    for door in [KEEP_IN_A, KEEP_IN_B] {
        some_steps_before(&mut r, &world, door);
        let rt = r.session.runtime_mut().expect("scripts");
        rt.edit_controls(|c| c.disabled |= ACTIVATE);
        walk_through(&mut r, &world, door);
        let rt = r.session.runtime_mut().expect("scripts");
        rt.edit_controls(|c| c.disabled = 0);
        some_steps_before(&mut r, &world, door);
        walk_through(&mut r, &world, door);
    }
}

/// Put into an area, or a save loaded in it, the player stays until he
/// leaves it and walks in again.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn one_put_at_a_door_or_loaded_there_stays() {
    let Some(data) = data_dir() else {
        return;
    };
    let mut r = new_game(&data);
    let world = std::sync::Arc::clone(r.session.world());
    let door = GlobalFormId(u64::from(CAVE_OUT));
    let (at, other, _) = record(&world, door);
    let (_, _, spot) = record(&world, other);
    let near = (at.truncate() + (spot - at).truncate().normalize() * 150.0).extend(at.z + 40.0);
    r.session.take_trip(Teleport {
        door: GlobalFormId::NULL,
        destination: world.reference_cell(door).expect("cell"),
        position: near.into(),
        rotation: [0.0; 3],
    });
    let here = space_of(&world, door);
    r.until("the trip to the door", 60, |s, _| {
        s.space() == here && s.player_grounded() && !s.world_paused()
    });
    let stays = |r: &mut Headless, what: &str| {
        // Slowly: a load's worker takes a while.
        for _ in 0..300 {
            r.step(&Input::default());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(r.session.space(), here, "{what}");
        assert!(feet(&r.session).distance(at) < AREA_RADIUS, "{what}");
    };
    stays(&mut r, "put there");
    let save = r.save_path();
    r.step(&Input::action(KeyAction::QuickSave));
    r.until("the save", 60, |_, _| save.exists());
    r.step(&Input::action(KeyAction::QuickLoad));
    stays(&mut r, "loaded there");
    // Out of it, with the back to the door, and in again.
    let out = feet(&r.session) - at;
    r.session.look(out.y.atan2(out.x), 0.0);
    r.step(&Input::press(KeyCode::KeyW));
    r.until("him to leave", 30, |s, _| {
        feet(s).distance(at) > AREA_RADIUS + 100.0
    });
    r.step(&Input::release(KeyCode::KeyW));
    walk_through(&mut r, &world, CAVE_OUT);
}

/// Out of the keep's cave, out of Bleak Falls Barrow's back and into a
/// mine, each and back again.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn caves_are_walked_through_both_ways() {
    let Some(data) = data_dir() else {
        return;
    };
    let mut r = new_game(&data);
    let world = std::sync::Arc::clone(r.session.world());
    for door in [CAVE_OUT, BARROW_OUT, MINE_IN] {
        some_steps_before(&mut r, &world, door);
        walk_through(&mut r, &world, door);
        let back = record(&world, GlobalFormId(u64::from(door))).1;
        walk_through(&mut r, &world, u32::try_from(back.0).expect("a master's"));
    }
}

/// One tied to a vehicle, here with no cart animation to sit by, is carried
/// into an area without setting it off.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn one_carried_into_an_area_stays() {
    /// The keep's visible door, 166 units from the automatic one.
    const SEAT: GlobalFormId = GlobalFormId(0x0009_1A00);
    let Some(data) = data_dir() else {
        return;
    };
    let mut r = new_game(&data);
    let world = std::sync::Arc::clone(r.session.world());
    some_steps_before(&mut r, &world, KEEP_IN_B);
    let rt = r.session.runtime_mut().expect("scripts");
    let object = |id| ObjRef::new(form_handle(id), "Actor");
    let (me, seat) = (object(rt.player()), Value::Object(object(SEAT)));
    rt.vm_mut().call_method(me, "SetVehicle", vec![seat]);
    let at = record(&world, GlobalFormId(u64::from(KEEP_IN_B))).0;
    r.until("him to be carried", 30, |s, _| {
        feet(s).distance(at) < AREA_RADIUS
    });
    // Long enough for a trip to arrive.
    let here = r.session.space();
    for _ in 0..600 {
        r.step(&Input::default());
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(r.session.space(), here, "sent through");
    assert!(feet(&r.session).distance(at) < AREA_RADIUS);
}

/// Every automatic load door: the player let out by its partner does not
/// set it off, also when the ground there is a little nearer to the door's
/// height than the record's spot.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn no_automatic_door_sends_an_arrival_straight_back() {
    let Some(data) = data_dir() else {
        return;
    };
    let world = load_cell(&data, None, None, "HelgenKeep01")
        .expect("keep")
        .world;
    let (mut all, mut inside) = (0, Vec::new());
    for door in world.ids_with_signature(*b"REFR") {
        let base = world.with_record(door, |info, body| {
            let p = Refr::decode(body, false).ok()?.0;
            p.teleport?;
            let raw = p.base?.raw();
            world.load_order().resolve(info.plugin, raw).ok()
        });
        let Some(Ok(Some(base))) = base else { continue };
        if door_flags(&world, base) & DOOR_AUTOMATIC == 0 {
            continue;
        }
        all += 1;
        let (at, other, _) = record(&world, door);
        if world.reference_cell(other).is_none() {
            continue;
        }
        let (_, back, spot) = record(&world, other);
        if back != door {
            continue;
        }
        let scale = world
            .with_record(door, |_, b| Refr::decode(b, false).expect("REFR").0.scale)
            .expect("record")
            .expect("decodes")
            .unwrap_or(1.0);
        let placed = Mat4::from_translation(at) * Mat4::from_scale(Vec3::splat(scale));
        let mut doors = AutoDoors::default();
        let settled = spot.with_z(spot.z + (at.z - spot.z).clamp(-64.0, 64.0));
        for feet in [spot, settled] {
            let shown = std::iter::once((door, base, placed));
            assert_eq!(doors.step(&world, feet, shown), None, "{door:?}");
        }
        if spot.distance(at) <= AREA_RADIUS * scale {
            inside.push((door.0, spot.distance(at).round()));
        }
    }
    eprintln!("{all} automatic load doors; arrivals inside the area: {inside:x?}");
    assert!(all >= 315, "{all}");
    assert!(inside.len() <= 8, "{inside:?}");
}
