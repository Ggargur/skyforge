//! Load doors and activation in the game loop, over the door fixture of
//! `sky_world::testutil`: where a door leads and where the player
//! arrives, which destination is prefetched, locks refusing, statics
//! hiding what is behind them from the crosshair, and the swap between
//! spaces (prefetched at once, or cold behind a fade).
//!
//! No game data and no GPU: the scene is a [`RecordingScene`].

use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_game::adapt::CellRef;
use sky_game::boot::GameLog;
use sky_game::doors::{
    self, Destination, FADE, Fade, PREFETCH_AIM_REACH, PREFETCH_RADIUS, prefetch_choice,
};
use sky_game::exterior::{ExteriorStream, SlowDisk};
use sky_game::scripts::{CellKey, CrosshairPrompt, FrameInput, HostConfig, ScriptHost};
use sky_game::setup::{InteriorData, assemble_interior};
use sky_game::sink::RecordingScene;
use sky_game::sky::SkyClock;
use sky_game::stream::StreamConfig;
use sky_game::travel::{SpaceKey, Travel, TravelConfig, Trip};
use sky_game::water::WaterOptions;
use sky_loadorder::GlobalFormId;
use sky_papyrus::MemorySource;
use sky_render::{Aabb, PickMesh};
use sky_runtime::{DefaultAction, Runtime, Teleport};
use sky_world::World;
use sky_world::testutil::{self as fx, doors_world, gid};

fn world() -> Arc<World<'static>> {
    doors_world().expect("door fixture")
}

fn inn(world: &World<'_>) -> InteriorData {
    assemble_interior(world, gid(fx::INN), WaterOptions::default()).expect("inn")
}

fn scene() -> RecordingScene {
    RecordingScene {
        bounds: Some(Aabb {
            min: Vec3::splat(-5.0),
            max: Vec3::splat(5.0),
        }),
        ..RecordingScene::default()
    }
}

fn input(player: Vec3) -> FrameInput {
    FrameInput {
        dt: Duration::from_millis(16),
        clock: SkyClock::new(8.0, 20.0),
        player,
        yaw: 0.0,
    }
}

fn host(world: &Arc<World<'static>>) -> ScriptHost {
    let mut rt = Runtime::new(
        Arc::clone(world),
        MemorySource::default(),
        GameLog::new(None).expect("log"),
    );
    rt.start_new_game().expect("startup");
    let mut h = ScriptHost::new(HostConfig::default());
    h.set_runtime(rt);
    h
}

fn settle(host: &mut ScriptHost, scene: &mut RecordingScene, player: Vec3) {
    for _ in 0..100 {
        let r = host.frame(scene, &input(player));
        if r.jobs_pending == 0 && r.ops == 0 {
            return;
        }
    }
    panic!("host did not settle");
}

fn model_of(refs: &[CellRef], id: u32) -> String {
    refs.iter()
        .find(|r| r.id == gid(id))
        .and_then(|r| r.draw.as_ref())
        .map(|d| d.model.clone())
        .expect("reference with a model")
}

fn front_door_teleport() -> Teleport {
    Teleport {
        door: gid(fx::INN_FRONT_DOOR),
        destination: gid(fx::TOWN_INN_DOOR),
        position: fx::TOWN_ARRIVAL.0,
        rotation: fx::TOWN_ARRIVAL.1,
    }
}

fn cellar_teleport() -> Teleport {
    Teleport {
        door: gid(fx::INN_CELLAR_DOOR),
        destination: gid(fx::CELLAR_DOOR),
        position: fx::CELLAR_ARRIVAL.0,
        rotation: fx::CELLAR_ARRIVAL.1,
    }
}

// ------------------------------------------------------ pure logic

#[test]
fn arrival_puts_the_eye_above_the_xtel_point_facing_its_heading() {
    let s = doors::arrival([5000.0, 9000.0, 10.0], [0.0, 0.0, 1.0]);
    assert_eq!(s.position, Vec3::new(5000.0, 9000.0, 130.0));
    assert!((s.yaw - (std::f32::consts::FRAC_PI_2 - 1.0)).abs() < 1e-6);
    // Heading 0 (north, +Y) is yaw π/2.
    let n = doors::arrival([0.0; 3], [0.0; 3]);
    assert!((n.yaw - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
}

#[test]
fn destination_is_the_cell_of_the_linked_door() {
    let w = world();
    assert_eq!(
        doors::destination(&w, gid(fx::TOWN_INN_DOOR), fx::TOWN_ARRIVAL.0),
        Some(Destination::Exterior {
            world: gid(fx::TOWN),
            at: Vec3::from(fx::TOWN_ARRIVAL.0),
        })
    );
    assert_eq!(
        doors::destination(&w, gid(fx::INN_FRONT_DOOR), fx::INN_ARRIVAL.0),
        Some(Destination::Interior { cell: gid(fx::INN) })
    );
    assert_eq!(
        doors::destination(&w, gid(fx::CELLAR_DOOR), fx::CELLAR_ARRIVAL.0),
        Some(Destination::Interior {
            cell: gid(fx::CELLAR)
        })
    );
    // A persistent door of a worldspace leads to that worldspace.
    assert!(matches!(
        doors::destination(&w, gid(fx::TOWN_GATE), [0.0; 3]),
        Some(Destination::Exterior { world, .. }) if world == gid(fx::TOWN)
    ));
    assert_eq!(doors::destination(&w, gid(0xFFF), [0.0; 3]), None);
}

#[test]
fn prefetch_picks_the_door_aimed_at_else_the_nearest_in_reach() {
    let near = (gid(1), Vec3::new(0.0, 500.0, 0.0));
    let far_ahead = (gid(2), Vec3::new(3000.0, 0.0, 0.0));
    let beyond = (gid(3), Vec3::new(PREFETCH_AIM_REACH + 100.0, 0.0, 0.0));
    let doors = [near, far_ahead, beyond];
    // Looking along +X: the far door is aimed at and wins over the near one.
    assert_eq!(prefetch_choice(Vec3::ZERO, Vec3::X, &doors), Some(gid(2)));
    // Looking away from both: the near one, within the radius.
    assert_eq!(prefetch_choice(Vec3::ZERO, -Vec3::X, &doors), Some(gid(1)));
    // Nothing aimed at and nothing near.
    let lone = [(gid(4), Vec3::new(0.0, PREFETCH_RADIUS + 1.0, 0.0))];
    assert_eq!(prefetch_choice(Vec3::ZERO, -Vec3::X, &lone), None);
    assert_eq!(prefetch_choice(Vec3::ZERO, Vec3::X, &[]), None);
}

#[test]
fn fade_darkens_and_comes_back() {
    let t0 = Instant::now();
    let mut f = Fade::default();
    assert_eq!(f.level(t0), 0.0);
    f.out(t0);
    assert!((f.level(t0 + FADE / 2) - 0.5).abs() < 0.01);
    assert_eq!(f.level(t0 + FADE * 2), 1.0);
    let t1 = t0 + FADE * 2;
    f.back_in(t1);
    assert!((f.level(t1 + FADE / 4) - 0.75).abs() < 0.01);
    f.tick(t1 + FADE);
    assert_eq!(f, Fade::Clear);
    // Coming back when already visible does nothing.
    f.back_in(t1);
    assert_eq!(f, Fade::Clear);
}

#[test]
fn a_faded_frame_scales_every_light_toward_black() {
    let mut l = sky_render::Lighting::default();
    l.points.push(sky_render::PointLight {
        position: Vec3::ZERO,
        color: Vec3::ONE,
        radius: 100.0,
        falloff: 1.0,
        flicker: None,
        emittance: None,
    });
    assert_eq!(doors::faded(&l, 0.0), l);
    let half = doors::faded(&l, 0.5);
    assert_eq!(half.sun_color, l.sun_color * 0.5);
    assert_eq!(half.ambient, l.ambient * 0.5);
    assert_eq!(half.points[0].color, Vec3::splat(0.5));
    let black = doors::faded(&l, 1.0);
    assert_eq!(black.sun_color, Vec3::ZERO);
    assert_eq!(black.points[0].color, Vec3::ZERO);
}

// ----------------------------------------------- activation and pick

/// The inn loaded in a host with the runtime, settled.
fn inn_host() -> (
    Arc<World<'static>>,
    ScriptHost,
    RecordingScene,
    InteriorData,
) {
    let w = world();
    let data = inn(&w);
    let mut h = host(&w);
    let mut s = scene();
    h.cell_loaded(CellKey::Interior, data.refs.clone());
    settle(&mut h, &mut s, Vec3::ZERO);
    (w, h, s, data)
}

#[test]
fn a_locked_door_refuses_and_does_not_teleport() {
    let (_, mut h, s, _) = inn_host();
    // The cellar door stands at (0, 300, 0).
    let a = h
        .activate(Vec3::new(0.0, 200.0, 0.0), Vec3::Y, &s)
        .expect("activation");
    assert_eq!(a.target, gid(fx::INN_CELLAR_DOOR));
    assert_eq!(
        a.action,
        DefaultAction::Locked {
            level: fx::CELLAR_LOCK_LEVEL
        }
    );
    assert_eq!(h.take_player_teleport(), None);
}

#[test]
fn a_load_door_gives_the_teleport_of_its_xtel() {
    let (_, mut h, s, _) = inn_host();
    let a = h
        .activate(Vec3::new(-100.0, 0.0, 0.0), Vec3::X, &s)
        .expect("activation");
    assert_eq!(a.target, gid(fx::INN_FRONT_DOOR));
    assert_eq!(a.action, DefaultAction::Teleport(front_door_teleport()));
}

#[test]
fn load_doors_lists_the_shown_doors_with_their_links() {
    let (_, h, _, _) = inn_host();
    let doors: Vec<_> = h.load_doors().iter().map(|d| (d.0, d.2.door)).collect();
    assert_eq!(
        doors,
        [
            (gid(fx::INN_FRONT_DOOR), gid(fx::TOWN_INN_DOOR)),
            (gid(fx::INN_CELLAR_DOOR), gid(fx::CELLAR_DOOR)),
        ]
    );
}

#[test]
fn statics_hide_what_is_behind_them_from_the_crosshair() {
    let (_, h, mut s, data) = inn_host();
    let from = Vec3::new(50.0, 0.0, 0.0);
    // Without the wall's triangles nothing stops the ray: the swing door
    // at x 200 is picked through the wall at x 100.
    let hit = h.pick(from, Vec3::X, &s).map(|p| p.0);
    assert_eq!(hit, Some(gid(fx::INN_SWING_DOOR)));
    // The wall is a 200×200 quad facing the ray.
    let quad = PickMesh::from_triangles(
        vec![
            Vec3::new(0.0, -100.0, -100.0),
            Vec3::new(0.0, 100.0, -100.0),
            Vec3::new(0.0, 100.0, 100.0),
            Vec3::new(0.0, -100.0, 100.0),
        ],
        vec![[0, 1, 2], [0, 2, 3]],
    );
    s.picks.insert(model_of(&data.refs, fx::INN_WALL), quad);
    assert_eq!(h.pick(from, Vec3::X, &s), None);
    // Aiming past the wall's edge reaches the door again.
    let past = Vec3::new(90.0, 120.0, 0.0);
    let dir = (Vec3::new(200.0, 0.0, 0.0) - past).normalize();
    assert_eq!(
        h.pick(past, dir, &s).map(|p| p.0),
        Some(gid(fx::INN_SWING_DOOR))
    );
}

// ------------------------------------------------- collision and doors

#[test]
fn a_door_has_no_collision_while_it_is_open() {
    let (_, mut h, mut s, _) = inn_host();
    let swing = gid(fx::INN_SWING_DOOR);
    // The swing door stands at x 200; start closed (nothing was switched).
    assert_eq!(s.collision.get(&swing.0), None);
    let from = Vec3::new(50.0, 0.0, 0.0);
    let a = h.activate(from, Vec3::X, &s).expect("activation");
    assert_eq!(a.target, swing);
    assert_eq!(a.action, DefaultAction::Opened);
    h.frame(&mut s, &input(Vec3::ZERO));
    assert_eq!(
        s.collision.get(&swing.0),
        Some(&false),
        "open: no collision"
    );
    let a = h.activate(from, Vec3::X, &s).expect("activation");
    assert_eq!(a.action, DefaultAction::Closed);
    h.frame(&mut s, &input(Vec3::ZERO));
    assert_eq!(s.collision.get(&swing.0), Some(&true), "closed again");
}

#[test]
fn a_door_that_loads_open_loads_without_collision() {
    let w = world();
    let data = inn(&w);
    let mut h = host(&w);
    let mut s = scene();
    let swing = gid(fx::INN_SWING_DOOR);
    // A script (or the save) opened it before its cell loaded.
    h.runtime_mut().expect("runtime").reference_loaded(swing);
    h.runtime_mut().expect("runtime").activate(swing, None);
    h.runtime_mut().expect("runtime").take_open_changes();
    h.cell_loaded(CellKey::Interior, data.refs.clone());
    settle(&mut h, &mut s, Vec3::ZERO);
    assert_eq!(s.collision.get(&swing.0), Some(&false));
    // The other doors are closed: untouched.
    assert_eq!(s.collision.get(&gid(fx::INN_FRONT_DOOR).0), None);
}

#[test]
fn a_door_that_changes_swings_and_one_that_loads_open_stands_open() {
    let (_, mut h, mut s, data) = inn_host();
    let swing = gid(fx::INN_SWING_DOOR);
    let model = model_of(&data.refs, fx::INN_SWING_DOOR);
    let from = Vec3::new(50.0, 0.0, 0.0);
    h.activate(from, Vec3::X, &s).expect("activation");
    h.frame(&mut s, &input(Vec3::ZERO));
    let (m, _, open, swings) = s.doors.last().expect("the door was told").clone();
    assert_eq!((m, open, swings), (model.clone(), true, true));
    h.activate(from, Vec3::X, &s).expect("activation");
    h.frame(&mut s, &input(Vec3::ZERO));
    let (_, _, open, swings) = s.doors.last().expect("told again").clone();
    assert_eq!((open, swings), (false, true), "shut by a swing too");
    // A door open as its cell loads is not seen swinging.
    let w = world();
    let data = inn(&w);
    let mut h = host(&w);
    let mut s = scene();
    h.runtime_mut().expect("runtime").reference_loaded(swing);
    h.runtime_mut().expect("runtime").activate(swing, None);
    h.runtime_mut().expect("runtime").take_open_changes();
    h.cell_loaded(CellKey::Interior, data.refs.clone());
    settle(&mut h, &mut s, Vec3::ZERO);
    assert!(!s.doors.is_empty());
    assert!(
        s.doors.iter().all(|d| (d.2, d.3) == (true, false)),
        "open, no swing: {:?}",
        s.doors
    );
}

#[test]
fn a_door_swinging_shut_keeps_its_collision_off_until_it_is_shut() {
    let (_, mut h, mut s, _) = inn_host();
    s.door_swing = Some(0.5);
    let swing = gid(fx::INN_SWING_DOOR);
    let from = Vec3::new(50.0, 0.0, 0.0);
    h.activate(from, Vec3::X, &s).expect("activation");
    h.frame(&mut s, &input(Vec3::ZERO));
    assert_eq!(s.collision.get(&swing.0), Some(&false), "opening: gone");
    h.activate(from, Vec3::X, &s).expect("activation");
    h.frame(&mut s, &input(Vec3::ZERO));
    assert_eq!(
        s.collision.get(&swing.0),
        Some(&false),
        "the leaf is still swinging"
    );
    // 0.5 s at 16 ms a frame.
    for _ in 0..40 {
        h.frame(&mut s, &input(Vec3::ZERO));
    }
    assert_eq!(s.collision.get(&swing.0), Some(&true), "back in its frame");
    // Opened again half way through: the collision stays off.
    h.activate(from, Vec3::X, &s).expect("activation");
    h.frame(&mut s, &input(Vec3::ZERO));
    h.activate(from, Vec3::X, &s).expect("activation");
    h.frame(&mut s, &input(Vec3::ZERO));
    h.activate(from, Vec3::X, &s).expect("activation");
    h.frame(&mut s, &input(Vec3::ZERO));
    for _ in 0..60 {
        h.frame(&mut s, &input(Vec3::ZERO));
    }
    assert_eq!(
        s.collision.get(&swing.0),
        Some(&false),
        "a pending close does not outlive the door opening"
    );
}

/// A load while a door swings shut ends the swing: the loaded game's door
/// is where its runtime has it, collision and all, not a closing timer
/// of the game left.
#[test]
fn a_load_during_a_swing_shut_ends_the_swing() {
    let (w, mut h, mut s, _) = inn_host();
    s.door_swing = Some(0.5);
    let swing = gid(fx::INN_SWING_DOOR);
    let from = Vec3::new(50.0, 0.0, 0.0);
    for _ in 0..2 {
        h.activate(from, Vec3::X, &s).expect("activation");
        h.frame(&mut s, &input(Vec3::ZERO));
    }
    assert_eq!(s.collision.get(&swing.0), Some(&false), "swinging shut");
    // The loaded game has the door shut (as a new game does).
    let mut loaded = Runtime::new(
        Arc::clone(&w),
        MemorySource::default(),
        GameLog::new(None).expect("log"),
    );
    loaded.start_new_game().expect("startup");
    assert!(h.load_runtime(loaded, None, false).is_some());
    for _ in 0..3 {
        h.frame(&mut s, &input(Vec3::ZERO));
    }
    assert_eq!(
        s.collision.get(&swing.0),
        Some(&true),
        "shut at once, well before the old swing would have ended"
    );
}

/// Collision by reference: a fixed answer each.
struct Rays(std::collections::HashMap<u64, Option<f32>>);

impl sky_game::pick::CollisionRays for Rays {
    fn ray(&self, key: u64, _: Vec3, _: Vec3, _: f32) -> Option<Option<f32>> {
        self.0.get(&key).copied()
    }
}

#[test]
fn collision_stops_the_crosshair_where_triangles_are_unknown() {
    let (_, h, s, _) = inn_host();
    let from = Vec3::new(50.0, 0.0, 0.0);
    // No wall triangles: the swing door is picked through the wall.
    assert_eq!(
        h.pick(from, Vec3::X, &s).map(|p| p.0),
        Some(gid(fx::INN_SWING_DOOR))
    );
    // With the wall's collision in the way, it is not.
    let rays = Rays([(gid(fx::INN_WALL).0, Some(50.0))].into());
    assert_eq!(h.pick_with(from, Vec3::X, &s, &rays), None);
    // The door's own collision decides where it is reached.
    let rays = Rays([(gid(fx::INN_SWING_DOOR).0, Some(150.0))].into());
    let (id, t) = h.pick_with(from, Vec3::X, &s, &rays).expect("hit");
    assert_eq!((id, t), (gid(fx::INN_SWING_DOOR), 150.0));
}

// --------------------------------------------------------- travel

fn cfg(prefetch: bool) -> TravelConfig {
    TravelConfig {
        threads: 1,
        prefetch,
        ..TravelConfig::default()
    }
}

/// Every prefetched model becomes resident.
fn upload_all(s: &mut RecordingScene) {
    let models = s.prefetch.0.clone();
    s.resident.extend(models);
}

/// Runs frames until `done`, with a deadline (workers load cells).
fn frames(
    travel: &mut Travel,
    h: &mut ScriptHost,
    s: &mut RecordingScene,
    camera: Vec3,
    forward: Vec3,
    mut done: impl FnMut(&Travel, Option<&sky_game::travel::Arrival>) -> bool,
) -> Option<sky_game::travel::Arrival> {
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        let a = travel.update(s, Some(h), camera, forward, 0.016, Instant::now());
        h.frame(s, &input(camera));
        upload_all(s);
        if done(travel, a.as_ref()) {
            return a;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("timed out");
}

fn inn_travel(prefetch: bool) -> (Travel, ScriptHost, RecordingScene) {
    inn_travel_with(cfg(prefetch))
}

fn inn_travel_with(c: TravelConfig) -> (Travel, ScriptHost, RecordingScene) {
    let w = world();
    let data = inn(&w);
    let mut h = host(&w);
    let mut s = scene();
    let mut t = Travel::in_interior(Arc::clone(&w), c, data);
    t.show_current(&mut s, Some(&mut h));
    settle(&mut h, &mut s, Vec3::ZERO);
    (t, h, s)
}

/// Near the front door (at the origin), looking away from the cellar door.
const BY_FRONT_DOOR: Vec3 = Vec3::new(0.0, -50.0, 120.0);

/// Frames by the inn's front door until the town is staged and ready.
fn stage_town(t: &mut Travel, h: &mut ScriptHost, s: &mut RecordingScene) {
    frames(t, h, s, BY_FRONT_DOOR, -Vec3::Y, |t, _| {
        t.staged() == [(SpaceKey::Exterior(gid(fx::TOWN)), true)]
    });
}

#[test]
fn standing_by_a_load_door_prefetches_its_destination() {
    let (mut t, mut h, mut s) = inn_travel(true);
    stage_town(&mut t, &mut h, &mut s);
    assert_eq!(t.current(), SpaceKey::Interior(gid(fx::INN)));
    // The town's door model is in the prefetch set; nothing of the town is
    // in the scene.
    let door = model_of(&inn(&world()).refs, fx::INN_FRONT_DOOR);
    assert!(s.prefetch.0.contains(&door), "{:?}", s.prefetch);
    let town_door = Vec3::from(fx::TOWN_ARRIVAL.0).truncate();
    assert!(
        s.instances
            .iter()
            .all(|i| { i.transform.w_axis.truncate().truncate().distance(town_door) > 1000.0 })
    );
    assert!(s.terrain.is_empty());
}

#[test]
fn without_prefetch_nothing_is_staged() {
    let (mut t, mut h, mut s) = inn_travel(false);
    for _ in 0..5 {
        t.update(
            &mut s,
            Some(&mut h),
            BY_FRONT_DOOR,
            -Vec3::Y,
            0.016,
            Instant::now(),
        );
    }
    assert!(t.staged().is_empty());
    assert!(s.prefetch.0.is_empty());
}

#[test]
fn going_through_a_prefetched_door_swaps_at_once() {
    let (mut t, mut h, mut s) = inn_travel(true);
    stage_town(&mut t, &mut h, &mut s);
    let now = Instant::now();
    let Trip::Arrived(a) = t.teleport(front_door_teleport(), &mut s, Some(&mut h), now) else {
        panic!("a prefetched destination must swap at once");
    };
    assert!(a.prefetched);
    assert_eq!(a.elapsed, Duration::ZERO);
    assert_eq!(a.space, SpaceKey::Exterior(gid(fx::TOWN)));
    assert_eq!(
        a.spawn,
        doors::arrival(fx::TOWN_ARRIVAL.0, fx::TOWN_ARRIVAL.1)
    );
    assert_eq!(a.lighting, None);
    assert_eq!(t.fade_level(now), 0.0);
    assert_eq!(t.current(), SpaceKey::Exterior(gid(fx::TOWN)));
    assert!(t.exterior().is_some_and(|e| e.is_attached()));
    // The inn left the host and stays staged for the way back; the town's
    // door is shown.
    assert!(!h.is_shown(gid(fx::INN_FRONT_DOOR)));
    assert!(h.is_shown(gid(fx::TOWN_INN_DOOR)));
    assert!(
        t.staged()
            .contains(&(SpaceKey::Interior(gid(fx::INN)), true))
    );
}

#[test]
fn the_way_back_is_staged_and_swaps_at_once() {
    let (mut t, mut h, mut s) = inn_travel(true);
    stage_town(&mut t, &mut h, &mut s);
    assert!(matches!(
        t.teleport(front_door_teleport(), &mut s, Some(&mut h), Instant::now()),
        Trip::Arrived(_)
    ));
    h.frame(&mut s, &input(Vec3::from(fx::TOWN_ARRIVAL.0)));
    upload_all(&mut s);
    let back = Teleport {
        door: gid(fx::TOWN_INN_DOOR),
        destination: gid(fx::INN_FRONT_DOOR),
        position: fx::INN_ARRIVAL.0,
        rotation: fx::INN_ARRIVAL.1,
    };
    let Trip::Arrived(a) = t.teleport(back, &mut s, Some(&mut h), Instant::now()) else {
        panic!("the space just left must swap back at once");
    };
    assert!(a.prefetched);
    assert_eq!(t.current(), SpaceKey::Interior(gid(fx::INN)));
    assert!(a.lighting.is_some());
    assert!(h.is_shown(gid(fx::INN_FRONT_DOOR)));
    assert!(!h.is_shown(gid(fx::TOWN_INN_DOOR)));
}

#[test]
fn a_cold_destination_fades_out_and_swaps_when_ready() {
    let (mut t, mut h, mut s) = inn_travel(false);
    let pressed = Instant::now();
    let trip = t.teleport(cellar_teleport(), &mut s, Some(&mut h), pressed);
    assert_eq!(trip, Trip::Waiting);
    assert!(t.is_waiting());
    assert_eq!(t.current(), SpaceKey::Interior(gid(fx::INN)));
    assert!(t.fade_level(pressed + FADE) >= 1.0);
    let a = frames(&mut t, &mut h, &mut s, Vec3::ZERO, Vec3::Y, |_, a| {
        a.is_some()
    })
    .expect("arrival");
    assert!(!a.prefetched);
    assert!(a.elapsed > Duration::ZERO);
    assert_eq!(a.space, SpaceKey::Interior(gid(fx::CELLAR)));
    assert!(a.lighting.is_some());
    assert_eq!(t.current(), SpaceKey::Interior(gid(fx::CELLAR)));
    assert!(!t.is_waiting());
    assert!(h.is_shown(gid(fx::CELLAR_DOOR)));
    assert!(!h.is_shown(gid(fx::INN_FRONT_DOOR)));
    // Then it fades back in.
    let later = Instant::now() + FADE * 2;
    t.update(&mut s, Some(&mut h), Vec3::ZERO, Vec3::Y, 0.016, later);
    assert_eq!(t.fade_level(later), 0.0);
}

#[test]
fn a_cold_exterior_swaps_once_its_cells_are_loaded() {
    let (mut t, mut h, mut s) = inn_travel(false);
    assert_eq!(
        t.teleport(front_door_teleport(), &mut s, Some(&mut h), Instant::now()),
        Trip::Waiting
    );
    let a = frames(&mut t, &mut h, &mut s, Vec3::ZERO, Vec3::Y, |_, a| {
        a.is_some()
    })
    .expect("arrival");
    assert!(!a.prefetched);
    assert_eq!(t.current(), SpaceKey::Exterior(gid(fx::TOWN)));
    assert!(h.is_shown(gid(fx::TOWN_INN_DOOR)));
}

#[test]
fn a_door_linked_to_nothing_goes_nowhere() {
    let (mut t, mut h, mut s) = inn_travel(false);
    let bad = Teleport {
        destination: gid(0xFFF),
        ..cellar_teleport()
    };
    assert_eq!(
        t.teleport(bad, &mut s, Some(&mut h), Instant::now()),
        Trip::Nowhere
    );
    assert!(!t.is_waiting());
}

#[test]
fn the_activate_key_reaches_the_pick_length_from_the_camera() {
    let (_, mut h, s, _) = inn_host();
    let reach = sky_game::pick::DEFAULT_ACTIVATE_REACH;
    assert_eq!(reach, 180.0);
    // The swing door at x 200: its box's face is at x 195.
    let face = 195.0;
    let at = |d: f32| Vec3::new(face - d, 0.0, 0.0);
    let swing = Some(gid(fx::INN_SWING_DOOR));
    assert_eq!(h.pick(at(reach - 1.0), Vec3::X, &s).map(|p| p.0), swing);
    assert_eq!(h.pick(at(reach + 1.0), Vec3::X, &s), None);
    // A load order that sets the game setting decides.
    h.set_activate_reach(100.0);
    assert_eq!(h.pick(at(99.0), Vec3::X, &s).map(|p| p.0), swing);
    assert_eq!(h.pick(at(101.0), Vec3::X, &s), None);
}

#[test]
fn the_crosshair_prompt_names_the_destination_and_the_lock() {
    let (w, h, s, _) = inn_host();
    let names = sky_game::names::Names::default();
    let cellar = h.prompt(Vec3::new(0.0, 200.0, 0.0), Vec3::Y, &s, &w, &names);
    assert_eq!(
        cellar,
        Some(CrosshairPrompt {
            target: gid(fx::INN_CELLAR_DOOR),
            text: "Open Cellar (Locked: Adept)".to_owned(),
            owned: false,
        })
    );
    let front = h.prompt(Vec3::new(-100.0, 0.0, 0.0), Vec3::X, &s, &w, &names);
    assert_eq!(front.map(|p| p.text).as_deref(), Some("Open Town"));
    let chest = h.prompt(Vec3::new(0.0, -100.0, 0.0), -Vec3::Y, &s, &w, &names);
    assert_eq!(chest.map(|p| p.text).as_deref(), Some("Search Chest"));
}

/// A dead actor is searched, sneaking or not; where it lies is its
/// collision (a ragdoll's bodies), not where it was placed.
#[test]
fn a_corpses_prompt_is_to_search_it() {
    /// The innkeeper's body 40 units ahead of any ray, nothing else in
    /// the way.
    struct Body;
    impl sky_game::pick::CollisionRays for Body {
        fn ray(&self, key: u64, _: Vec3, _: Vec3, _: f32) -> Option<Option<f32>> {
            Some((key == gid(fx::INNKEEPER).0).then_some(40.0))
        }
    }
    // The fixture's innkeeper has no race to be drawn with: it stands in
    // as a chest-sized body.
    let w = world();
    let mut refs = inn(&w).refs;
    let model = model_of(&refs, fx::INN_CHEST);
    let innkeeper = refs
        .iter_mut()
        .find(|r| r.id == gid(fx::INNKEEPER))
        .expect("the innkeeper");
    innkeeper.draw = Some(sky_game::adapt::Draw {
        alternate: None,
        water: None,
        model,
        transform: sky_world::Transform {
            position: [50.0, 50.0, 0.0],
            rotation: [0.0; 3],
            scale: 1.0,
        },
        actor: None,
        emittance: None,
        still: false,
    });
    innkeeper.base = Some(gid(fx::INNKEEPER_BASE));
    let mut h = host(&w);
    let mut s = scene();
    h.cell_loaded(CellKey::Interior, refs);
    settle(&mut h, &mut s, Vec3::ZERO);
    let names = sky_game::names::Names::default();
    let at = |h: &ScriptHost| h.prompt_with(Vec3::ZERO, Vec3::X, &s, &Body, &w, &names);
    assert_eq!(at(&h).expect("alive").text, "Talk Hulda");
    // In combat there is nothing to say to her.
    let rt = h.runtime_mut().expect("runtime");
    let me = rt.player();
    rt.set_combat_target(gid(fx::INNKEEPER), Some(me));
    assert_eq!(at(&h), None);
    let rt = h.runtime_mut().expect("runtime");
    rt.set_combat_target(gid(fx::INNKEEPER), None);
    rt.set_sneaking(me, true);
    assert_eq!(at(&h).expect("sneaked up on").text, "Pickpocket Hulda");
    assert!(
        h.runtime_mut()
            .expect("runtime")
            .kill(gid(fx::INNKEEPER), None)
    );
    for sneaking in [true, false] {
        h.runtime_mut().expect("runtime").set_sneaking(me, sneaking);
        assert_eq!(
            at(&h),
            Some(CrosshairPrompt {
                target: gid(fx::INNKEEPER),
                text: "Search Hulda".to_owned(),
                owned: false,
            }),
            "sneaking: {sneaking}"
        );
    }
}

#[test]
fn what_is_someone_elses_shows_as_owned_in_the_prompt() {
    let (w, mut h, s, _) = inn_host();
    let names = sky_game::names::Names::default();
    let chest = |h: &ScriptHost| h.prompt(Vec3::new(0.0, -100.0, 0.0), -Vec3::Y, &s, &w, &names);
    let swing = |h: &ScriptHost| h.prompt(Vec3::new(50.0, 0.0, 0.0), Vec3::X, &s, &w, &names);
    assert!(!chest(&h).expect("chest").owned, "no one's");
    let stranger = gid(0x7777);
    let rt = h.runtime_mut().expect("runtime");
    rt.give_reference(gid(fx::INN_CHEST), Some(stranger));
    rt.give_reference(gid(fx::INN_SWING_DOOR), Some(stranger));
    let c = chest(&h).expect("chest");
    assert_eq!((c.text.as_str(), c.owned), ("Steal from Chest", true));
    // A door is not shown as owned: its crime is the lock's.
    assert!(!swing(&h).expect("door").owned);
    // The player's own is no one else's.
    let base = sky_runtime::player_base(h.runtime_mut().expect("runtime").world().load_order());
    h.runtime_mut()
        .expect("runtime")
        .give_reference(gid(fx::INN_CHEST), Some(base));
    assert!(!chest(&h).expect("chest").owned);
}

// ------------------------------------------------- failure and limits

#[test]
fn a_cell_that_fails_to_load_counts_as_settled() {
    let w = world();
    let mut stream = ExteriorStream::detached(w, gid(fx::TOWN), StreamConfig::default(), 1, true);
    let at = Vec3::from(fx::TOWN_ARRIVAL.0);
    let radius = StreamConfig::default().radius;
    let deadline = Instant::now() + Duration::from_secs(10);
    while !stream.ready_around(at, radius) {
        assert!(Instant::now() < deadline, "never settled");
        stream.prefetch(at, 0.016);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(stream.failed_grids().collect::<Vec<_>>(), [fx::BROKEN_GRID]);
    assert!(stream.failures().iter().any(|f| f.0 == fx::BROKEN_GRID));
}

/// `slowdisk`: a held back load is not in at once, and is in without it.
#[test]
fn a_slow_disk_holds_the_cells_back() {
    let at = Vec3::from(fx::TOWN_ARRIVAL.0);
    let radius = StreamConfig::default().radius;
    let settled = |millis: u32, within: Duration| {
        let slow = SlowDisk::new(millis.into());
        let mut stream = ExteriorStream::with_slow_disk(
            world(),
            gid(fx::TOWN),
            StreamConfig::default(),
            1,
            false,
            slow,
        );
        let deadline = Instant::now() + within;
        while !stream.ready_around(at, radius) && Instant::now() < deadline {
            stream.prefetch(at, 0.016);
            std::thread::sleep(Duration::from_millis(2));
        }
        stream.ready_around(at, radius)
    };
    assert!(settled(0, Duration::from_secs(10)));
    // 25 cells, one at a time, up to 400 ms each.
    assert!(!settled(400, Duration::from_millis(500)));
}

#[test]
fn a_cell_keeps_its_lod_until_its_models_are_in() {
    let w = world();
    let mut stream = ExteriorStream::detached(w, gid(fx::TOWN), StreamConfig::default(), 1, false);
    let at = Vec3::from(fx::TOWN_ARRIVAL.0);
    let radius = StreamConfig::default().radius;
    let deadline = Instant::now() + Duration::from_secs(10);
    while !stream.ready_around(at, radius) {
        assert!(Instant::now() < deadline, "never settled");
        stream.prefetch(at, 0.016);
        std::thread::sleep(Duration::from_millis(2));
    }
    let (models, _) = stream.assets();
    let mut scene = RecordingScene {
        coming: models.into_iter().collect(),
        ..RecordingScene::default()
    };
    // Nothing is in the scene yet, so nothing waits.
    assert!(stream.lod_waiting_cells(&mut scene).is_empty());
    stream.attach(&mut scene, None);
    let waiting = stream.lod_waiting_cells(&mut scene);
    assert!(!waiting.is_empty());
    // Arrived (or failed): the cell is complete, and stays so although its
    // models are asked about no more.
    let models = std::mem::take(&mut scene.coming);
    assert!(stream.lod_waiting_cells(&mut scene).is_empty());
    scene.coming = models;
    assert!(stream.lod_waiting_cells(&mut scene).is_empty());
    // Out of the scene and in again, it waits again.
    stream.detach(&mut scene, None);
    assert!(stream.lod_waiting_cells(&mut scene).is_empty());
    stream.attach(&mut scene, None);
    assert_eq!(stream.lod_waiting_cells(&mut scene), waiting);
}

#[test]
fn a_cold_trip_gives_up_at_its_deadline() {
    // Assets never become resident (nothing uploads them) and the cold cap
    // is far away: only the deadline ends the wait.
    let (mut t, mut h, mut s) = inn_travel_with(TravelConfig {
        give_up: Duration::from_millis(50),
        cold_cap: Duration::from_secs(3600),
        ..cfg(false)
    });
    let pressed = Instant::now();
    assert_eq!(
        t.teleport(cellar_teleport(), &mut s, Some(&mut h), pressed),
        Trip::Waiting
    );
    let deadline = pressed + Duration::from_secs(10);
    while t.is_waiting() {
        assert!(Instant::now() < deadline, "never gave up");
        let a = t.update(
            &mut s,
            Some(&mut h),
            Vec3::ZERO,
            Vec3::Y,
            0.016,
            Instant::now(),
        );
        assert!(a.is_none());
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(t.current(), SpaceKey::Interior(gid(fx::INN)));
    assert!(
        t.failures().iter().any(|f| f.contains("gave up")),
        "{:?}",
        t.failures()
    );
    let later = Instant::now() + FADE * 2;
    t.update(&mut s, Some(&mut h), Vec3::ZERO, Vec3::Y, 0.016, later);
    assert_eq!(t.fade_level(later), 0.0);
}

#[test]
fn a_staged_space_nobody_wants_expires_after_keep() {
    let (mut t, mut h, mut s) = inn_travel(true);
    stage_town(&mut t, &mut h, &mut s);
    let far = Vec3::new(0.0, -5000.0, 120.0);
    let now = Instant::now();
    t.update(
        &mut s,
        Some(&mut h),
        far,
        -Vec3::Y,
        0.016,
        now + Duration::from_secs(29),
    );
    assert_eq!(t.staged().len(), 1, "kept within 30 s");
    t.update(
        &mut s,
        Some(&mut h),
        far,
        -Vec3::Y,
        0.016,
        now + Duration::from_secs(31),
    );
    assert!(t.staged().is_empty());
    assert!(s.prefetch.0.is_empty(), "its assets leave the prefetch set");
}

#[test]
fn the_swap_unloads_the_old_cell_and_loads_the_new_in_the_runtime() {
    let (mut t, mut h, mut s) = inn_travel(true);
    let loaded =
        |h: &ScriptHost, id: u32| h.runtime().expect("runtime").is_reference_loaded(gid(id));
    assert!(loaded(&h, fx::INN_FRONT_DOOR));
    stage_town(&mut t, &mut h, &mut s);
    assert!(!loaded(&h, fx::TOWN_INN_DOOR), "prefetching loads no cell");
    assert!(matches!(
        t.teleport(front_door_teleport(), &mut s, Some(&mut h), Instant::now()),
        Trip::Arrived(_)
    ));
    settle(&mut h, &mut s, Vec3::from(fx::TOWN_ARRIVAL.0));
    assert!(!loaded(&h, fx::INN_FRONT_DOOR));
    assert!(loaded(&h, fx::TOWN_INN_DOOR));
}

#[test]
fn a_teleport_within_the_space_keeps_the_environment() {
    let (mut t, mut h, mut s) = inn_travel(false);
    let within = Teleport {
        destination: gid(fx::INN_CHEST),
        ..cellar_teleport()
    };
    let added = s.added;
    let Trip::Arrived(a) = t.teleport(within, &mut s, Some(&mut h), Instant::now()) else {
        panic!("a teleport within the space arrives at once");
    };
    assert!(!a.switched);
    assert_eq!(a.space, SpaceKey::Interior(gid(fx::INN)));
    assert_eq!(t.current(), SpaceKey::Interior(gid(fx::INN)));
    assert!(h.is_shown(gid(fx::INN_FRONT_DOOR)));
    assert_eq!(s.added, added, "nothing reloads");
    assert!(t.staged().is_empty());
}

/// A script's `MoveTo` on the player names the cell, not a door, and where
/// in it differs from call to call.
#[test]
fn a_script_trip_goes_to_the_cell_it_names() {
    let (mut t, mut h, mut s) = inn_travel(false);
    let trip = |cell, position| Teleport {
        door: GlobalFormId::NULL,
        destination: gid(cell),
        position,
        rotation: [0.0; 3],
    };
    let there = trip(fx::CELLAR, [1.0, 2.0, 3.0]);
    assert_eq!(
        t.teleport(there, &mut s, Some(&mut h), Instant::now()),
        Trip::Waiting
    );
    let a = frames(&mut t, &mut h, &mut s, Vec3::ZERO, Vec3::Y, |_, a| {
        a.is_some()
    })
    .expect("arrival");
    assert_eq!(a.space, SpaceKey::Interior(gid(fx::CELLAR)));
    assert_eq!(a.spawn, doors::arrival([1.0, 2.0, 3.0], [0.0; 3]));
}

#[test]
fn a_script_trip_does_not_reuse_the_place_of_the_last_one() {
    let (mut t, _, _) = inn_travel(false);
    for at in [[1.0, 2.0, 3.0], [7.0, 8.0, 9.0]] {
        let d = t.destination(GlobalFormId::NULL, gid(fx::TOWN_INN_DOOR), at);
        assert!(
            matches!(d, Some(Destination::Exterior { at: a, .. }) if a == Vec3::from(at)),
            "{d:?}"
        );
    }
}

#[test]
fn a_space_that_fails_to_assemble_is_dropped() {
    let (mut t, mut h, mut s) = inn_travel(false);
    // A wall is no cell: assembling it fails on the worker.
    t.want(
        Destination::Interior {
            cell: gid(fx::INN_WALL),
        },
        Instant::now(),
    );
    assert_eq!(t.staged().len(), 1);
    let deadline = Instant::now() + Duration::from_secs(10);
    while t.failures().is_empty() {
        assert!(Instant::now() < deadline, "never failed");
        t.update(
            &mut s,
            Some(&mut h),
            Vec3::ZERO,
            Vec3::Y,
            0.016,
            Instant::now(),
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(t.staged().is_empty());
}

#[test]
fn activating_while_a_trip_waits_is_ignored() {
    let (mut t, mut h, mut s) = inn_travel(false);
    let now = Instant::now();
    assert_eq!(
        t.teleport(cellar_teleport(), &mut s, Some(&mut h), now),
        Trip::Waiting
    );
    assert_eq!(
        t.teleport(front_door_teleport(), &mut s, Some(&mut h), now),
        Trip::Busy
    );
    let a = frames(&mut t, &mut h, &mut s, Vec3::ZERO, Vec3::Y, |_, a| {
        a.is_some()
    })
    .expect("arrival");
    assert_eq!(a.space, SpaceKey::Interior(gid(fx::CELLAR)));
}

#[test]
fn staged_spaces_are_bounded() {
    let (mut t, mut h, mut s) = inn_travel_with(TravelConfig {
        max_staged: 1,
        ..cfg(false)
    });
    let now = Instant::now();
    t.want(
        Destination::Interior {
            cell: gid(fx::CELLAR),
        },
        now,
    );
    t.want(
        Destination::Exterior {
            world: gid(fx::TOWN),
            at: Vec3::from(fx::TOWN_ARRIVAL.0),
        },
        now + Duration::from_millis(1),
    );
    t.update(&mut s, Some(&mut h), Vec3::ZERO, Vec3::Y, 0.016, now);
    let keys: Vec<_> = t.staged().into_iter().map(|k| k.0).collect();
    assert_eq!(keys, [SpaceKey::Exterior(gid(fx::TOWN))]);
}

#[test]
fn destinations_are_cached_per_source_door() {
    let (mut t, _, _) = inn_travel(false);
    let a = t.destination(
        gid(fx::INN_FRONT_DOOR),
        gid(fx::TOWN_INN_DOOR),
        [1.0, 2.0, 3.0],
    );
    let b = t.destination(gid(fx::TOWN_GATE), gid(fx::TOWN_INN_DOOR), [7.0, 8.0, 9.0]);
    assert!(matches!(a, Some(Destination::Exterior { at, .. }) if at == Vec3::new(1.0, 2.0, 3.0)));
    assert!(matches!(b, Some(Destination::Exterior { at, .. }) if at == Vec3::new(7.0, 8.0, 9.0)));
}

#[test]
fn doors_to_deleted_references_or_cells_go_nowhere() {
    let (mut t, mut h, mut s) = inn_travel(false);
    for target in [fx::GHOST_DOOR, fx::GONE_DOOR] {
        let to = Teleport {
            destination: gid(target),
            ..cellar_teleport()
        };
        assert_eq!(
            t.teleport(to, &mut s, Some(&mut h), Instant::now()),
            Trip::Nowhere
        );
    }
}

#[test]
fn a_failing_destination_is_not_retried_every_frame() {
    let (mut t, mut h, mut s) = inn_travel(false);
    let bad = Destination::Interior {
        cell: gid(fx::BAD_CELL),
    };
    // Aimed at for a second: wanted every frame.
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(1) {
        let now = Instant::now();
        t.want(bad, now);
        t.update(&mut s, Some(&mut h), Vec3::ZERO, Vec3::Y, 0.016, now);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(t.failures().len(), 1, "{:?}", t.failures());
    assert!(t.staged().is_empty());
    // Going through a door into it now is refused at once (no black
    // screen while it fails again).
    let into = Teleport {
        destination: gid(fx::BAD_DOOR),
        ..cellar_teleport()
    };
    assert_eq!(
        t.teleport(into, &mut s, Some(&mut h), Instant::now()),
        Trip::Nowhere
    );
    assert!(!t.is_waiting());
    // After `keep` it may be tried again.
    let later = Instant::now() + TravelConfig::default().keep + Duration::from_secs(1);
    t.want(bad, later);
    assert_eq!(t.staged().len(), 1);
}

#[test]
fn the_failure_log_is_bounded() {
    let (mut t, mut h, mut s) = inn_travel_with(TravelConfig {
        keep: Duration::from_millis(1),
        ..cfg(false)
    });
    let bad = Destination::Interior {
        cell: gid(fx::BAD_CELL),
    };
    let deadline = Instant::now() + Duration::from_secs(20);
    while t.failure_count() < sky_game::travel::MAX_FAILURES + 5 {
        assert!(Instant::now() < deadline, "too slow");
        let now = Instant::now();
        t.want(bad, now);
        t.update(&mut s, Some(&mut h), Vec3::ZERO, Vec3::Y, 0.016, now);
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(t.failures().len(), sky_game::travel::MAX_FAILURES);
}

// ------------------------------------------------------- cells resetting

/// The host tells the world which cell is shown and which the player
/// left, so the respawn timer runs while the player is away.
#[test]
fn the_host_tells_the_world_when_a_cell_is_shown_and_left() {
    let w = world();
    let mut h = host(&w);
    let mut s = scene();
    let data = inn(&w);
    h.cell_loaded_in(CellKey::Interior, Some(data.cell), data.refs.clone());
    settle(&mut h, &mut s, Vec3::ZERO);
    assert_eq!(w.leveling().shown_cells(), [gid(fx::INN)]);
    assert!(w.leveling().cells().is_empty());
    h.cell_unloaded(CellKey::Interior);
    assert!(w.leveling().shown_cells().is_empty());
    assert!(w.leveling().cells().contains_key(&gid(fx::INN)));
    // Back: the timer stops. A cell loaded without its id is not counted.
    h.cell_loaded_in(CellKey::Interior, Some(data.cell), data.refs.clone());
    settle(&mut h, &mut s, Vec3::ZERO);
    assert!(w.leveling().cells().is_empty());
    h.cell_unloaded(CellKey::Interior);
    h.cell_loaded(CellKey::Interior, data.refs.clone());
    settle(&mut h, &mut s, Vec3::ZERO);
    assert!(w.leveling().shown_cells().is_empty());
}

/// Swapping in a loaded game on the one world: the old game's timers go
/// out, the loaded one's come in, and a cell shown from the old game is
/// not counted as left by the loaded one when the arrival unloads it.
#[test]
fn a_loaded_game_takes_the_worlds_timers_and_not_the_old_games_cells() {
    use sky_world::leveling::CellLeft;
    use std::collections::BTreeMap;
    let w = world();
    let mut h = host(&w);
    let mut s = scene();
    let data = inn(&w);
    h.cell_loaded_in(CellKey::Interior, Some(data.cell), data.refs.clone());
    settle(&mut h, &mut s, Vec3::ZERO);
    assert_eq!(w.leveling().shown_cells(), [gid(fx::INN)]);

    // The loaded game, restored while the old one runs: it left the town.
    let mut loaded = Runtime::new(
        Arc::clone(&w),
        MemorySource::default(),
        GameLog::new(None).expect("log"),
    );
    loaded.start_new_game().expect("startup");
    let mut snap = loaded.snapshot();
    snap.resets.left = vec![(gid(fx::TOWN_CELL), 5.0, false)];
    loaded.restore(&snap);
    assert_eq!(
        w.leveling().shown_cells(),
        [gid(fx::INN)],
        "still the old game"
    );
    assert!(w.leveling().cells().is_empty());

    // Another space: the cells on screen stay until the arrival.
    assert!(h.load_runtime(loaded, None, false).is_some());
    assert!(w.leveling().shown_cells().is_empty());
    assert_eq!(
        w.leveling().cells(),
        BTreeMap::from([(
            gid(fx::TOWN_CELL),
            CellLeft {
                hours: 5.0,
                cleared: false
            }
        )])
    );
    h.cell_unloaded(CellKey::Interior);
    assert!(
        !w.leveling().cells().contains_key(&gid(fx::INN)),
        "the loaded game never visited it"
    );
}

/// Assembling a cell the player left long enough ago resets it first,
/// before anything in it is made: interiors and grid cells alike.
#[test]
fn assembling_a_due_cell_resets_it() {
    use sky_world::leveling::CellLeft;
    use std::collections::BTreeMap;
    let w = world();
    let left = |c: u32| {
        (
            gid(c),
            CellLeft {
                hours: 0.0,
                cleared: false,
            },
        )
    };
    w.leveling().restore_cells(
        BTreeMap::from([left(fx::INN), left(fx::TOWN_CELL)]),
        BTreeMap::new(),
    );
    // 239 hours (iHoursToRespawnCell is 240 unless the load order says
    // otherwise): not due.
    w.leveling().set_clock(239.0);
    inn(&w);
    assert!(w.leveling().take_resets().cells.is_empty());
    w.leveling().set_clock(240.0);
    inn(&w);
    assert_eq!(w.leveling().take_resets().cells, [gid(fx::INN)]);
    sky_game::exterior::load_cell(&w, gid(fx::TOWN), fx::TOWN_GRID.0, fx::TOWN_GRID.1)
        .expect("town cell");
    assert_eq!(w.leveling().take_resets().cells, [gid(fx::TOWN_CELL)]);
}
