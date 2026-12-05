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
use sky_game::scripts::{CellKey, FrameInput, HostConfig, ScriptHost};
use sky_game::setup::{InteriorData, assemble_interior};
use sky_game::sink::RecordingScene;
use sky_game::sky::SkyClock;
use sky_game::travel::{SpaceKey, Travel, TravelConfig, Trip};
use sky_game::water::WaterOptions;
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
    let past = Vec3::new(50.0, 150.0, 0.0);
    let dir = (Vec3::new(200.0, 0.0, 0.0) - past).normalize();
    assert_eq!(
        h.pick(past, dir, &s).map(|p| p.0),
        Some(gid(fx::INN_SWING_DOOR))
    );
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
    let w = world();
    let data = inn(&w);
    let mut h = host(&w);
    let mut s = scene();
    let mut t = Travel::in_interior(Arc::clone(&w), cfg(prefetch), data);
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
fn the_crosshair_prompt_names_the_destination_and_the_lock() {
    let (w, h, s, _) = inn_host();
    let names = sky_game::names::Names::default();
    let cellar = h.prompt(Vec3::new(0.0, 200.0, 0.0), Vec3::Y, &s, &w, &names);
    assert_eq!(
        cellar,
        Some((
            gid(fx::INN_CELLAR_DOOR),
            "Open Cellar (Locked: Adept)".to_owned()
        ))
    );
    let front = h.prompt(Vec3::new(-100.0, 0.0, 0.0), Vec3::X, &s, &w, &names);
    assert_eq!(front.map(|p| p.1).as_deref(), Some("Open Town"));
    let chest = h.prompt(Vec3::new(0.0, -100.0, 0.0), -Vec3::Y, &s, &w, &names);
    assert_eq!(chest.map(|p| p.1).as_deref(), Some("Search Chest"));
}
