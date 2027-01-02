//! The AI tick on a synthetic world: an innkeeper's day over game hours,
//! with and without a physics floor.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use glam::{Vec2, Vec3};
use sky_ai::furniture::Seat;
use sky_ai::navmesh::{Edge, NavMeshData, NavTri, NavWorld};
use sky_ai::{
    ACTIVATE_REACH, Activity, ActorSpec, Ai, AiConfig, AiEvent, AiHost, Frame, GameTime, Location,
    Package, PackageLocation, ProcedureKind, package::Target,
};
use sky_loadorder::GlobalFormId;
use sky_physics::{CollisionWorld, Gait, LayerMask, MoveInput, Player, PlayerConfig};
use sky_records::package::PackageSchedule;

pub(crate) fn gid(n: u32) -> GlobalFormId {
    GlobalFormId::new(0, n)
}

/// A 3000 × 3000 floor at z = 0 in 100-unit cells.
pub(crate) fn floor_nav() -> NavWorld {
    floor_nav_with(|_, _| false)
}

/// [`floor_nav`] without the cells `blocked` names (their triangles are
/// degenerate and nothing links to them).
fn floor_nav_with(blocked: impl Fn(u32, u32) -> bool) -> NavWorld {
    let mut w = NavWorld::new();
    w.add(Arc::new(floor_mesh(1, Vec3::ZERO, 30, blocked)));
    w
}

/// An `n` × `n` floor of 100-unit cells from `origin`, without the
/// `blocked` cells.
pub(crate) fn floor_mesh(
    id: u32,
    origin: Vec3,
    n: u32,
    blocked: impl Fn(u32, u32) -> bool,
) -> NavMeshData {
    let mut vertices = Vec::new();
    for y in 0..=n {
        for x in 0..=n {
            vertices.push(origin + Vec3::new(x as f32 * 100.0, y as f32 * 100.0, 0.0));
        }
    }
    let v = |x: u32, y: u32| y * (n + 1) + x;
    let tri = |x: u32, y: u32, k: u32| (y * n + x) * 2 + k;
    let mut triangles = Vec::new();
    for y in 0..n {
        for x in 0..n {
            if blocked(x, y) {
                for _ in 0..2 {
                    triangles.push(NavTri {
                        vertices: [0, 0, 0],
                        edges: [Edge::None, Edge::None, Edge::None],
                        flags: 0,
                    });
                }
                continue;
            }
            // First: (x,y)-(x+1,y)-(x+1,y+1): south, east, diagonal.
            let south = if y > 0 && !blocked(x, y - 1) {
                Edge::Local(tri(x, y - 1, 1))
            } else {
                Edge::None
            };
            let east = if x + 1 < n && !blocked(x + 1, y) {
                Edge::Local(tri(x + 1, y, 1))
            } else {
                Edge::None
            };
            triangles.push(NavTri {
                vertices: [v(x, y), v(x + 1, y), v(x + 1, y + 1)],
                edges: [south, east, Edge::Local(tri(x, y, 1))],
                flags: 0,
            });
            // Second: (x,y)-(x+1,y+1)-(x,y+1): diagonal, north, west.
            let north = if y + 1 < n && !blocked(x, y + 1) {
                Edge::Local(tri(x, y + 1, 0))
            } else {
                Edge::None
            };
            let west = if x > 0 && !blocked(x - 1, y) {
                Edge::Local(tri(x - 1, y, 0))
            } else {
                Edge::None
            };
            triangles.push(NavTri {
                vertices: [v(x, y), v(x + 1, y + 1), v(x, y + 1)],
                edges: [Edge::Local(tri(x, y, 0)), north, west],
                flags: 0,
            });
        }
    }
    NavMeshData {
        room: None,
        id: gid(id),
        vertices,
        triangles,
        doors: Vec::new(),
    }
}

pub(crate) const BAR: u32 = 0x100;
const BED: u32 = 0x101;

struct Host {
    refs: HashMap<GlobalFormId, Vec3>,
}

impl AiHost for Host {
    fn conditions_pass(&mut self, _: GlobalFormId, _: &Package) -> bool {
        true
    }
    fn position_of(&mut self, r: GlobalFormId) -> Option<Vec3> {
        self.refs.get(&r).copied()
    }
    fn linked_reference(
        &mut self,
        _: GlobalFormId,
        _: Option<GlobalFormId>,
    ) -> Option<GlobalFormId> {
        None
    }
}

pub(crate) fn schedule(hour: i8, duration: i32) -> PackageSchedule {
    PackageSchedule {
        month: -1,
        day_of_week: -1,
        date: 0,
        hour,
        minute: -1,
        unused: [0; 3],
        duration,
    }
}

/// Sleep in bed 22x8, sandbox at the bar the rest of the time.
fn innkeeper() -> Vec<Package> {
    vec![
        Package {
            id: gid(0x200),
            edid: "InnkeeperSleep22x8".into(),
            procedure: ProcedureKind::Sleep,
            schedule: schedule(22, 8 * 60),
            conditions: Vec::new(),
            location: Some(PackageLocation {
                place: Location::NearReference(gid(BED)),
                radius: 0.0,
            }),
            target: None,
            gait: Gait::Walk,
            allow: Default::default(),
            tree: None,
            ignore_combat: false,
            weapon_drawn: false,
            combat_style: None,
            default_list: false,
            greet: None,
            act: None,
        },
        Package {
            id: gid(0x201),
            edid: "InnkeeperSandboxBar".into(),
            procedure: ProcedureKind::Sandbox,
            schedule: schedule(-1, 0),
            conditions: Vec::new(),
            location: Some(PackageLocation {
                place: Location::NearReference(gid(BAR)),
                radius: 300.0,
            }),
            target: None,
            gait: Gait::Walk,
            allow: Default::default(),
            tree: None,
            ignore_combat: false,
            weapon_drawn: false,
            combat_style: None,
            default_list: false,
            greet: None,
            act: None,
        },
    ]
}

struct Run {
    /// (game hour, package edid, activity, feet) once per game hour.
    hourly: Vec<(u32, String, Option<Activity>, Vec3)>,
    events: Vec<AiEvent>,
    lowest_z: f32,
}

/// Runs the AI from game hour `start` for `hours`, 60 ticks a real second
/// at `time_scale` game seconds per real second.
fn run(
    ai: &mut Ai,
    nav: &NavWorld,
    mut collision: Option<&mut CollisionWorld>,
    start: f64,
    hours: f64,
    time_scale: f64,
) -> Run {
    let mut host = Host {
        refs: HashMap::from([
            (gid(BAR), Vec3::new(2400.0, 2400.0, 0.0)),
            (gid(BED), Vec3::new(400.0, 600.0, 0.0)),
        ]),
    };
    let dt = 1.0f32 / 60.0;
    let ticks = (hours * 3600.0 / time_scale / f64::from(dt)) as usize;
    let mut out = Run {
        hourly: Vec::new(),
        events: Vec::new(),
        lowest_z: f32::MAX,
    };
    let ready = |_: Vec3| true;
    let mut last_hour = u32::MAX;
    for k in 0..ticks {
        let days = (start + k as f64 * f64::from(dt) * time_scale / 3600.0) / 24.0;
        let time = GameTime::from_days_since_start(days);
        let (ev, _) = ai.tick(
            Frame {
                dt,
                time,
                nav,
                collision: collision.as_deref_mut(),
                player: Vec3::new(1500.0, 1500.0, 0.0),
                ground_ready: &ready,
            },
            &mut host,
        );
        out.events.extend(ev);
        let a = &ai.actors()[0];
        out.lowest_z = out.lowest_z.min(a.feet().z);
        let h = time.hour as u32;
        if h != last_hour {
            last_hour = h;
            out.hourly.push((
                h,
                a.package().map(|p| p.edid.clone()).unwrap_or_default(),
                a.activity(),
                a.feet(),
            ));
        }
    }
    out
}

pub(crate) fn spec(feet: Vec3) -> ActorSpec {
    ActorSpec {
        reference: gid(0x50),
        packages: innkeeper(),
        feet,
        yaw: 0.0,
        editor_cell: None,
        cell: None,
        capsule: PlayerConfig::default(),
        modes: Default::default(),
    }
}

fn check_day(r: &Run) {
    let bar = Vec3::new(2400.0, 2400.0, 0.0);
    let bed = Vec3::new(400.0, 600.0, 0.0);
    for (h, edid, act, feet) in &r.hourly {
        eprintln!("{h:02}:00 {edid} {act:?} at {feet:.0?}");
    }
    // Late in the sandbox hours the innkeeper is at the bar.
    for (h, edid, _, feet) in r.hourly.iter().filter(|(h, ..)| (12..=21).contains(h)) {
        assert_eq!(edid, "InnkeeperSandboxBar", "hour {h}");
        assert!(
            feet.truncate().distance(bar.truncate()) <= 300.0 + 64.0,
            "hour {h}: {feet:?}"
        );
    }
    // Asleep in bed in the small hours.
    for (h, edid, act, feet) in r.hourly.iter().filter(|(h, ..)| (1..=5).contains(h)) {
        assert_eq!(edid, "InnkeeperSleep22x8", "hour {h}");
        assert_eq!(*act, Some(Activity::Sleeping), "hour {h}");
        assert!(
            feet.truncate().distance(bed.truncate()) <= 64.0,
            "hour {h}: {feet:?}"
        );
    }
    // Start of the sandbox, then at 22:00 end/change/start to sleep, and
    // back at 06:00.
    let starts: Vec<_> = r
        .events
        .iter()
        .filter_map(|e| match e {
            AiEvent::Start { package, .. } => Some(package.local_id()),
            _ => None,
        })
        .collect();
    assert_eq!(starts, vec![0x201, 0x200, 0x201], "{:?}", r.events);
    assert!(matches!(r.events[1], AiEvent::End { package, .. } if package == gid(0x201)));
    assert!(matches!(r.events[2], AiEvent::Change { package, .. } if package == gid(0x201)));
}

#[test]
fn innkeeper_keeps_bar_hours_and_sleeps_at_night_on_the_navmesh() {
    let nav = floor_nav();
    let mut ai = Ai::new(AiConfig::default());
    ai.add(spec(Vec3::new(1500.0, 1500.0, 0.0)));
    // 10:00 to 08:00 the next day at time scale 120 (a game hour is 30
    // real seconds).
    let r = run(&mut ai, &nav, None, 10.0, 22.0, 120.0);
    check_day(&r);
    assert!(r.lowest_z >= -1.0, "stays on the floor: {}", r.lowest_z);
    let a = &ai.actors()[0];
    assert!(a.stats.walked > 3000.0, "walked {}", a.stats.walked);
    assert_eq!(a.stats.rescues, 0);
}

#[test]
fn innkeeper_walks_a_capsule_over_a_physics_floor() {
    let nav = floor_nav();
    let source: sky_physics::ModelSource = Arc::new(|p: &str| Err(format!("{p}: no files")));
    let mut world = CollisionWorld::new(source, 1, LayerMask::CHARACTER_DEFAULT);
    // A 100 m slab under the navmesh, its top at z = 0.
    world.insert_shape(
        rapier3d::prelude::SharedShape::cuboid(50.0, 50.0, 0.5),
        Vec3::new(1500.0, 1500.0, -sky_physics::units::to_game(0.5)),
    );
    assert!(world.settle(std::time::Duration::from_secs(5)));
    let mut ai = Ai::new(AiConfig::default());
    ai.add(spec(Vec3::new(1500.0, 1500.0, 0.0)));
    let r = run(&mut ai, &nav, Some(&mut world), 10.0, 22.0, 120.0);
    check_day(&r);
    let a = &ai.actors()[0];
    assert!(a.has_capsule());
    assert!(r.lowest_z > -5.0, "the capsule never sinks: {}", r.lowest_z);
    assert_eq!(a.stats.rescues, 0);
    // Walking pace: the blend reached the walk clip.
    assert!(a.stats.walked > 3000.0);
}

#[test]
fn a_tick_says_what_share_of_it_moved_bodies() {
    let nav = floor_nav();
    let mut ai = Ai::new(AiConfig::default());
    ai.add(spec(Vec3::new(1500.0, 1500.0, 0.0)));
    let mut host = Host {
        refs: HashMap::from([(gid(BAR), Vec3::new(2400.0, 2400.0, 0.0))]),
    };
    let ready = |_: Vec3| true;
    let mut walking = std::time::Duration::ZERO;
    for _ in 0..600 {
        let frame = Frame {
            dt: 1.0 / 60.0,
            time: GameTime::from_days_since_start(0.5),
            nav: &nav,
            collision: None,
            player: Vec3::new(1600.0, 1600.0, 0.0),
            ground_ready: &ready,
        };
        let (_, s) = ai.tick(frame, &mut host);
        assert!(s.walking <= s.time, "{s:?}");
        walking += s.walking;
    }
    assert!(ai.actors()[0].stats.walked > 100.0);
    assert!(walking > std::time::Duration::ZERO);
}

#[test]
fn far_actors_tick_less_often_and_the_budget_defers() {
    let nav = floor_nav();
    let mut ai = Ai::new(AiConfig {
        full_radius: 100.0,
        ..AiConfig::default()
    });
    for i in 0..8 {
        let mut s = spec(Vec3::new(500.0 + i as f32 * 100.0, 500.0, 0.0));
        s.reference = gid(0x60 + i);
        ai.add(s);
    }
    let mut host = Host {
        refs: HashMap::from([(gid(BAR), Vec3::new(2400.0, 2400.0, 0.0))]),
    };
    let ready = |_: Vec3| true;
    let time = GameTime::from_days_since_start(0.5);
    let frame = |nav| Frame {
        dt: 1.0 / 60.0,
        time,
        nav,
        collision: None,
        player: Vec3::new(2900.0, 2900.0, 0.0),
        ground_ready: &ready,
    };
    let (_, s) = ai.tick(frame(&nav), &mut host);
    assert_eq!(s.full, 0);
    assert!(
        s.far >= 1 && s.far <= 3,
        "a quarter of the far actors: {s:?}"
    );
    assert_eq!(s.far + s.deferred, 8);
    // A zero budget starts nobody.
    ai.config.budget = std::time::Duration::ZERO;
    let (_, s) = ai.tick(frame(&nav), &mut host);
    assert_eq!(s.deferred, 8);
    // Those whose turn it was stay owed: with the budget back they run,
    // beside those whose turn it is, and are not left for their next.
    ai.config.budget = std::time::Duration::from_secs(3600);
    let (_, s) = ai.tick(frame(&nav), &mut host);
    assert_eq!(s.far, 4, "two owed, two in turn: {s:?}");
}

#[test]
fn an_actor_placed_far_above_the_navmesh_stays_put() {
    let nav = floor_nav();
    let mut ai = Ai::new(AiConfig::default());
    // On a ledge 300 units over the floor, with no navmesh of its own.
    ai.add(spec(Vec3::new(1500.0, 1500.0, 300.0)));
    let r = run(&mut ai, &nav, None, 10.0, 0.5, 120.0);
    assert_eq!(r.lowest_z, 300.0, "never dropped to the floor");
    let a = &ai.actors()[0];
    assert_eq!(a.stats.walked, 0.0);
    assert_eq!(a.stats.rescues, 0);
}

#[test]
fn a_navmesh_only_actor_walks_around_a_wall_without_stalling_on_its_corners() {
    // A wall from x 1000 to 2000, y 500 to 2500.
    let nav = floor_nav_with(|x, y| (10..20).contains(&x) && (5..25).contains(&y));
    let mut ai = Ai::new(AiConfig::default());
    let mut s = spec(Vec3::new(500.0, 1500.0, 0.0));
    s.packages = vec![Package {
        id: gid(0x202),
        edid: "TravelToBar".into(),
        procedure: ProcedureKind::Travel,
        schedule: schedule(-1, 0),
        conditions: Vec::new(),
        location: Some(PackageLocation {
            place: Location::NearReference(gid(BAR)),
            radius: 0.0,
        }),
        target: None,
        gait: Gait::Walk,
        allow: Default::default(),
        tree: None,
        ignore_combat: false,
        weapon_drawn: false,
        combat_style: None,
        default_list: false,
        greet: None,
        act: None,
    }];
    ai.add(s);
    // The bar is behind the wall; a game hour is plenty at time scale 20.
    let mut host = Host {
        refs: HashMap::from([(gid(BAR), Vec3::new(2500.0, 1500.0, 0.0))]),
    };
    let ready = |_: Vec3| true;
    for k in 0..60 * 120 {
        let time =
            GameTime::from_days_since_start((10.0 + f64::from(k) / 60.0 * 20.0 / 3600.0) / 24.0);
        ai.tick(
            Frame {
                dt: 1.0 / 60.0,
                time,
                nav: &nav,
                collision: None,
                player: Vec3::new(500.0, 1500.0, 0.0),
                ground_ready: &ready,
            },
            &mut host,
        );
    }
    let a = &ai.actors()[0];
    assert!(
        a.feet()
            .truncate()
            .distance(glam::Vec2::new(2500.0, 1500.0))
            <= 64.0,
        "stalled at {:?}",
        a.feet()
    );
    // Around a corner of the wall: about 1118 + 1000 + 1118.
    assert!(a.stats.walked < 3600.0, "walked {}", a.stats.walked);
    assert_eq!(a.stats.path_failures, 0);
}

#[test]
fn a_search_for_an_unreachable_goal_over_45k_triangles_is_spread_over_frames() {
    // 150 × 150 cells (45 000 triangles), and an island with the goal on
    // it that nothing links to.
    let mut nav = NavWorld::new();
    nav.add(Arc::new(floor_mesh(1, Vec3::ZERO, 150, |_, _| false)));
    nav.add(Arc::new(floor_mesh(
        2,
        Vec3::new(40_000.0, 0.0, 0.0),
        2,
        |_, _| false,
    )));
    assert_eq!(nav.triangle_count(), 45_008);
    let config = AiConfig {
        path_limits: sky_ai::navmesh::PathLimits { max_nodes: 100_000 },
        ..AiConfig::default()
    };
    let per_tick = config.path_nodes_per_tick;
    let mut ai = Ai::new(config);
    let mut s = spec(Vec3::new(50.0, 50.0, 0.0));
    s.packages = vec![Package {
        id: gid(0x203),
        edid: "TravelToIsland".into(),
        procedure: ProcedureKind::Travel,
        schedule: schedule(-1, 0),
        conditions: Vec::new(),
        location: Some(PackageLocation {
            place: Location::NearReference(gid(BAR)),
            radius: 0.0,
        }),
        target: None,
        gait: Gait::Walk,
        allow: Default::default(),
        tree: None,
        ignore_combat: false,
        weapon_drawn: false,
        combat_style: None,
        default_list: false,
        greet: None,
        act: None,
    }];
    ai.add(s);
    let mut host = Host {
        refs: HashMap::from([(gid(BAR), Vec3::new(40_100.0, 100.0, 0.0))]),
    };
    let ready = |_: Vec3| true;
    let time = GameTime::from_days_since_start(0.5);
    let mut ticks = 0;
    while ai.actors()[0].stats.path_failures == 0 {
        let (_, stats) = ai.tick(
            Frame {
                dt: 1.0 / 60.0,
                time,
                nav: &nav,
                collision: None,
                player: Vec3::new(50.0, 50.0, 0.0),
                ground_ready: &ready,
            },
            &mut host,
        );
        assert!(
            stats.path_nodes <= per_tick,
            "tick {ticks} expanded {}",
            stats.path_nodes
        );
        ticks += 1;
        assert!(ticks < 100, "the search never ended");
    }
    // The whole floor, a slice a frame.
    assert!(ticks > 45_000 / per_tick, "{ticks} ticks");
    let a = &ai.actors()[0];
    assert_eq!(a.stats.walked, 0.0, "stood while searching");
}

/// A host for which the bed is in another space: the way to it is a
/// door at [`DOOR`], and the way into cell 0x77 a door at [`CELL_DOOR`].
struct ElsewhereHost {
    inner: Host,
}

const DOOR: Vec3 = Vec3::new(2000.0, 500.0, 0.0);
const CELL_DOOR: Vec3 = Vec3::new(300.0, 2500.0, 0.0);

impl AiHost for ElsewhereHost {
    fn conditions_pass(&mut self, a: GlobalFormId, p: &Package) -> bool {
        self.inner.conditions_pass(a, p)
    }
    fn position_of(&mut self, r: GlobalFormId) -> Option<Vec3> {
        self.inner.position_of(r)
    }
    fn linked_reference(
        &mut self,
        a: GlobalFormId,
        k: Option<GlobalFormId>,
    ) -> Option<GlobalFormId> {
        self.inner.linked_reference(a, k)
    }
    fn way_to(&mut self, actor: GlobalFormId, reference: GlobalFormId) -> Option<Vec3> {
        assert_eq!(actor, gid(0x50));
        if reference == gid(BED) {
            Some(DOOR)
        } else {
            self.position_of(reference)
        }
    }
    fn way_into(&mut self, _: GlobalFormId, cell: GlobalFormId) -> Option<Vec3> {
        (cell == gid(0x77)).then_some(CELL_DOOR)
    }
}

#[test]
fn a_place_in_another_space_is_reached_through_the_way_the_host_gives() {
    let nav = floor_nav();
    let ready = |_: Vec3| true;
    let mut ai = Ai::new(AiConfig::default());
    let mut s = spec(Vec3::new(1500.0, 1500.0, 0.0));
    s.packages.insert(
        1,
        Package {
            id: gid(0x202),
            edid: "SleepInAnotherCell".into(),
            procedure: ProcedureKind::Sleep,
            schedule: schedule(22, 8 * 60),
            conditions: Vec::new(),
            location: Some(PackageLocation {
                place: Location::InCell(gid(0x77)),
                radius: 0.0,
            }),
            target: None,
            gait: Gait::Walk,
            allow: Default::default(),
            tree: None,
            ignore_combat: false,
            weapon_drawn: false,
            combat_style: None,
            default_list: false,
            greet: None,
            act: None,
        },
    );
    // The bed package first: at 23:00 the actor heads for the door.
    ai.add(s.clone());
    let mut host = ElsewhereHost {
        inner: Host {
            refs: HashMap::from([(gid(BED), Vec3::new(400.0, 600.0, 0.0))]),
        },
    };
    let night = GameTime::from_days_since_start(23.0 / 24.0);
    let frame = |nav| Frame {
        dt: 1.0 / 60.0,
        time: night,
        nav,
        collision: None,
        player: Vec3::new(1500.0, 1500.0, 0.0),
        ground_ready: &ready,
    };
    for _ in 0..60 * 30 {
        ai.tick(frame(&nav), &mut host);
    }
    let a = &ai.actors()[0];
    assert_eq!(a.centre(), Some(DOOR));
    assert!(a.feet().distance(DOOR) < 64.0, "{:?}", a.feet());
    // Without the bed package: into cell 0x77 through its door.
    s.packages.remove(0);
    ai.add(s);
    for _ in 0..60 * 30 {
        ai.tick(frame(&nav), &mut host);
    }
    let a = &ai.actors()[0];
    assert_eq!(a.centre(), Some(CELL_DOOR));
    assert!(a.feet().distance(CELL_DOOR) < 64.0, "{:?}", a.feet());
}

/// A walk the game asks for ([`Ai::detour`]) ends without the procedure
/// taking its arrival for its own: an actor bound for a chair far off
/// does not sit down where the detour ends, it walks on to the chair.
#[test]
fn a_detour_s_arrival_is_not_the_procedure_s() {
    use sky_ai::furniture::{Furniture, Marker, MarkerUse, Side};
    let nav = floor_nav();
    let ready = |_: Vec3| true;
    let mut ai = Ai::new(AiConfig::default());
    let chair = Vec3::new(2400.0, 2400.0, 0.0);
    ai.furniture.set_cell(
        gid(0x10),
        vec![Furniture {
            reference: gid(0x300),
            markers: vec![Marker::new(chair, 0.0, MarkerUse::Sit, Side::Front)],
            bedroll: false,
            perch: false,
            keywords: Vec::new(),
            wait: 0.0,
            list: None,
        }],
    );
    let mut s = spec(Vec3::new(1500.0, 1500.0, 0.0));
    s.packages = vec![Package {
        id: gid(0x203),
        edid: "SitAtTheBar".into(),
        procedure: ProcedureKind::Sit,
        schedule: schedule(-1, 0),
        conditions: Vec::new(),
        location: Some(PackageLocation {
            place: Location::NearReference(gid(BAR)),
            radius: 300.0,
        }),
        target: None,
        gait: Gait::Walk,
        allow: Default::default(),
        tree: None,
        ignore_combat: false,
        weapon_drawn: false,
        combat_style: None,
        default_list: false,
        greet: None,
        act: None,
    }];
    ai.add(s);
    let mut host = Host {
        refs: HashMap::from([(gid(BAR), chair)]),
    };
    let noon = GameTime::from_days_since_start(0.5);
    let mut tick = |ai: &mut Ai| {
        ai.tick(
            Frame {
                dt: 1.0 / 60.0,
                time: noon,
                nav: &nav,
                collision: None,
                player: Vec3::new(1500.0, 1500.0, 0.0),
                ground_ready: &ready,
            },
            &mut host,
        );
    };
    for _ in 0..30 {
        tick(&mut ai);
    }
    let aside = Vec3::new(1300.0, 1500.0, 0.0);
    ai.detour(gid(0x50), Some(aside));
    let mut ticks = 0;
    while ai.on_detour(gid(0x50)) {
        tick(&mut ai);
        ticks += 1;
        assert!(ticks < 60 * 20, "the detour never ended");
    }
    for _ in 0..5 {
        tick(&mut ai);
    }
    let a = &ai.actors()[0];
    assert!(a.using().is_none(), "sat down at the detour's end");
    assert!(a.feet().distance(aside) < 200.0, "{:?}", a.feet());
    for _ in 0..60 * 60 {
        tick(&mut ai);
    }
    let a = &ai.actors()[0];
    assert!(
        a.using().is_some(),
        "never reached the chair: {:?}",
        a.feet()
    );
}

/// A combat order replaces the procedure: the actor runs at its foe,
/// faces it, and goes back to its package once combat ends.
#[test]
fn combat_orders_override_the_procedure() {
    use sky_ai::Order;
    let nav = floor_nav();
    let ready = |_: Vec3| true;
    let mut ai = Ai::new(AiConfig::default());
    let start = Vec3::new(1500.0, 1500.0, 0.0);
    ai.add(spec(start));
    let mut host = Host {
        refs: HashMap::new(),
    };
    let noon = GameTime::from_days_since_start(0.5);
    let mut tick = |ai: &mut Ai| {
        ai.tick(
            Frame {
                dt: 1.0 / 60.0,
                time: noon,
                nav: &nav,
                collision: None,
                player: start,
                ground_ready: &ready,
            },
            &mut host,
        );
    };
    let foe = Vec3::new(2000.0, 1500.0, 0.0);
    ai.set_combat(
        gid(0x50),
        Some(Order::Go {
            goal: foe,
            gait: Gait::Run,
            tolerance: 100.0,
            face: None,
        }),
    );
    assert!(ai.combat(gid(0x50)).is_some());
    for _ in 0..60 * 5 {
        tick(&mut ai);
    }
    let a = &ai.actors()[0];
    assert!(a.feet().distance(foe) < 160.0, "{:?}", a.feet());
    // Facing: turns in place toward the foe behind it.
    let behind = std::f32::consts::PI;
    ai.set_combat(gid(0x50), Some(Order::Face(behind)));
    let at = ai.actors()[0].feet();
    for _ in 0..60 * 3 {
        tick(&mut ai);
    }
    let a = &ai.actors()[0];
    assert!(a.feet().distance(at) < 1.0, "stood still");
    assert!((a.yaw().abs() - behind).abs() < 0.05, "{}", a.yaw());
    ai.set_combat(gid(0x50), None);
    assert!(ai.combat(gid(0x50)).is_none());
}

/// Root motion (an attack's lunge) moves a fighting actor that stands
/// facing its foe, once, without changing its order.
#[test]
fn a_shove_moves_a_standing_fighter_once() {
    use sky_ai::Order;
    let nav = floor_nav();
    let ready = |_: Vec3| true;
    let mut ai = Ai::new(AiConfig::default());
    let start = Vec3::new(1500.0, 1500.0, 0.0);
    ai.add(spec(start));
    let mut host = Host {
        refs: HashMap::new(),
    };
    let noon = GameTime::from_days_since_start(0.5);
    let mut tick = |ai: &mut Ai| {
        ai.tick(
            Frame {
                dt: 1.0 / 60.0,
                time: noon,
                nav: &nav,
                collision: None,
                player: start,
                ground_ready: &ready,
            },
            &mut host,
        );
    };
    ai.set_combat(gid(0x50), Some(Order::Face(0.0)));
    for _ in 0..30 {
        tick(&mut ai);
    }
    let at = ai.actors()[0].feet();
    ai.shove(gid(0x50), Vec3::new(30.0, 0.0, 50.0));
    tick(&mut ai);
    let moved = ai.actors()[0].feet() - at;
    assert!(
        (moved - Vec3::new(30.0, 0.0, 0.0)).length() < 0.5,
        "{moved:?}"
    );
    for _ in 0..30 {
        tick(&mut ai);
    }
    assert!(
        (ai.actors()[0].feet() - at - moved).length() < 0.5,
        "applied once"
    );
    assert_eq!(ai.combat(gid(0x50)), Some(Order::Face(0.0)));
}

/// An actor the game holds (getting up from a chair, say) stays where it
/// is, and goes on with its procedure once let go.
#[test]
fn a_held_actor_stands_still_until_let_go() {
    use sky_ai::furniture::{Furniture, Marker, MarkerUse, Side};
    let nav = floor_nav();
    let ready = |_: Vec3| true;
    let mut ai = Ai::new(AiConfig::default());
    let chair = Vec3::new(2400.0, 2400.0, 0.0);
    ai.furniture.set_cell(
        gid(0x10),
        vec![Furniture {
            reference: gid(0x300),
            markers: vec![Marker::new(chair, 0.0, MarkerUse::Sit, Side::Front)],
            bedroll: false,
            perch: false,
            keywords: Vec::new(),
            wait: 0.0,
            list: None,
        }],
    );
    let mut s = spec(Vec3::new(1500.0, 1500.0, 0.0));
    s.packages = vec![Package {
        id: gid(0x203),
        edid: "SitAtTheBar".into(),
        procedure: ProcedureKind::Sit,
        schedule: schedule(-1, 0),
        conditions: Vec::new(),
        location: Some(PackageLocation {
            place: Location::NearReference(gid(BAR)),
            radius: 300.0,
        }),
        target: None,
        gait: Gait::Walk,
        allow: Default::default(),
        tree: None,
        ignore_combat: false,
        weapon_drawn: false,
        combat_style: None,
        default_list: false,
        greet: None,
        act: None,
    }];
    ai.add(s);
    let mut host = Host {
        refs: HashMap::from([(gid(BAR), chair)]),
    };
    let noon = GameTime::from_days_since_start(0.5);
    let mut tick = |ai: &mut Ai| {
        ai.tick(
            Frame {
                dt: 1.0 / 60.0,
                time: noon,
                nav: &nav,
                collision: None,
                player: Vec3::new(1500.0, 1500.0, 0.0),
                ground_ready: &ready,
            },
            &mut host,
        );
    };
    let walking = |ai: &Ai| ai.actors()[0].speed() > 20.0;
    let mut ticks = 0;
    while !walking(&ai) {
        tick(&mut ai);
        ticks += 1;
        assert!(ticks < 60 * 10, "never set off");
    }
    ai.hold(gid(0x50), true);
    assert!(ai.is_held(gid(0x50)));
    let at = ai.actors()[0].feet();
    for _ in 0..120 {
        tick(&mut ai);
    }
    assert_eq!(ai.actors()[0].feet(), at, "moved while held");
    ai.hold(gid(0x50), false);
    for _ in 0..60 * 60 {
        tick(&mut ai);
    }
    let a = &ai.actors()[0];
    assert!(
        a.using().is_some(),
        "never reached the chair: {:?}",
        a.feet()
    );
}

/// `Actor.SetRestrained`: it neither walks nor turns, whatever its
/// package or a fight orders, and goes on once let go.
#[test]
fn a_restrained_actor_neither_walks_nor_turns_until_let_go() {
    use sky_ai::Order;
    let nav = floor_nav();
    let ready = |_: Vec3| true;
    let mut ai = Ai::new(AiConfig::default());
    let start = Vec3::new(1500.0, 1500.0, 0.0);
    ai.add(spec(start));
    let mut host = Host {
        refs: HashMap::new(),
    };
    let noon = GameTime::from_days_since_start(0.5);
    let mut ticks = |ai: &mut Ai, n: usize| {
        for _ in 0..n {
            ai.tick(
                Frame {
                    dt: 1.0 / 60.0,
                    time: noon,
                    nav: &nav,
                    collision: None,
                    player: start,
                    ground_ready: &ready,
                },
                &mut host,
            );
        }
    };
    let go = Order::Go {
        goal: Vec3::new(2400.0, 2400.0, 0.0),
        gait: Gait::Walk,
        tolerance: 48.0,
        face: None,
    };
    ai.set_combat(gid(0x50), Some(go));
    ticks(&mut ai, 30);
    let (at, yaw) = (ai.actors()[0].feet(), ai.actors()[0].yaw());
    assert_ne!(at, start, "walks");
    ai.set_restrained(&BTreeSet::from([gid(0x50)]));
    ticks(&mut ai, 120);
    ai.set_combat(gid(0x50), Some(Order::Face(yaw + 2.0)));
    ticks(&mut ai, 60);
    let a = &ai.actors()[0];
    assert_eq!((a.feet(), a.yaw()), (at, yaw), "restrained");
    ai.set_restrained(&BTreeSet::new());
    ai.set_combat(gid(0x50), Some(go));
    ticks(&mut ai, 60);
    assert_ne!(ai.actors()[0].feet(), at, "let go");
}

#[test]
fn an_actor_talking_with_the_player_stands_turns_and_then_goes_on() {
    use sky_ai::furniture::{Furniture, Marker, MarkerUse, Side};
    let nav = floor_nav();
    let ready = |_: Vec3| true;
    let mut ai = Ai::new(AiConfig::default());
    let chair = Vec3::new(2400.0, 2400.0, 0.0);
    ai.furniture.set_cell(
        gid(0x10),
        vec![Furniture {
            reference: gid(0x300),
            markers: vec![Marker::new(chair, 0.0, MarkerUse::Sit, Side::Front)],
            bedroll: false,
            perch: false,
            keywords: Vec::new(),
            wait: 0.0,
            list: None,
        }],
    );
    let mut s = spec(Vec3::new(1500.0, 1500.0, 0.0));
    s.packages = vec![Package {
        id: gid(0x203),
        edid: "SitAtTheBar".into(),
        procedure: ProcedureKind::Sit,
        schedule: schedule(-1, 0),
        conditions: Vec::new(),
        location: Some(PackageLocation {
            place: Location::NearReference(gid(BAR)),
            radius: 300.0,
        }),
        target: None,
        gait: Gait::Walk,
        allow: Default::default(),
        tree: None,
        ignore_combat: false,
        weapon_drawn: false,
        combat_style: None,
        default_list: false,
        greet: None,
        act: None,
    }];
    ai.add(s);
    let mut host = Host {
        refs: HashMap::from([(gid(BAR), chair)]),
    };
    let noon = GameTime::from_days_since_start(0.5);
    let mut tick = |ai: &mut Ai| {
        ai.tick(
            Frame {
                dt: 1.0 / 60.0,
                time: noon,
                nav: &nav,
                collision: None,
                player: Vec3::new(1500.0, 1500.0, 0.0),
                ground_ready: &ready,
            },
            &mut host,
        );
    };
    let walking = |ai: &Ai| ai.actors()[0].speed() > 20.0;
    let mut ticks = 0;
    while !walking(&ai) {
        tick(&mut ai);
        ticks += 1;
        assert!(ticks < 60 * 10, "never set off");
    }
    // Talking: the walk stops, the actor turns to the player's heading
    // (south, -y) and its walk clips wind down.
    let south = -std::f32::consts::FRAC_PI_2;
    ai.talk(gid(0x50), Some(south));
    assert!(ai.is_talking(gid(0x50)));
    for _ in 0..30 {
        tick(&mut ai);
    }
    let at = ai.actors()[0].feet();
    for _ in 0..120 {
        tick(&mut ai);
    }
    assert_eq!(ai.actors()[0].feet(), at, "moved while talking");
    let turned = (ai.actors()[0].yaw() - south.rem_euclid(std::f32::consts::TAU)).abs();
    assert!(turned < 1e-3, "faces {}", ai.actors()[0].yaw());
    assert!(ai.actors()[0].speed() < 1.0, "still walking in place");
    // The package does not run meanwhile (no events), and goes on after.
    ai.talk(gid(0x50), None);
    assert!(!ai.is_talking(gid(0x50)));
    for _ in 0..60 * 60 {
        tick(&mut ai);
    }
    let a = &ai.actors()[0];
    assert!(
        a.using().is_some(),
        "never reached the chair: {:?}",
        a.feet()
    );
}

pub(crate) fn travel_to(place: u32) -> Vec<Package> {
    vec![Package {
        id: gid(0x204),
        edid: "TravelThere".into(),
        procedure: ProcedureKind::Travel,
        schedule: schedule(-1, 0),
        conditions: Vec::new(),
        location: Some(PackageLocation {
            place: Location::NearReference(gid(place)),
            radius: 0.0,
        }),
        target: None,
        gait: Gait::Walk,
        allow: Default::default(),
        tree: None,
        ignore_combat: false,
        weapon_drawn: false,
        combat_style: None,
        default_list: false,
        greet: None,
        act: None,
    }]
}

fn physics_floor() -> CollisionWorld {
    let source: sky_physics::ModelSource = Arc::new(|p: &str| Err(format!("{p}: no files")));
    let mut world = CollisionWorld::new(source, 1, LayerMask::CHARACTER_DEFAULT);
    world.insert_shape(
        rapier3d::prelude::SharedShape::cuboid(50.0, 50.0, 0.5),
        Vec3::new(1500.0, 1500.0, -sky_physics::units::to_game(0.5)),
    );
    assert!(world.settle(std::time::Duration::from_secs(5)));
    world
}

/// A walk whose way is down a ledge: by a capsule near the player, which
/// falls, and by one far off, which has the navmesh only.
#[test]
fn an_actor_jumps_down_a_ledge_on_its_way() {
    // A foot a way out from the top, and one right under it.
    for gap in [60.0, 0.0] {
        jumps_down(gap);
    }
}

fn jumps_down(gap: f32) {
    let nav = crate::navmesh::ledge_world(200.0, gap);
    let goal = Vec3::new(800.0, 130.0, 0.0);
    let source: sky_physics::ModelSource = Arc::new(|p: &str| Err(format!("{p}: no files")));
    let mut world = CollisionWorld::new(source, 1, LayerMask::CHARACTER_DEFAULT);
    for (centre_x, top) in [(200.0, 200.0), (600.0 + gap, 0.0)] {
        use sky_physics::units::{to_game, to_havok};
        world.insert_shape(
            rapier3d::prelude::SharedShape::cuboid(to_havok(200.0), to_havok(300.0), 0.5),
            Vec3::new(centre_x, 200.0, top - to_game(0.5)),
        );
    }
    assert!(world.settle(std::time::Duration::from_secs(5)));
    for mut collision in [Some(&mut world), None] {
        let near = collision.is_some();
        let mut ai = Ai::new(AiConfig::default());
        let mut s = spec(Vec3::new(50.0, 130.0, 200.0));
        s.packages = Vec::new();
        ai.add(s);
        ai.detour(gid(0x50), Some(goal));
        let mut host = Host {
            refs: HashMap::new(),
        };
        let ready = |_: Vec3| true;
        let player = if near { goal } else { Vec3::splat(100_000.0) };
        for _ in 0..60 * 20 {
            ai.tick(
                Frame {
                    dt: 1.0 / 60.0,
                    time: GameTime::from_days_since_start(0.5),
                    nav: &nav,
                    collision: collision.as_deref_mut(),
                    player,
                    ground_ready: &ready,
                },
                &mut host,
            );
        }
        let feet = ai.actors()[0].feet();
        assert!(
            (feet - goal).length() < 64.0,
            "gap {gap}, near {near}: stopped at {feet}"
        );
    }
}

/// The player stands in the way of an actor walking to the bar: the actor
/// goes round (its capsule never enters the player's) and gets there.
/// Two actors walking past each other keep their capsules apart too.
#[test]
fn actors_walk_round_the_player_and_each_other() {
    let nav = floor_nav();
    let mut world = physics_floor();
    let player = Vec3::new(1700.0, 2400.0, 0.0);
    world.set_actor(sky_physics::PLAYER, player, 22.0, 128.0);
    let mut ai = Ai::new(AiConfig::default());
    let mut a = spec(Vec3::new(1000.0, 2400.0, 0.0));
    a.packages = travel_to(BAR);
    let mut b = spec(Vec3::new(2400.0, 2410.0, 0.0));
    b.reference = gid(0x51);
    b.packages = travel_to(BED);
    for s in [&a, &b] {
        world.set_actor(s.reference.0, s.feet, 22.0, 128.0);
    }
    ai.add(a);
    ai.add(b);
    let mut host = Host {
        refs: HashMap::from([
            (gid(BAR), Vec3::new(2400.0, 2400.0, 0.0)),
            (gid(BED), Vec3::new(1000.0, 2400.0, 0.0)),
        ]),
    };
    let ready = |_: Vec3| true;
    let noon = GameTime::from_days_since_start(0.5);
    let (mut near_player, mut near_other) = (f32::MAX, f32::MAX);
    for _ in 0..60 * 40 {
        ai.tick(
            Frame {
                dt: 1.0 / 60.0,
                time: noon,
                nav: &nav,
                collision: Some(&mut world),
                player,
                ground_ready: &ready,
            },
            &mut host,
        );
        let feet: Vec<Vec3> = ai.actors().iter().map(|a| a.feet()).collect();
        near_player = near_player.min((feet[0] - player).truncate().length());
        near_other = near_other.min((feet[0] - feet[1]).truncate().length());
        for (a, f) in ai.actors().iter().zip(&feet) {
            let capsule = world.actor_feet(a.reference.0).expect("capsule");
            assert!((capsule - *f).length() < 1.0, "the capsule follows");
        }
    }
    assert!(
        near_player > 2.0 * 22.0 - 2.0,
        "into the player: {near_player}"
    );
    assert!(
        near_other > 2.0 * 22.0 - 2.0,
        "into each other: {near_other}"
    );
    let arrived = |i: usize, at: Vec3| (ai.actors()[i].feet() - at).truncate().length() < 64.0;
    assert!(
        arrived(0, Vec3::new(2400.0, 2400.0, 0.0)),
        "{:?}",
        ai.actors()[0].feet()
    );
    assert!(
        arrived(1, Vec3::new(1000.0, 2400.0, 0.0)),
        "{:?}",
        ai.actors()[1].feet()
    );
}

/// Two actors meeting head-on in a corridor too narrow to pass (60 units,
/// two radii are 88) do not wedge for good: once stuck they squeeze past
/// each other, and both get where they were going.
#[test]
fn actors_meeting_in_a_narrow_corridor_squeeze_past() {
    let nav = floor_nav();
    let mut world = physics_floor();
    let thick = 0.2;
    for side in [-1.0f32, 1.0] {
        world.insert_shape(
            rapier3d::prelude::SharedShape::cuboid(12.0, thick, 2.0),
            Vec3::new(
                1700.0,
                2400.0 + side * (30.0 + sky_physics::units::to_game(thick)),
                sky_physics::units::to_game(2.0),
            ),
        );
    }
    assert!(world.settle(std::time::Duration::from_secs(5)));
    let mut ai = Ai::new(AiConfig::default());
    let mut a = spec(Vec3::new(1300.0, 2400.0, 0.0));
    a.packages = travel_to(BAR);
    let mut b = spec(Vec3::new(2100.0, 2400.0, 0.0));
    b.reference = gid(0x51);
    b.packages = travel_to(BED);
    for s in [&a, &b] {
        world.set_actor(s.reference.0, s.feet, 22.0, 128.0);
    }
    ai.add(a);
    ai.add(b);
    let mut host = Host {
        refs: HashMap::from([
            (gid(BAR), Vec3::new(2300.0, 2400.0, 0.0)),
            (gid(BED), Vec3::new(1100.0, 2400.0, 0.0)),
        ]),
    };
    let ready = |_: Vec3| true;
    let noon = GameTime::from_days_since_start(0.5);
    // Near (actors near the player move through the collision world).
    let player = Vec3::new(1700.0, 2000.0, 0.0);
    for _ in 0..60 * 40 {
        ai.tick(
            Frame {
                dt: 1.0 / 60.0,
                time: noon,
                nav: &nav,
                collision: Some(&mut world),
                player,
                ground_ready: &ready,
            },
            &mut host,
        );
    }
    let near = |i: usize, at: Vec3| (ai.actors()[i].feet() - at).truncate().length() < 64.0;
    assert!(
        near(0, Vec3::new(2300.0, 2400.0, 0.0)),
        "{:?}",
        ai.actors()[0].feet()
    );
    assert!(
        near(1, Vec3::new(1100.0, 2400.0, 0.0)),
        "{:?}",
        ai.actors()[1].feet()
    );
}

/// Issue #140: a capsule walks up steep stairs (the Bannered Mare's: 21
/// units up every 16 along) to the landing at their top. The navmesh is a
/// ramp over them, as the game's are.
#[test]
fn a_walking_capsule_climbs_steep_stairs() {
    use rapier3d::prelude::SharedShape;
    use sky_physics::units::to_havok;
    const STEPS: u32 = 12;
    const TREAD: f32 = 16.0;
    const RISER: f32 = 21.0;
    let foot = 1000.0;
    let top = STEPS as f32 * RISER;
    let landing = foot + STEPS as f32 * TREAD;
    let mut mesh = floor_mesh(1, Vec3::ZERO, 30, |_, _| false);
    for v in &mut mesh.vertices {
        v.z = ((v.x - foot) / TREAD * RISER).clamp(0.0, top);
    }
    let mut nav = NavWorld::new();
    nav.add(Arc::new(mesh));
    let source: sky_physics::ModelSource = Arc::new(|p: &str| Err(format!("{p}: no files")));
    let mut world = CollisionWorld::new(source, 1, LayerMask::CHARACTER_DEFAULT);
    let block = |w: &mut CollisionWorld, x0: f32, x1: f32, z1: f32| {
        let (half_x, half_z) = ((x1 - x0) / 2.0, z1 / 2.0 + 50.0);
        w.insert_shape(
            SharedShape::cuboid(to_havok(half_x), to_havok(300.0), to_havok(half_z)),
            Vec3::new(x0 + half_x, 1500.0, z1 - half_z),
        );
    };
    block(&mut world, 0.0, foot, 0.0);
    for i in 0..STEPS {
        let x = foot + i as f32 * TREAD;
        block(&mut world, x, x + TREAD, (i + 1) as f32 * RISER);
    }
    block(&mut world, landing, 3000.0, top);
    assert!(world.settle(std::time::Duration::from_secs(5)));
    let mut ai = Ai::new(AiConfig::default());
    let mut s = spec(Vec3::new(800.0, 1500.0, 0.0));
    s.packages = Vec::new();
    ai.add(s);
    let goal = Vec3::new(landing + 300.0, 1500.0, top);
    ai.detour(gid(0x50), Some(goal));
    let ready = |_: Vec3| true;
    let mut host = Host {
        refs: HashMap::new(),
    };
    for _ in 0..60 * 30 {
        ai.tick(
            Frame {
                dt: 1.0 / 60.0,
                time: GameTime::from_days_since_start(0.5),
                nav: &nav,
                collision: Some(&mut world),
                player: Vec3::new(1000.0, 1500.0, 0.0),
                ground_ready: &ready,
            },
            &mut host,
        );
        if !ai.on_detour(gid(0x50)) {
            break;
        }
    }
    let a = &ai.actors()[0];
    assert!(a.has_capsule());
    assert!(
        a.feet().distance(goal) < 64.0,
        "stopped on the stairs at {}",
        a.feet()
    );
}

/// The bar chair and a package that sits on it, for the memory tests.
pub(crate) fn chair_ai() -> (Ai, ActorSpec, Vec3) {
    use sky_ai::furniture::{Furniture, Marker, MarkerUse, Side};
    let mut ai = Ai::new(AiConfig::default());
    let chair = Vec3::new(2400.0, 2400.0, 0.0);
    ai.furniture.set_cell(
        gid(0x10),
        vec![Furniture {
            reference: gid(0x300),
            markers: vec![Marker::new(chair, 0.0, MarkerUse::Sit, Side::Front)],
            bedroll: false,
            perch: false,
            keywords: Vec::new(),
            wait: 0.0,
            list: None,
        }],
    );
    let mut s = spec(Vec3::new(1500.0, 1500.0, 0.0));
    s.packages = vec![
        Package {
            id: gid(0x203),
            edid: "SitAtTheBar".into(),
            procedure: ProcedureKind::Sit,
            schedule: schedule(-1, 0),
            conditions: Vec::new(),
            location: Some(PackageLocation {
                place: Location::NearReference(gid(BAR)),
                radius: 300.0,
            }),
            target: None,
            gait: Gait::Walk,
            allow: Default::default(),
            tree: None,
            ignore_combat: false,
            weapon_drawn: false,
            combat_style: None,
            default_list: false,
            greet: None,
            act: None,
        },
        innkeeper().remove(1),
    ];
    (ai, s, chair)
}

/// A fight that got it off its chair leaves it where it ends: it walks back.
#[test]
fn after_a_fight_a_seated_actor_walks_back_to_its_seat() {
    use sky_ai::Order;
    let nav = floor_nav();
    let (mut ai, s, chair) = chair_ai();
    ai.add(s);
    let mut ticks = 0;
    while ai.actors()[0].using().is_none() {
        tick_noon(&mut ai, &nav, chair, 1);
        ticks += 1;
        assert!(ticks < 60 * 60, "never sat");
    }
    let go = Order::Go {
        goal: Vec3::new(1500.0, 1500.0, 0.0),
        gait: Gait::Run,
        tolerance: 32.0,
        face: None,
    };
    ai.set_combat(gid(0x50), Some(go));
    tick_noon(&mut ai, &nav, chair, 300);
    ai.set_combat(gid(0x50), None);
    let from = ai.actors()[0].feet();
    assert!(from.distance(chair) > 300.0, "{from}");
    tick_noon(&mut ai, &nav, chair, 2);
    let at = ai.actors()[0].feet();
    assert!(at.distance(from) < 50.0, "jumped from {from} to {at}");
}

/// Ticks `ai` at noon `n` times; the events.
pub(crate) fn tick_noon(ai: &mut Ai, nav: &NavWorld, chair: Vec3, n: usize) -> Vec<AiEvent> {
    tick_at(ai, nav, chair, 12.0, n)
}

/// [`tick_noon`] at `hour` of the first day.
pub(crate) fn tick_at(
    ai: &mut Ai,
    nav: &NavWorld,
    chair: Vec3,
    hour: f32,
    n: usize,
) -> Vec<AiEvent> {
    let ready = |_: Vec3| true;
    let mut host = Host {
        refs: HashMap::from([(gid(BAR), chair)]),
    };
    let time = GameTime::from_days_since_start(f64::from(hour) / 24.0);
    let mut events = Vec::new();
    for _ in 0..n {
        let (ev, _) = ai.tick(
            Frame {
                dt: 1.0 / 60.0,
                time,
                nav,
                collision: None,
                player: Vec3::new(1500.0, 1500.0, 0.0),
                ground_ready: &ready,
            },
            &mut host,
        );
        events.extend(ev);
    }
    events
}

/// An actor whose package activates the reference `BAR`, at the origin of
/// the floor, and one with that package.
fn activating() -> (Ai, ActorSpec) {
    let ai = Ai::new(AiConfig::default());
    let mut s = spec(Vec3::new(200.0, 200.0, 0.0));
    let mut package = travel_to(BAR).remove(0);
    package.procedure = ProcedureKind::Activate;
    package.location = None;
    package.target = Some(Target::Reference(gid(BAR)));
    s.packages = vec![package];
    (ai, s)
}

/// `ai`'s actor as a load gives it back.
fn activating_loaded(ai: &Ai) -> Ai {
    let (mut fresh, mut s) = activating();
    s.feet = ai.actors()[0].feet();
    fresh.restore(ai.memories());
    fresh.add(s);
    fresh
}

fn activations(events: &[AiEvent]) -> usize {
    let activate = AiEvent::Activate {
        actor: gid(0x50),
        target: gid(BAR),
    };
    events.iter().filter(|&&e| e == activate).count()
}

#[test]
fn an_activate_package_walks_to_its_target_and_activates_it_once_also_across_a_load() {
    let nav = floor_nav();
    let lever = Vec3::new(1200.0, 200.0, 0.0);
    let (mut ai, s) = activating();
    ai.add(s.clone());
    let events = tick_noon(&mut ai, &nav, lever, 60);
    assert_eq!(activations(&events), 0, "not before he is there");
    let events = tick_noon(&mut ai, &nav, lever, 60 * 30);
    assert_eq!(activations(&events), 1);
    let at = events
        .iter()
        .position(|e| matches!(e, AiEvent::Activate { .. }));
    let end = events.iter().position(|e| matches!(e, AiEvent::End { .. }));
    assert!(at < end, "activated, then the package is over: {events:?}");
    assert!(ai.actors()[0].feet().distance(lever) < ACTIVATE_REACH);

    let events = tick_noon(&mut activating_loaded(&ai), &nav, lever, 60 * 5);
    assert_eq!(activations(&events), 0, "not again after a load");
    // Nor when he was moved away and is on his way back in the save.
    ai.teleport(gid(0x50), Vec3::new(2400.0, 200.0, 0.0));
    let events = tick_noon(&mut ai, &nav, lever, 30);
    assert_eq!(ai.actors()[0].activity(), Some(Activity::Going));
    assert_eq!(activations(&events), 0);
    let events = tick_noon(&mut activating_loaded(&ai), &nav, lever, 60 * 30);
    assert_eq!(activations(&events), 0, "not again after that load");
}

#[test]
fn what_cannot_be_reached_is_not_activated() {
    let nav = floor_nav();
    // Well above the floor: the walk ends under it.
    for lever in [
        Vec3::new(1200.0, 200.0, 900.0),
        Vec3::new(9000.0, 200.0, 0.0),
    ] {
        let (mut ai, s) = activating();
        ai.add(s);
        let events = tick_noon(&mut ai, &nav, lever, 60 * 30);
        assert_eq!(activations(&events), 0, "{lever}");
        // Saved while he stands for want of a way, he still activates it
        // once there is one.
        while ai.actors()[0].activity() == Some(Activity::Going) {
            tick_noon(&mut ai, &nav, lever, 1);
        }
        let near = Vec3::new(2400.0, 200.0, 0.0);
        let events = tick_noon(&mut activating_loaded(&ai), &nav, near, 60 * 30);
        assert_eq!(activations(&events), 1, "{lever}, after a load");
    }
}

#[test]
fn a_seated_actor_saved_and_restored_stays_seated_without_a_package_start() {
    let nav = floor_nav();
    let (mut ai, s, chair) = chair_ai();
    ai.add(s.clone());
    let mut ticks = 0;
    while ai.actors()[0].using().is_none() {
        tick_noon(&mut ai, &nav, chair, 1);
        ticks += 1;
        assert!(ticks < 60 * 60, "never sat");
    }
    let memories = ai.memories();
    assert_eq!(memories.len(), 1);
    assert_eq!(memories[0].package, gid(0x203));
    assert_eq!(
        memories[0].procedure.activity(),
        Activity::Using(sky_ai::furniture::MarkerUse::Sit)
    );

    // A fresh AI (a load): the actor stands where the runtime put it.
    let (mut fresh, mut s2, _) = chair_ai();
    s2.feet = ai.actors()[0].feet();
    fresh.restore(memories.clone());
    fresh.add(s2);
    let events = tick_noon(&mut fresh, &nav, chair, 1);
    assert!(
        events.is_empty(),
        "no package start on a resume: {events:?}"
    );
    let a = &fresh.actors()[0];
    assert!(a.using().is_some(), "seated at once");
    assert_eq!(fresh.memories()[0].procedure, memories[0].procedure);
    assert_eq!(fresh.memories()[0].seed, memories[0].seed);
    assert_eq!(fresh.furniture.seat_of(gid(0x50)), a.using());
}

/// An actor enters a chair from the side it comes from (the chair allows
/// front and behind; the actor arrives from the west, the chair faces +x
/// so the side behind it is nearer); the pose, the memory and a load all
/// keep that side.
#[test]
fn an_actor_enters_a_marker_from_the_side_it_comes_from_and_a_load_keeps_it() {
    use sky_ai::furniture::Side;
    let nav = floor_nav();
    let (mut ai, s, chair) = chair_ai();
    let both = |ai: &mut Ai| {
        let mut f = ai.furniture.get(gid(0x300)).expect("chair").clone();
        f.markers[0] = f.markers[0].with_sides(Side::Front.bit() | Side::Behind.bit());
        ai.furniture.set_cell(gid(0x10), vec![f]);
    };
    both(&mut ai);
    ai.add(s.clone());
    let mut ticks = 0;
    while ai.actors()[0].using().is_none() {
        tick_noon(&mut ai, &nav, chair, 1);
        ticks += 1;
        assert!(ticks < 60 * 60, "never sat");
    }
    let pose = ai.actors()[0].pose().expect("pose");
    assert_eq!(pose.1, Side::Behind);
    let memories = ai.memories();
    assert_eq!(memories[0].side, Some(Side::Behind));

    // A load: the same side, not the marker's default (front).
    let (mut fresh, mut s2, _) = chair_ai();
    both(&mut fresh);
    s2.feet = ai.actors()[0].feet();
    fresh.restore(memories);
    fresh.add(s2);
    tick_noon(&mut fresh, &nav, chair, 1);
    assert_eq!(fresh.actors()[0].pose().map(|p| p.1), Some(Side::Behind));

    // A save naming a side the marker does not allow is not believed.
    let (mut hostile, mut s3, _) = chair_ai();
    both(&mut hostile);
    s3.feet = ai.actors()[0].feet();
    let mut m = ai.memories();
    m[0].side = Some(Side::Up);
    hostile.restore(m);
    hostile.add(s3);
    tick_noon(&mut hostile, &nav, chair, 1);
    assert_eq!(hostile.actors()[0].pose().map(|p| p.1), Some(Side::Front));
}

#[test]
fn a_walking_actor_restored_walks_on_to_the_same_goal() {
    let nav = floor_nav();
    let (mut ai, s, chair) = chair_ai();
    ai.add(s.clone());
    let mut ticks = 0;
    while ai.actors()[0].speed() < 20.0 {
        tick_noon(&mut ai, &nav, chair, 1);
        ticks += 1;
        assert!(ticks < 60 * 10, "never set off");
    }
    tick_noon(&mut ai, &nav, chair, 30);
    let memories = ai.memories();
    assert!(matches!(
        memories[0].procedure.phase,
        sky_ai::procedure::Phase::Going { .. }
    ));
    let (mut fresh, mut s2, _) = chair_ai();
    s2.feet = ai.actors()[0].feet();
    s2.yaw = 2.0;
    fresh.add(s2);
    fresh.restore(memories.clone());
    let events = tick_noon(&mut fresh, &nav, chair, 1);
    assert!(events.is_empty(), "{events:?}");
    let back = fresh.memories();
    assert_eq!(back[0].procedure.phase, memories[0].procedure.phase);
    assert!(
        (back[0].yaw - memories[0].yaw).abs() < 0.2,
        "the saved heading"
    );
    // It goes on: seated in the end, as the original.
    let mut ticks = 0;
    while fresh.actors()[0].using().is_none() {
        tick_noon(&mut fresh, &nav, chair, 1);
        ticks += 1;
        assert!(ticks < 60 * 60, "never sat");
    }
}

/// A walk is over the tick the body gets there, near or far: between
/// ticks, and so in a save, nobody is still going somewhere it is
/// already within its tolerance of (issue #300: a far actor, ticked
/// every fourth frame, was saved as such; the loaded game, settling
/// longer than the running one was watched, had it arrived).
#[test]
fn a_walk_is_over_the_tick_the_actor_gets_within_its_tolerance() {
    use sky_ai::procedure::Phase;
    let nav = floor_nav();
    let goal = Vec3::new(700.0, 500.0, 0.0);
    let ready = |_: Vec3| true;
    for full_radius in [8000.0, 100.0] {
        let mut ai = Ai::new(AiConfig {
            full_radius,
            budget: std::time::Duration::from_secs(3600),
            ..AiConfig::default()
        });
        let mut s = spec(Vec3::new(500.0, 500.0, 0.0));
        s.packages = travel_to(BAR);
        ai.add(s);
        let mut host = Host {
            refs: HashMap::from([(gid(BAR), goal)]),
        };
        let mut arrived = false;
        for tick in 0..60 * 30 {
            ai.tick(
                Frame {
                    dt: 1.0 / 60.0,
                    time: GameTime::from_days_since_start(0.5),
                    nav: &nav,
                    collision: None,
                    player: Vec3::new(2900.0, 2900.0, 0.0),
                    ground_ready: &ready,
                },
                &mut host,
            );
            let feet = ai.actors()[0].feet();
            let Some(m) = ai.memories().into_iter().next() else {
                continue;
            };
            match m.procedure.phase {
                Phase::Going {
                    goal, tolerance, ..
                } => assert!(
                    feet.truncate().distance(goal.truncate()) > tolerance,
                    "tick {tick}, full radius {full_radius}: still going at {feet}"
                ),
                Phase::Standing => {
                    arrived = true;
                    break;
                }
                _ => {}
            }
        }
        assert!(arrived, "full radius {full_radius}: never arrived");
    }
}

#[test]
fn a_memory_of_a_package_no_longer_chosen_starts_the_new_one() {
    let nav = floor_nav();
    let (mut ai, s, chair) = chair_ai();
    ai.add(s.clone());
    tick_noon(&mut ai, &nav, chair, 120);
    let mut memories = ai.memories();
    memories[0].package = gid(0x999);
    let (mut fresh, s2, _) = chair_ai();
    fresh.restore(memories);
    fresh.add(s2);
    let events = tick_noon(&mut fresh, &nav, chair, 1);
    assert!(
        matches!(events[..], [AiEvent::Start { package, .. }] if package == gid(0x203)),
        "{events:?}"
    );
}

#[test]
fn a_memory_not_taken_yet_survives_the_actor_being_replaced_or_removed() {
    let nav = floor_nav();
    let (mut ai, s, chair) = chair_ai();
    ai.add(s.clone());
    let mut ticks = 0;
    while ai.actors()[0].using().is_none() {
        tick_noon(&mut ai, &nav, chair, 1);
        ticks += 1;
        assert!(ticks < 60 * 60, "never sat");
    }
    let memories = ai.memories();
    let (mut fresh, mut s2, _) = chair_ai();
    s2.feet = ai.actors()[0].feet();
    fresh.add(s2.clone());
    fresh.restore(memories.clone());
    // Replaced, removed and dropped before its first evaluation: the
    // memory waits for the actor each time.
    fresh.add(s2.clone());
    assert_eq!(fresh.memories(), memories);
    fresh.remove(s2.reference);
    assert!(fresh.actors().is_empty());
    assert_eq!(fresh.memories(), memories);
    fresh.add(s2.clone());
    fresh.retain(|_| false);
    assert_eq!(fresh.memories(), memories);
    fresh.add(s2);
    let events = tick_noon(&mut fresh, &nav, chair, 1);
    assert!(events.is_empty(), "no package start: {events:?}");
    assert!(fresh.actors()[0].using().is_some(), "seated at once");
}

#[test]
fn memories_stay_within_what_a_load_takes_keeping_the_running_actors() {
    let nav = floor_nav();
    let (mut ai, s, chair) = chair_ai();
    ai.add(s.clone());
    let mut ticks = 0;
    while ai.actors()[0].using().is_none() {
        tick_noon(&mut ai, &nav, chair, 1);
        ticks += 1;
        assert!(ticks < 60 * 60, "never sat");
    }
    let mine = ai.memories()[0].clone();
    // A full set of memories for actors not added, on top of the one
    // running: the save still lists no more than a load reads.
    let parked: Vec<_> = (0..sky_ai::actor::MAX_MEMORIES as u32)
        .map(|i| sky_ai::ActorMemory {
            reference: GlobalFormId::new(9, i),
            ..mine.clone()
        })
        .collect();
    ai.restore(parked);
    let memories = ai.memories();
    assert_eq!(memories.len(), sky_ai::actor::MAX_MEMORIES);
    assert!(memories.iter().any(|m| m.reference == s.reference));
}

/// A scene's package comes first whatever the schedule says, stays one
/// package when another replaces it, and gives the actor back its own
/// when taken away.
#[test]
fn a_scene_package_comes_first_and_goes_when_taken_away() {
    let nav = floor_nav();
    let (mut ai, s, chair) = chair_ai();
    let own = s.packages.len();
    ai.add(s);
    tick_noon(&mut ai, &nav, chair, 2);
    assert_eq!(ai.actors()[0].package().map(|p| p.id), Some(gid(0x203)));
    assert_eq!(ai.scene_package(gid(0x50)), None);

    // Given at midnight-only schedule: it still runs (the scene's is
    // always on).
    let mut scene = travel_to(BAR).remove(0);
    scene.schedule = schedule(3, 60);
    assert!(ai.set_scene_package(gid(0x50), Some(scene.clone())));
    assert_eq!(ai.scene_package(gid(0x50)), Some(gid(0x204)));
    let events = tick_noon(&mut ai, &nav, chair, 2);
    assert_eq!(ai.actors()[0].package().map(|p| p.id), Some(gid(0x204)));
    assert!(events.contains(&AiEvent::Start {
        actor: gid(0x50),
        package: gid(0x204)
    }));
    assert_eq!(ai.actors()[0].packages.len(), own + 1);

    // Another scene's package replaces it: still one more than its own.
    let mut other = scene;
    other.id = gid(0x205);
    assert!(ai.set_scene_package(gid(0x50), Some(other)));
    assert_eq!(ai.actors()[0].packages.len(), own + 1);
    tick_noon(&mut ai, &nav, chair, 2);
    assert_eq!(ai.actors()[0].package().map(|p| p.id), Some(gid(0x205)));

    // Taken away: its own package again, with the events of a change.
    assert!(ai.set_scene_package(gid(0x50), None));
    assert_eq!(ai.scene_package(gid(0x50)), None);
    assert_eq!(ai.actors()[0].packages.len(), own);
    let events = tick_noon(&mut ai, &nav, chair, 2);
    assert_eq!(ai.actors()[0].package().map(|p| p.id), Some(gid(0x203)));
    assert!(events.contains(&AiEvent::Change {
        actor: gid(0x50),
        package: gid(0x205)
    }));
    // Taking away what is not there does nothing; an unknown actor says so.
    assert!(ai.set_scene_package(gid(0x50), None));
    assert_eq!(ai.actors()[0].packages.len(), own);
    assert!(!ai.set_scene_package(gid(0x99), None));
}

/// A scene's package given again (its alias holds something else) goes to
/// the new place, with no package events.
#[test]
fn a_scene_package_given_again_goes_anew_without_events() {
    let nav = floor_nav();
    let (mut ai, s, chair) = chair_ai();
    let own = s.packages.len();
    ai.add(s);
    let scene = travel_to(BAR).remove(0);
    assert!(ai.set_scene_package(gid(0x50), Some(scene.clone())));
    tick_noon(&mut ai, &nav, chair, 2);
    assert!(ai.scene_package_activity(gid(0x50)).is_some());

    let mut again = scene;
    again.location = Some(PackageLocation {
        place: Location::NearReference(gid(BED)),
        radius: 0.0,
    });
    assert!(ai.set_scene_package(gid(0x50), Some(again)));
    assert_eq!(ai.scene_package_activity(gid(0x50)), None, "not looked at");
    // A save made now keeps no way to the old place.
    let kept = &ai.memories()[0].procedure;
    assert_eq!(
        *kept,
        sky_ai::procedure::Procedure::new(ProcedureKind::Travel)
    );
    let events = tick_noon(&mut ai, &nav, chair, 2);
    assert_eq!(ai.actors()[0].packages.len(), own + 1);
    assert_eq!(
        ai.actors()[0]
            .package()
            .and_then(|p| p.location.map(|l| l.place)),
        Some(Location::NearReference(gid(BED)))
    );
    assert!(ai.scene_package_activity(gid(0x50)).is_some());
    assert!(
        !events.iter().any(|e| matches!(
            e,
            AiEvent::Start { .. } | AiEvent::End { .. } | AiEvent::Change { .. }
        )),
        "{events:?}"
    );
}

/// Alias packages stand above the actor's own and below a scene's, and
/// taking them away ends the one that ran.
#[test]
fn alias_packages_stand_between_the_scene_and_the_actors_own() {
    let nav = floor_nav();
    let (mut ai, s, chair) = chair_ai();
    let own = s.packages.len();
    ai.add(s);
    tick_noon(&mut ai, &nav, chair, 2);
    let mut given = travel_to(BAR).remove(0);
    given.id = gid(0x300);
    assert!(ai.set_alias_packages(gid(0x50), vec![given.clone()]));
    let events = tick_noon(&mut ai, &nav, chair, 2);
    assert_eq!(ai.actors()[0].package().map(|p| p.id), Some(gid(0x300)));
    assert!(events.contains(&AiEvent::End {
        actor: gid(0x50),
        package: gid(0x203)
    }));

    // A scene's goes above it, and gives it back.
    let scene = travel_to(BAR).remove(0);
    assert!(ai.set_scene_package(gid(0x50), Some(scene)));
    tick_noon(&mut ai, &nav, chair, 2);
    assert_eq!(ai.actors()[0].package().map(|p| p.id), Some(gid(0x204)));
    assert!(ai.set_alias_packages(gid(0x50), vec![given]), "unchanged");
    assert_eq!(ai.actors()[0].packages.len(), own + 2);
    assert!(ai.set_scene_package(gid(0x50), None));
    tick_noon(&mut ai, &nav, chair, 2);
    assert_eq!(ai.actors()[0].package().map(|p| p.id), Some(gid(0x300)));

    assert!(ai.set_alias_packages(gid(0x50), Vec::new()));
    assert_eq!(ai.actors()[0].packages.len(), own);
    let events = tick_noon(&mut ai, &nav, chair, 2);
    assert_eq!(ai.actors()[0].package().map(|p| p.id), Some(gid(0x203)));
    assert!(events.contains(&AiEvent::Change {
        actor: gid(0x50),
        package: gid(0x300)
    }));
    assert!(!ai.set_alias_packages(gid(0x99), Vec::new()));
}

/// The package a scene just gave is not what the actor does yet: it
/// arrives only once that package runs, and not at all when its
/// conditions fail and another package runs instead.
#[test]
fn a_scene_package_has_no_activity_until_it_runs() {
    let nav = floor_nav();
    let (mut ai, s, chair) = chair_ai();
    ai.add(s);
    // Sitting down (its own package), well on its way.
    let mut ticks = 0;
    while ai.actors()[0].using().is_none() {
        tick_noon(&mut ai, &nav, chair, 1);
        ticks += 1;
        assert!(ticks < 60 * 60, "never sat");
    }
    assert!(ai.actors()[0].activity().is_some());
    assert_eq!(ai.scene_package_activity(gid(0x50)), None);

    let scene = travel_to(BAR).remove(0);
    assert!(ai.set_scene_package(gid(0x50), Some(scene.clone())));
    // Still the seat's activity, not the scene's.
    assert_eq!(ai.scene_package_activity(gid(0x50)), None);
    tick_noon(&mut ai, &nav, chair, 2);
    assert_eq!(ai.actors()[0].package().map(|p| p.id), Some(gid(0x204)));
    assert!(ai.scene_package_activity(gid(0x50)).is_some());
    assert_eq!(ai.scene_package_activity(gid(0x99)), None);

    // Taken away: no scene package, no activity of it.
    assert!(ai.set_scene_package(gid(0x50), None));
    assert_eq!(ai.scene_package_activity(gid(0x50)), None);
}

#[test]
fn a_scene_package_whose_conditions_fail_never_counts() {
    struct Deny(Host);
    impl AiHost for Deny {
        fn conditions_pass(&mut self, a: GlobalFormId, p: &Package) -> bool {
            p.id != gid(0x204) && self.0.conditions_pass(a, p)
        }
        fn position_of(&mut self, r: GlobalFormId) -> Option<Vec3> {
            self.0.position_of(r)
        }
        fn linked_reference(
            &mut self,
            a: GlobalFormId,
            b: Option<GlobalFormId>,
        ) -> Option<GlobalFormId> {
            self.0.linked_reference(a, b)
        }
    }
    let nav = floor_nav();
    let (mut ai, s, chair) = chair_ai();
    ai.add(s);
    let ready = |_: Vec3| true;
    let mut host = Deny(Host {
        refs: HashMap::from([(gid(BAR), chair)]),
    });
    let noon = GameTime::from_days_since_start(0.5);
    let mut scene = travel_to(BAR).remove(0);
    scene.conditions = vec![sky_conditions::Cond {
        function: 72,
        operator: None,
        or: false,
        swap_subject_target: false,
        against: sky_conditions::Against::Float(1.0),
        params: [sky_conditions::Param::None, sky_conditions::Param::None],
        run_on: sky_records::condition::RunOn::Subject,
        reference: None,
        param3: 0,
        link_keyword: None,
    }];
    assert!(ai.set_scene_package(gid(0x50), Some(scene)));
    for _ in 0..120 {
        ai.tick(
            Frame {
                dt: 1.0 / 60.0,
                time: noon,
                nav: &nav,
                collision: None,
                player: Vec3::new(1500.0, 1500.0, 0.0),
                ground_ready: &ready,
            },
            &mut host,
        );
        assert_eq!(ai.scene_package_activity(gid(0x50)), None);
    }
    assert_eq!(ai.actors()[0].package().map(|p| p.id), Some(gid(0x203)));
}

/// Ticks the first actor for `seconds` of 10:00, calling `told` before
/// each tick (to tell the AI a pace); returns the actor's walked
/// distance, its measured and its driven speed at the end.
fn walk_told(
    seconds: f32,
    told: impl FnMut(&mut Ai, f32),
    capsule: Option<&mut CollisionWorld>,
) -> (f32, f32, f32) {
    walk_as(spec(Vec3::new(1500.0, 1500.0, 0.0)), seconds, told, capsule)
}

fn walk_as(
    spec: ActorSpec,
    seconds: f32,
    mut told: impl FnMut(&mut Ai, f32),
    capsule: Option<&mut CollisionWorld>,
) -> (f32, f32, f32) {
    let nav = floor_nav();
    let mut ai = Ai::new(AiConfig::default());
    ai.add(spec);
    let mut host = Host {
        refs: HashMap::from([
            (gid(BAR), Vec3::new(2400.0, 2400.0, 0.0)),
            (gid(BED), Vec3::new(400.0, 600.0, 0.0)),
        ]),
    };
    let dt = 1.0f32 / 60.0;
    let time = GameTime::from_days_since_start(10.0 / 24.0);
    let ready = |_: Vec3| true;
    let mut collision = capsule;
    for k in 0..(seconds / dt) as usize {
        told(&mut ai, k as f32 * dt);
        ai.tick(
            Frame {
                dt,
                time,
                nav: &nav,
                collision: collision.as_deref_mut(),
                player: Vec3::new(1500.0, 1500.0, 0.0),
                ground_ready: &ready,
            },
            &mut host,
        );
    }
    let a = &ai.actors()[0];
    (a.stats.walked, a.speed(), a.drive_speed())
}

#[test]
fn an_actor_walks_at_the_pace_its_animation_tells() {
    let r = gid(0x50);
    // Its gait is the movement type's walk, 80 units a second.
    let (free, speed, drive) = walk_told(6.0, |_, _| {}, None);
    assert!(
        (speed - 80.1).abs() < 3.0 && (drive - 80.1).abs() < 3.0,
        "{speed} {drive}"
    );
    // Told 70 units a second every frame: it walks at that, and the speed
    // it is asked for (what the graph picks its clips by) is still the
    // gait's.
    let (slow, speed, drive) = walk_told(6.0, |ai, _| ai.set_pace(r, Some(70.0)), None);
    assert!(
        (slow / free - 70.0 / 80.1).abs() < 0.05,
        "walked {slow} against {free}"
    );
    assert!((speed - 70.0).abs() < 3.0, "measured {speed}");
    assert!((drive - 80.1).abs() < 3.0, "asked {drive}");
    // The pace is a correction: one far off is held to a quarter of the
    // gait's speed either way (a wolf's clips move it at 211 where its
    // movement type runs it at 556).
    let (low, ..) = walk_told(6.0, |ai, _| ai.set_pace(r, Some(10.0)), None);
    assert!(
        (low / free - 0.75).abs() < 0.05,
        "walked {low} against {free}"
    );
    let (fast, ..) = walk_told(6.0, |ai, _| ai.set_pace(r, Some(400.0)), None);
    assert!(
        (fast / free - 1.25).abs() < 0.05,
        "walked {fast} against {free}"
    );
    let (silly, ..) = walk_told(2.0, |ai, _| ai.set_pace(r, Some(f32::INFINITY)), None);
    assert!(silly.is_finite() && silly < free, "{silly}");
    let (nan, ..) = walk_told(2.0, |ai, _| ai.set_pace(r, Some(f32::NAN)), None);
    assert!(nan.is_finite() && nan > 100.0, "NaN means no pace: {nan}");
}

/// Slowed (`SpeedMult`, worn weight), an actor walks and is animated at
/// that share of its gait.
#[test]
fn a_slowed_actor_walks_and_is_animated_slower() {
    let r = gid(0x50);
    let (free, speed, drive) = walk_told(6.0, |_, _| {}, None);
    let (half, slow, driven) = walk_told(6.0, |ai, _| ai.set_speed_mult(r, 0.5), None);
    assert!((half / free - 0.5).abs() < 0.05, "{half} {free}");
    assert!((slow / speed - 0.5).abs() < 0.05, "{slow} {speed}");
    assert!((driven / drive - 0.5).abs() < 0.05, "{driven} {drive}");
    let (nan, ..) = walk_told(6.0, |ai, _| ai.set_speed_mult(r, f32::NAN), None);
    assert!((nan - free).abs() < 1.0, "{nan} {free}");
    let (still, ..) = walk_told(2.0, |ai, _| ai.set_speed_mult(r, -1.0), None);
    assert_eq!(still, 0.0);
}

#[test]
fn a_pace_lapses_when_nobody_tells_it_again() {
    let r = gid(0x50);
    let (free, ..) = walk_told(6.0, |_, _| {}, None);
    // Told once, at the start (an actor whose animator went away).
    let (once, ..) = walk_told(
        6.0,
        |ai, t| {
            if t == 0.0 {
                ai.set_pace(r, Some(10.0));
            }
        },
        None,
    );
    assert!(once > free * 0.9, "walked {once} against {free}");
    // Taking it back goes to the gait at once.
    let (taken, ..) = walk_told(6.0, |ai, _| ai.set_pace(r, None), None);
    assert!((taken - free).abs() < free * 0.02, "{taken} {free}");
}

#[test]
fn a_capsule_walks_at_the_pace_too() {
    let r = gid(0x50);
    let source: sky_physics::ModelSource = Arc::new(|p: &str| Err(format!("{p}: no files")));
    let floor = |w: &mut CollisionWorld| {
        w.insert_shape(
            rapier3d::prelude::SharedShape::cuboid(50.0, 50.0, 0.5),
            Vec3::new(1500.0, 1500.0, -sky_physics::units::to_game(0.5)),
        );
        assert!(w.settle(std::time::Duration::from_secs(5)));
    };
    let mut w = CollisionWorld::new(Arc::clone(&source), 1, LayerMask::CHARACTER_DEFAULT);
    floor(&mut w);
    let (free, ..) = walk_told(6.0, |_, _| {}, Some(&mut w));
    let mut w = CollisionWorld::new(source, 1, LayerMask::CHARACTER_DEFAULT);
    floor(&mut w);
    let (slow, ..) = walk_told(6.0, |ai, _| ai.set_pace(r, Some(10.0)), Some(&mut w));
    assert!(free > 300.0, "{free}");
    assert!(
        (slow / free - 0.75).abs() < 0.12,
        "walked {slow} against {free}"
    );
}

/// A giant's movement types: it walks and runs at 62 on its default type,
/// and runs at 415 only while it fights.
fn giant_modes() -> (sky_physics::Movement, sky_ai::MovementModes) {
    use sky_physics::{Movement, Speeds};
    let speeds = |forward| Speeds {
        forward,
        back: forward,
        left: forward,
        right: forward,
    };
    let default = Movement {
        walk: speeds(62.0),
        run: speeds(62.0),
        sprint: speeds(62.0),
        ..Movement::default()
    };
    let combat = Movement {
        walk: speeds(82.0),
        run: speeds(415.0),
        sprint: speeds(415.0),
        ..default
    };
    let sneak = Movement {
        walk: speeds(30.0),
        run: speeds(30.0),
        sprint: speeds(30.0),
        ..default
    };
    (
        default,
        sky_ai::MovementModes {
            combat: Some(combat),
            sneak: Some(sneak),
            swim: None,
            flight: None,
        },
    )
}

/// The distance an actor covers in `seconds` going to `goal` under a
/// combat order at a run.
fn run_for(ai: &mut Ai, nav: &NavWorld, seconds: usize, goal: Vec3) -> f32 {
    use sky_ai::Order;
    let ready = |_: Vec3| true;
    let mut host = Host {
        refs: HashMap::new(),
    };
    let noon = GameTime::from_days_since_start(0.5);
    ai.set_combat(
        gid(0x50),
        Some(Order::Go {
            goal,
            gait: Gait::Run,
            tolerance: 10.0,
            face: None,
        }),
    );
    let at = ai.actors()[0].feet();
    for _ in 0..60 * seconds {
        ai.tick(
            Frame {
                dt: 1.0 / 60.0,
                time: noon,
                nav,
                collision: None,
                player: at,
                ground_ready: &ready,
            },
            &mut host,
        );
    }
    ai.actors()[0].feet().distance(at)
}

#[test]
fn an_actor_moves_at_its_combat_type_only_while_it_fights() {
    let nav = floor_nav();
    let (default, modes) = giant_modes();
    let mut ai = Ai::new(AiConfig::default());
    let mut s = spec(Vec3::new(200.0, 1500.0, 0.0));
    s.capsule.movement = default;
    s.modes = modes;
    ai.add(s);
    // On a package, or at rest: the default type.
    let a = &ai.actors()[0];
    assert_eq!(a.movement(), default);
    // Fighting: the combat type's 415 a second, over what 1.5 s covers.
    let moved = run_for(&mut ai, &nav, 1, Vec3::new(2800.0, 1500.0, 0.0));
    assert_eq!(ai.actors()[0].movement().run.forward, 415.0);
    assert!((moved - 415.0).abs() < 40.0, "{moved}");
    // The fight over: back to the default type.
    ai.set_combat(gid(0x50), None);
    assert_eq!(ai.actors()[0].movement(), default);
}

#[test]
fn an_actor_that_asks_for_a_run_off_a_fight_moves_at_the_default_type() {
    let nav = floor_nav();
    let (default, modes) = giant_modes();
    let mut ai = Ai::new(AiConfig::default());
    let mut s = spec(Vec3::new(200.0, 1500.0, 0.0));
    s.capsule.movement = default;
    s.modes = modes;
    s.packages = travel_to(0x70)
        .into_iter()
        .map(|mut p| {
            p.gait = Gait::Run;
            p
        })
        .collect();
    ai.add(s);
    let mut host = Host {
        refs: HashMap::from([(gid(0x70), Vec3::new(2800.0, 1500.0, 0.0))]),
    };
    let ready = |_: Vec3| true;
    let noon = GameTime::from_days_since_start(0.5);
    let at = ai.actors()[0].feet();
    for _ in 0..60 * 3 {
        ai.tick(
            Frame {
                dt: 1.0 / 60.0,
                time: noon,
                nav: &nav,
                collision: None,
                player: at,
                ground_ready: &ready,
            },
            &mut host,
        );
    }
    assert!(ai.combat(gid(0x50)).is_none(), "no fight");
    let a = &ai.actors()[0];
    // 3 s at 62 units a second, not at 415 (some of it spent turning).
    let moved = a.feet().distance(at);
    assert!(moved > 100.0 && moved < 62.0 * 3.0 + 10.0, "{moved}");
}

#[test]
fn a_stance_picks_the_sneaking_or_swimming_type_where_the_race_has_one() {
    use sky_ai::Stance;
    let (default, modes) = giant_modes();
    let mut ai = Ai::new(AiConfig::default());
    let mut s = spec(Vec3::new(200.0, 1500.0, 0.0));
    s.capsule.movement = default;
    s.modes = modes;
    ai.add(s);
    ai.set_stance(gid(0x50), Stance::Sneaking);
    assert_eq!(ai.actors()[0].movement().walk.forward, 30.0);
    // No swimming type: the default stays.
    ai.set_stance(gid(0x50), Stance::Swimming);
    assert_eq!(ai.actors()[0].movement(), default);
    ai.set_stance(gid(0x50), Stance::Standing);
    assert_eq!(ai.actors()[0].movement(), default);
}

#[test]
fn a_flying_actor_is_not_ticked_and_goes_where_the_game_puts_it() {
    let nav = floor_nav();
    let mut ai = Ai::new(AiConfig::default());
    let start = Vec3::new(1500.0, 1500.0, 0.0);
    ai.add(spec(start));
    let mut host = Host {
        refs: HashMap::from([(gid(BAR), Vec3::new(2400.0, 2400.0, 0.0))]),
    };
    let ready = |_: Vec3| true;
    let noon = GameTime::from_days_since_start(0.5);
    let mut tick = |ai: &mut Ai| {
        ai.tick(
            Frame {
                dt: 1.0 / 60.0,
                time: noon,
                nav: &nav,
                collision: None,
                player: start,
                ground_ready: &ready,
            },
            &mut host,
        );
    };
    // Put in the air before it has a place: no effect on the ground.
    ai.fly(gid(0x50), start + Vec3::Z * 900.0, 1.0);
    assert_eq!(ai.actors()[0].feet(), start);
    ai.set_flying(gid(0x50), true);
    assert!(ai.is_flying(gid(0x50)));
    let up = start + Vec3::new(10.0, 20.0, 900.0);
    ai.fly(gid(0x50), up, 1.0);
    for _ in 0..120 {
        tick(&mut ai);
    }
    let a = &ai.actors()[0];
    assert_eq!(a.feet(), up, "its package did not move it");
    assert!((a.yaw() - 1.0).abs() < 1e-6);
    // Handed back, it is the AI's again; it goes on from where it is.
    ai.set_flying(gid(0x50), false);
    for _ in 0..60 {
        tick(&mut ai);
    }
    assert!(!ai.is_flying(gid(0x50)));
    // A non-finite place is refused.
    ai.set_flying(gid(0x50), true);
    let at = ai.actors()[0].feet();
    ai.fly(gid(0x50), Vec3::new(f32::NAN, 0.0, 0.0), 0.0);
    ai.fly(gid(0x50), at, f32::INFINITY);
    assert_eq!(ai.actors()[0].feet(), at);
}

/// A dragon's packages: orbit the bar in the morning, hover over the bed
/// at noon, sit at the chair in the afternoon, then travel to the bar.
fn dragon_packages() -> Vec<Package> {
    let pack =
        |id: u32, edid: &str, procedure, hour: i8, hours: i32, at: u32, radius: f32| Package {
            id: gid(id),
            edid: edid.into(),
            procedure,
            schedule: schedule(hour, hours * 60),
            conditions: Vec::new(),
            location: Some(PackageLocation {
                place: Location::NearReference(gid(at)),
                radius,
            }),
            target: None,
            gait: Gait::Walk,
            allow: Default::default(),
            tree: None,
            ignore_combat: false,
            weapon_drawn: false,
            combat_style: None,
            default_list: false,
            greet: None,
            act: None,
        };
    vec![
        pack(
            0x300,
            "Orbit",
            ProcedureKind::Other("Orbit".into()),
            6,
            6,
            BAR,
            1500.0,
        ),
        pack(
            0x301,
            "Hover",
            ProcedureKind::Other("Hover".into()),
            12,
            1,
            BED,
            0.0,
        ),
        pack(0x302, "Perch", ProcedureKind::Sit, 13, 4, BED, 0.0),
        pack(0x303, "Travel", ProcedureKind::Travel, -1, 0, BAR, 0.0),
    ]
}

#[test]
fn a_flying_actor_s_package_is_still_chosen_and_says_what_it_asks_of_a_flier() {
    use sky_ai::Wish;
    let nav = floor_nav();
    let mut ai = Ai::new(AiConfig::default());
    let start = Vec3::new(1500.0, 1500.0, 0.0);
    let mut dragon = spec(start);
    dragon.packages = dragon_packages();
    dragon.modes.flight = Some(sky_ai::FlightSpeeds::default());
    ai.add(dragon);
    // A goat with the same packages never wishes to fly.
    let mut goat = spec(start);
    goat.reference = gid(0x51);
    goat.packages = dragon_packages();
    ai.add(goat);
    ai.set_flying(gid(0x50), true);
    let bar = Vec3::new(2400.0, 2400.0, 0.0);
    let bed = Vec3::new(400.0, 600.0, 0.0);
    let mut host = Host {
        refs: HashMap::from([(gid(BAR), bar), (gid(BED), bed)]),
    };
    let ready = |_: Vec3| true;
    let mut at_hour = |ai: &mut Ai, hour: f64| {
        let time = GameTime::from_days_since_start(hour / 24.0);
        for _ in 0..180 {
            ai.tick(
                Frame {
                    dt: 1.0 / 60.0,
                    time,
                    nav: &nav,
                    collision: None,
                    player: start,
                    ground_ready: &ready,
                },
                &mut host,
            );
        }
        ai.actor(gid(0x50)).and_then(|a| a.flight_wish())
    };
    // The flying actor stays where the game put it, and its package is
    // chosen all the same.
    assert_eq!(
        at_hour(&mut ai, 8.0),
        Some(Wish::Orbit {
            centre: bar,
            radius: 1500.0
        })
    );
    assert_eq!(
        at_hour(&mut ai, 12.2),
        Some(Wish::Hover {
            at: bed,
            height: None
        })
    );
    assert_eq!(
        at_hour(&mut ai, 14.0),
        Some(Wish::Perch {
            at: bed,
            on: Some(gid(BED)),
        })
    );
    assert_eq!(at_hour(&mut ai, 20.0), None, "a package on foot asks none");
    assert_eq!(ai.actor(gid(0x50)).unwrap().feet(), start, "not ticked");
    assert_eq!(ai.actor(gid(0x51)).unwrap().flight_wish(), None);
}

/// A `MoveTo` at any tick around sitting down takes the actor off the
/// seat for good: none leaves the procedure on a marker the body does
/// not hold, which the next tick would put it back on.
#[test]
fn a_move_as_an_actor_reaches_its_seat_is_not_undone() {
    use sky_ai::procedure::Phase;
    let nav = floor_nav();
    let away = Vec3::new(300.0, 300.0, 0.0);
    let (mut ai, s, chair) = chair_ai();
    ai.add(s.clone());
    let mut ticks = 0;
    while ai.actors()[0].using().is_none() {
        tick_noon(&mut ai, &nav, chair, 1);
        ticks += 1;
        assert!(ticks < 60 * 60, "never sat");
    }
    for n in ticks - 5..ticks + 5 {
        let (mut ai, s, chair) = chair_ai();
        ai.add(s);
        tick_noon(&mut ai, &nav, chair, n);
        let on_marker = matches!(ai.memories()[0].procedure.phase, Phase::Using { .. });
        assert_eq!(ai.actors()[0].using().is_some(), on_marker, "tick {n}");
        ai.teleport(gid(0x50), away);
        tick_noon(&mut ai, &nav, chair, 1);
        let a = &ai.actors()[0];
        assert!(a.using().is_none(), "tick {n}");
        assert!(a.feet().distance(away) < 32.0, "tick {n}: {}", a.feet());
    }
}

/// The same for a seated actor loaded from a save and moved before its
/// first tick.
#[test]
fn a_move_before_a_loaded_seated_actor_ticks_is_not_undone() {
    let nav = floor_nav();
    let away = Vec3::new(300.0, 300.0, 0.0);
    let (mut ai, s, chair) = chair_ai();
    ai.add(s.clone());
    let mut ticks = 0;
    while ai.actors()[0].using().is_none() {
        tick_noon(&mut ai, &nav, chair, 1);
        ticks += 1;
        assert!(ticks < 60 * 60, "never sat");
    }
    let memories = ai.memories();
    // Restored before the actor is added, and after.
    for added in [false, true] {
        let (mut fresh, s, chair) = chair_ai();
        if added {
            fresh.add(s.clone());
        }
        fresh.restore(memories.clone());
        if !added {
            fresh.add(s);
        }
        fresh.teleport(gid(0x50), away);
        tick_noon(&mut fresh, &nav, chair, 1);
        let a = &fresh.actors()[0];
        assert!(a.using().is_none(), "added first: {added}");
        assert!(a.feet().distance(away) < 32.0, "added first: {added}");
    }
}

/// Fleeing from someone with no place to go to is over only once safe:
/// an intermediate point reached is not an arrival (a scene waits for
/// it).
#[test]
fn a_flight_is_not_over_at_its_intermediate_points() {
    use sky_ai::procedure::FLEE_SAFE;
    let nav = floor_nav();
    let threat = Vec3::new(300.0, 300.0, 0.0);
    let ready = |_: Vec3| true;
    let mut ai = Ai::new(AiConfig::default());
    let mut s = spec(Vec3::new(500.0, 500.0, 0.0));
    let mut p = travel_to(BAR).remove(0);
    p.procedure = ProcedureKind::Flee;
    p.location = None;
    p.target = Some(Target::Reference(gid(BAR)));
    s.packages = vec![p];
    ai.add(s);
    let mut host = Host {
        refs: HashMap::from([(gid(BAR), threat)]),
    };
    let mut safe = false;
    for tick in 0..60 * 60 {
        ai.tick(
            Frame {
                dt: 1.0 / 60.0,
                time: GameTime::from_days_since_start(0.5),
                nav: &nav,
                collision: None,
                player: Vec3::new(2900.0, 2900.0, 0.0),
                ground_ready: &ready,
            },
            &mut host,
        );
        let a = &ai.actors()[0];
        let d = a.feet().truncate().distance(threat.truncate());
        if a.activity() == Some(Activity::Standing) {
            assert!(d >= FLEE_SAFE, "tick {tick}: standing at {d}");
            safe = true;
            break;
        }
    }
    assert!(safe, "never got away");
}

/// `PLDT` type 8 and `PTDA` type 4 name an alias; the host binds it to
/// what the alias holds.
#[test]
fn alias_locations_and_targets_take_what_the_alias_holds() {
    use sky_records::package::{PackageLocation as Pldt, PackageTarget as Ptda};
    let none = |_| None;
    let l = Pldt {
        kind: 8,
        target: 3,
        radius: 0,
    };
    let t = Ptda {
        kind: 4,
        target: 5,
        count: 0,
    };
    let mut p = innkeeper().remove(0);
    p.location = Some(Package::location_of(&l, &none));
    p.target = Some(Package::target_of(&t, &none));
    p.bind_aliases(&|a| (a == 3).then(|| gid(BAR)));
    assert_eq!(
        p.location.map(|l| l.place),
        Some(Location::NearReference(gid(BAR)))
    );
    assert_eq!(p.target, Some(Target::Alias(5)), "an empty alias stays");
    p.bind_aliases(&|_| Some(gid(BED)));
    assert_eq!(p.target, Some(Target::Reference(gid(BED))));
}

/// An actor whose only package is taken away while it walks stops there:
/// nothing takes the package's place, and its procedure ends with it.
#[test]
fn taking_the_only_package_away_stops_the_actor() {
    let nav = floor_nav();
    for scene in [false, true] {
        let (mut ai, mut s, chair) = chair_ai();
        s.packages.clear();
        ai.add(s);
        let give = |ai: &mut Ai, package: Option<Package>| {
            if scene {
                ai.set_scene_package(gid(0x50), package)
            } else {
                ai.set_alias_packages(gid(0x50), package.into_iter().collect())
            }
        };
        let start = ai.actors()[0].feet();
        assert!(give(&mut ai, travel_to(BAR).pop()));
        tick_noon(&mut ai, &nav, chair, 60);
        assert!(ai.actors()[0].feet().distance(start) > 10.0, "walks");

        assert!(give(&mut ai, None));
        let events = tick_noon(&mut ai, &nav, chair, 30);
        assert!(events.contains(&AiEvent::Change {
            actor: gid(0x50),
            package: gid(0x204)
        }));
        let at = ai.actors()[0].feet();
        tick_noon(&mut ai, &nav, chair, 120);
        let walked = ai.actors()[0].feet().distance(at);
        assert!(walked < 1.0, "scene {scene}: went on for {walked}");
    }
}

/// A travel ends when it gets there, once; taken away on the way it only
/// changes.
#[test]
fn a_travel_ends_when_it_arrives_and_not_when_taken_away_on_the_way() {
    let nav = floor_nav();
    let chair = chair_ai().2;
    let end = AiEvent::End {
        actor: gid(0x50),
        package: gid(0x204),
    };
    let ends = |events: &[AiEvent]| events.iter().filter(|e| **e == end).count();
    let walker = || {
        let mut ai = Ai::new(AiConfig::default());
        let mut s = spec(Vec3::new(1500.0, 1500.0, 0.0));
        s.packages = travel_to(BAR);
        ai.add(s);
        ai
    };

    let mut ai = walker();
    let events = tick_noon(&mut ai, &nav, chair, 2000);
    assert_eq!(ai.actors()[0].activity(), Some(Activity::Standing));
    assert_eq!(ends(&events), 1, "{events:?}");
    // What a save keeps of it: resumed, it does not end again.
    let memories = ai.memories();
    let mut loaded = walker();
    loaded.restore(memories);
    assert_eq!(ends(&tick_noon(&mut loaded, &nav, chair, 200)), 0);

    let mut ai = walker();
    let mut events = tick_noon(&mut ai, &nav, chair, 2);
    let mut scene = travel_to(BAR).remove(0);
    scene.id = gid(0x205);
    ai.set_scene_package(gid(0x50), Some(scene));
    events.extend(tick_noon(&mut ai, &nav, chair, 2));
    assert_eq!(ends(&events), 0, "{events:?}");
    assert!(events.contains(&AiEvent::Change {
        actor: gid(0x50),
        package: gid(0x204)
    }));
}

/// The events of `ai` at noon over `n` ticks, with `host`.
fn noon_events(ai: &mut Ai, nav: &NavWorld, host: &mut dyn AiHost, n: usize) -> Vec<AiEvent> {
    let ready = |_: Vec3| true;
    let noon = GameTime::from_days_since_start(0.5);
    let mut events = Vec::new();
    for _ in 0..n {
        let (ev, _) = ai.tick(
            Frame {
                dt: 1.0 / 60.0,
                time: noon,
                nav,
                collision: None,
                player: Vec3::new(1500.0, 1500.0, 0.0),
                ground_ready: &ready,
            },
            host,
        );
        events.extend(ev);
    }
    events
}

fn walker(packages: Vec<Package>) -> Ai {
    let mut ai = Ai::new(AiConfig::default());
    let mut s = spec(Vec3::new(1500.0, 1500.0, 0.0));
    s.packages = packages;
    ai.add(s);
    ai
}

fn only_started(events: &[AiEvent]) {
    assert!(
        matches!(events, [AiEvent::Start { .. }]),
        "ended without arriving: {events:?}"
    );
}

fn bar_host() -> Host {
    Host {
        refs: HashMap::from([(gid(BAR), Vec3::new(2400.0, 2400.0, 0.0))]),
    }
}

#[test]
fn a_travel_with_no_way_there_does_not_end() {
    let nav = floor_nav_with(|x, _| x == 20);
    let mut ai = walker(travel_to(BAR));
    only_started(&noon_events(&mut ai, &nav, &mut bar_host(), 1500));
    // It asks again for its way, and is still on it.
    assert_eq!(ai.actors()[0].activity(), Some(Activity::Going));
}

#[test]
fn a_travel_to_a_place_not_found_does_not_end() {
    let nav = floor_nav();
    for place in [Location::NearReference(gid(0x999)), Location::Alias(3)] {
        let mut packages = travel_to(BAR);
        packages[0].location = Some(PackageLocation { place, radius: 0.0 });
        let mut ai = walker(packages);
        // An unfilled alias sends it to its editor location: it stands
        // there already.
        only_started(&noon_events(&mut ai, &nav, &mut bar_host(), 300));
    }
}

/// The way there ends at a load door: the travel is not done until the
/// actor has gone through and reached the place on the other side. The
/// same for a cell no door leads into.
#[test]
fn a_travel_ends_beyond_the_door_and_not_at_it() {
    let nav = floor_nav();
    let bed = Vec3::new(400.0, 600.0, 0.0);
    let inner = || Host {
        refs: HashMap::from([(gid(BED), bed)]),
    };
    let mut elsewhere = ElsewhereHost { inner: inner() };
    let mut in_cell = travel_to(BED);
    in_cell[0].location = Some(PackageLocation {
        place: Location::InCell(gid(0x77)),
        radius: 0.0,
    });
    for (packages, door) in [(travel_to(BED), DOOR), (in_cell, CELL_DOOR)] {
        let mut ai = walker(packages);
        only_started(&noon_events(&mut ai, &nav, &mut elsewhere, 2000));
        assert!(ai.actors()[0].feet().distance(door) < 64.0);
    }

    // Through the door: added again where the bed is.
    let mut ai = walker(travel_to(BED));
    let events = noon_events(&mut ai, &nav, &mut inner(), 2000);
    assert!(
        matches!(events[..], [AiEvent::Start { .. }, AiEvent::End { .. }]),
        "{events:?}"
    );
}

/// A travel to one who walks about goes on to where he is now: it neither
/// ends nor stays where he stood when the package began.
#[test]
fn a_travel_goes_after_a_reference_that_has_moved() {
    let nav = floor_nav();
    let then = Vec3::new(400.0, 600.0, 0.0);
    let end = |events: &[AiEvent]| {
        let ended = |e: &&AiEvent| matches!(e, AiEvent::End { .. });
        events.iter().filter(ended).count()
    };
    let mut host = bar_host();
    let mut ai = walker(travel_to(BAR));
    let mut events = noon_events(&mut ai, &nav, &mut host, 60);
    // Moved while he is on his way.
    host.refs.insert(gid(BAR), then);
    events.extend(noon_events(&mut ai, &nav, &mut host, 3000));
    assert!(ai.actors()[0].feet().distance(then) < 100.0);
    assert_eq!(ai.actors()[0].activity(), Some(Activity::Standing));
    assert_eq!(end(&events), 1, "{events:?}");
    // And after it has arrived: he sets out again, and ends only once.
    let now = Vec3::new(2400.0, 400.0, 0.0);
    host.refs.insert(gid(BAR), now);
    let events = noon_events(&mut ai, &nav, &mut host, 3000);
    assert!(ai.actors()[0].feet().distance(now) < 100.0);
    assert_eq!(end(&events), 0, "{events:?}");
}

/// One on his way to furniture he was told to use (an `Activate`) sits,
/// even as the travel's own reference walks off.
#[test]
fn a_travel_that_has_moved_does_not_take_a_walk_to_furniture_back() {
    use sky_ai::furniture::{Furniture, Marker, MarkerUse, Side};
    let nav = floor_nav();
    let chair = Vec3::new(500.0, 1500.0, 0.0);
    let mut host = bar_host();
    let mut ai = walker(travel_to(BAR));
    ai.furniture.set_cell(
        gid(0x10),
        vec![Furniture {
            reference: gid(0x300),
            markers: vec![Marker::new(chair, 0.0, MarkerUse::Sit, Side::Front)],
            bedroll: false,
            perch: false,
            keywords: Vec::new(),
            wait: 0.0,
            list: None,
        }],
    );
    noon_events(&mut ai, &nav, &mut host, 60);
    let who = ai.actors()[0].reference;
    assert!(ai.use_furniture(who, gid(0x300)));
    noon_events(&mut ai, &nav, &mut host, 60);
    host.refs.insert(gid(BAR), Vec3::new(2400.0, 400.0, 0.0));
    noon_events(&mut ai, &nav, &mut host, 1200);
    let seat = ai.actors()[0].using().map(|s| s.furniture);
    assert_eq!(seat, Some(gid(0x300)), "{:?}", ai.actors()[0].feet());
}

#[test]
fn a_fight_on_the_way_does_not_end_a_travel() {
    use sky_ai::Order;
    let nav = floor_nav();
    let mut host = bar_host();
    let mut ai = walker(travel_to(BAR));
    let mut events = noon_events(&mut ai, &nav, &mut host, 2);
    let enemy = Vec3::new(800.0, 1500.0, 0.0);
    ai.set_combat(
        gid(0x50),
        Some(Order::Go {
            goal: enemy,
            gait: Gait::Run,
            tolerance: 48.0,
            face: None,
        }),
    );
    events.extend(noon_events(&mut ai, &nav, &mut host, 600));
    assert!(ai.actors()[0].feet().distance(enemy) < 100.0);
    only_started(&events);
    // The fight over, it walks on and arrives.
    ai.set_combat(gid(0x50), None);
    let events = noon_events(&mut ai, &nav, &mut host, 2000);
    assert!(matches!(events[..], [AiEvent::End { .. }]), "{events:?}");
}

/// Markers 0x600 → 0x601 along the floor; `far` is in another space, its
/// way there being [`DOOR`].
struct PatrolHost {
    far: Option<GlobalFormId>,
}

impl AiHost for PatrolHost {
    fn conditions_pass(&mut self, _: GlobalFormId, _: &Package) -> bool {
        true
    }
    fn position_of(&mut self, r: GlobalFormId) -> Option<Vec3> {
        match r.local_id() {
            0x600 => Some(Vec3::new(1800.0, 1500.0, 0.0)),
            0x601 => Some(Vec3::new(1800.0, 1900.0, 0.0)),
            _ => None,
        }
    }
    fn linked_reference(
        &mut self,
        r: GlobalFormId,
        _: Option<GlobalFormId>,
    ) -> Option<GlobalFormId> {
        (r == gid(0x600)).then_some(gid(0x601))
    }
    fn way_to(&mut self, _: GlobalFormId, r: GlobalFormId) -> Option<Vec3> {
        if self.far == Some(r) {
            Some(DOOR)
        } else {
            self.position_of(r)
        }
    }
}

#[test]
fn a_one_way_patrol_ends_at_the_end_of_its_chain_in_its_own_space() {
    let nav = floor_nav();
    let mut packages = travel_to(0x600);
    packages[0].procedure = ProcedureKind::Patrol;
    packages[0].allow.repeat = false;

    let mut ai = walker(packages.clone());
    let events = noon_events(&mut ai, &nav, &mut PatrolHost { far: None }, 1500);
    assert!(
        matches!(events[..], [AiEvent::Start { .. }, AiEvent::End { .. }]),
        "{events:?}"
    );

    // The second marker behind a door: its coordinates are another
    // space's, not a place to walk to here.
    let mut ai = walker(packages);
    let mut host = PatrolHost {
        far: Some(gid(0x601)),
    };
    only_started(&noon_events(&mut ai, &nav, &mut host, 1500));
}

/// A movement type with a negative walk speed puts the bounds of the
/// pace the wrong way round.
#[test]
fn a_negative_walk_speed_takes_a_pace() {
    let mut s = spec(Vec3::new(1500.0, 1500.0, 0.0));
    s.capsule.movement.walk.forward = -80.0;
    let r = gid(0x50);
    let (walked, ..) = walk_as(s, 2.0, |ai, _| ai.set_pace(r, Some(70.0)), None);
    assert!(walked.is_finite(), "{walked}");
}

/// Two patrol markers on a floor with a hole in its navmesh under the
/// first, which also hangs above the ground, as markers of the opening's
/// road do.
struct Road {
    first: Vec3,
}

impl AiHost for Road {
    fn conditions_pass(&mut self, _: GlobalFormId, _: &Package) -> bool {
        true
    }
    fn position_of(&mut self, r: GlobalFormId) -> Option<Vec3> {
        match r.local_id() {
            0x60 => Some(self.first),
            0x61 => Some(Vec3::new(2500.0, 1050.0, 0.0)),
            _ => None,
        }
    }
    fn linked_reference(
        &mut self,
        r: GlobalFormId,
        _: Option<GlobalFormId>,
    ) -> Option<GlobalFormId> {
        (r == gid(0x60)).then(|| gid(0x61))
    }
}

/// Where a patrol from [`Road`] has got after a minute.
fn patrol_the_road(static_path: bool, first: Vec3, collision: Option<&mut CollisionWorld>) -> Vec3 {
    let mut road = Road { first };
    let nav = floor_nav_with(|x, y| (12..18).contains(&x) && (8..13).contains(&y));
    let mut ai = Ai::new(AiConfig::default());
    let mut package = travel_to(0x60);
    package[0].procedure = ProcedureKind::Patrol;
    package[0].allow.static_path = static_path;
    package[0].allow.repeat = false;
    let mut s = spec(Vec3::new(500.0, 1050.0, 0.0));
    s.packages = package;
    ai.add(s);
    let ready = |_: Vec3| true;
    let mut collision = collision;
    for _ in 0..60 * 60 {
        ai.tick(
            Frame {
                dt: 1.0 / 60.0,
                time: GameTime::from_days_since_start(0.5),
                nav: &nav,
                collision: collision.as_deref_mut(),
                player: Vec3::new(1500.0, 1500.0, 0.0),
                ground_ready: &ready,
            },
            &mut road,
        );
    }
    ai.actors()[0].feet()
}

#[test]
fn a_static_patrol_walks_from_marker_to_marker_off_the_navmesh() {
    let first = Vec3::new(1500.0, 1050.0, 150.0);
    let end = Vec3::new(2500.0, 1050.0, 0.0);
    let there = |at: Vec3| at.truncate().distance(end.truncate()) <= 48.0;
    // Over the navmesh alone it never gets past the hole.
    let held = patrol_the_road(false, first, None);
    assert!(held.distance(end) > 500.0, "{held}");
    // Without collision, and as a capsule.
    let walked = patrol_the_road(true, first, None);
    assert!(there(walked), "{walked}");
    let capsule = patrol_the_road(true, first, Some(&mut physics_floor()));
    assert!(there(capsule), "{capsule}");
    // A marker that is nowhere leaves the walker somewhere.
    for nowhere in [Vec3::splat(f32::NAN), Vec3::splat(f32::INFINITY)] {
        let at = patrol_the_road(true, nowhere, None);
        assert!(at.is_finite(), "{at}");
    }
}

/// Issue #450: a package change to one that sits on the same furniture
/// leaves the actor on it (the carriage driver's forcegreet, when the
/// player climbs on), its root where its clip put it: it neither gets up
/// nor walks round to the entry point to sit again.
#[test]
fn a_new_package_for_the_same_seat_leaves_the_actor_on_it() {
    let nav = floor_nav();
    let (mut ai, s, chair) = chair_ai();
    // A marker high above its floor, as the driver's bench is: the clip
    // learned at play moves its root far from the standard height.
    let seat = Seat {
        furniture: gid(0x300),
        marker: 0,
    };
    let mut m = *ai.furniture.marker(seat).expect("marker");
    m.height = 132.0;
    m.at.z += 98.0;
    m.standard_z = m.at.z;
    ai.furniture.set_cell(
        gid(0x10),
        vec![sky_ai::furniture::Furniture {
            reference: gid(0x300),
            markers: vec![m],
            bedroll: false,
            perch: false,
            keywords: Vec::new(),
            wait: 0.0,
            list: None,
        }],
    );
    let mut greet = s.packages[0].clone();
    greet.id = gid(0x204);
    ai.add(s);
    let mut ticks = 0;
    while ai.actors()[0].using().is_none() {
        tick_noon(&mut ai, &nav, chair, 1);
        ticks += 1;
        assert!(ticks < 60 * 60, "never sat");
    }
    assert!(ai.furniture.hold_height(seat, 129.0));
    tick_noon(&mut ai, &nav, chair, 1);
    let feet = ai.actors()[0].feet();

    assert!(ai.set_scene_package(gid(0x50), Some(greet)));
    for _ in 0..120 {
        tick_noon(&mut ai, &nav, chair, 1);
        let a = &ai.actors()[0];
        assert_eq!(a.using(), Some(seat), "got off");
        assert_eq!(a.feet(), feet);
    }
    assert_eq!(ai.actors()[0].package().map(|p| p.id), Some(gid(0x204)));

    // One that goes elsewhere lets the seat go.
    let mut away = travel_to(BAR).remove(0);
    away.id = gid(0x205);
    assert!(ai.set_scene_package(gid(0x50), Some(away)));
    tick_noon(&mut ai, &nav, chair, 2);
    assert_eq!(ai.actors()[0].using(), None);
    assert_eq!(ai.furniture.user(seat), None);
    assert_eq!(ai.furniture.seat_of(gid(0x50)), None);
}

/// Under load an actor is stepped less often, a second or so at a time. A
/// run does not carry it past its goal and back for ever.
#[test]
fn a_runner_stepped_a_second_at_a_time_stops_at_its_goal() {
    for physics in [false, true] {
        let nav = floor_nav();
        let mut world = physics_floor();
        let end = Vec3::new(1900.0, 1050.0, 0.0);
        let mut ai = Ai::new(AiConfig::default());
        let mut s = spec(Vec3::new(1000.0, 1050.0, 0.0));
        s.packages = travel_to(BAR);
        s.packages[0].gait = Gait::Run;
        world.set_actor(s.reference.0, s.feet, 22.0, 128.0);
        ai.add(s);
        let mut host = Host {
            refs: HashMap::from([(gid(BAR), end)]),
        };
        let ready = |_: Vec3| true;
        for _ in 0..30 {
            ai.tick(
                Frame {
                    dt: 1.0,
                    time: GameTime::from_days_since_start(0.5),
                    nav: &nav,
                    collision: physics.then_some(&mut world),
                    player: end,
                    ground_ready: &ready,
                },
                &mut host,
            );
        }
        let at = ai.actors()[0].feet();
        assert!(
            at.truncate().distance(end.truncate()) <= 64.0,
            "{physics}: {at}"
        );
    }
}

/// Issue #525: an order that keeps a heading is walked sideways and
/// backwards at the movement type's side and back speeds; a type with no
/// side speed (the wolf's) turns to its way instead of crabbing.
#[test]
fn a_kept_heading_is_walked_sideways_and_backwards() {
    use sky_ai::Order;
    let nav = floor_nav();
    let ready = |_: Vec3| true;
    let start = Vec3::new(1500.0, 1500.0, 0.0);
    // One second toward `way` from `start`, keeping the heading 0 (+x).
    let walk = |way: Vec3, side: f32| {
        let mut ai = Ai::new(AiConfig::default());
        let mut s = spec(start);
        let m = &mut s.capsule.movement;
        (m.run.forward, m.run.back, m.run.left, m.run.right) = (300.0, 100.0, side, side);
        ai.add(s);
        let mut host = Host {
            refs: HashMap::new(),
        };
        ai.set_combat(
            gid(0x50),
            Some(Order::Go {
                goal: start + way * 900.0,
                gait: Gait::Run,
                tolerance: 16.0,
                face: Some(0.0),
            }),
        );
        for _ in 0..60 {
            ai.tick(
                Frame {
                    dt: 1.0 / 60.0,
                    time: GameTime::from_days_since_start(0.5),
                    nav: &nav,
                    collision: None,
                    player: start,
                    ground_ready: &ready,
                },
                &mut host,
            );
        }
        let a = &ai.actors()[0];
        (a.feet() - start, a.yaw(), a.drive_speed())
    };
    let (moved, yaw, drive) = walk(Vec3::Y, 200.0);
    assert!(yaw.abs() < 1e-3, "{yaw}");
    assert!((moved.y - 200.0).abs() < 8.0, "{moved:?}");
    assert!((drive - 200.0).abs() < 8.0, "{drive}");
    let (moved, yaw, _) = walk(Vec3::NEG_X, 200.0);
    assert!(yaw.abs() < 1e-3, "{yaw}");
    assert!((moved.x + 100.0).abs() < 8.0, "{moved:?}");
    // No side speed: sideways it turns to its way, backwards it does not.
    let (moved, yaw, _) = walk(Vec3::Y, 0.0);
    assert!(
        (yaw - std::f32::consts::FRAC_PI_2).abs() < 0.1 && moved.y > 200.0,
        "{yaw} {moved:?}"
    );
    let (moved, yaw, _) = walk(Vec3::NEG_X, 0.0);
    assert!(yaw.abs() < 1e-3 && moved.x < -90.0, "{yaw} {moved:?}");
    // A movement type's nonsense stands, it does not fly off.
    for side in [f32::NAN, f32::INFINITY, -50.0, 1e30] {
        let (moved, yaw, _) = walk(Vec3::Y, side);
        assert!(moved.is_finite() && yaw.is_finite(), "{moved:?} {yaw}");
    }
}

/// A path that leads round a low wall its foe is seen over is followed
/// with the heading kept too, whatever the side speed: none (the wolf's),
/// or half the forward one (the frostbite spider's).
#[test]
fn a_kept_heading_does_not_pin_an_actor_to_what_its_path_goes_round() {
    use sky_ai::Order;
    use sky_physics::units::to_havok;
    let nav = floor_nav_with(|x, y| x == 14 && (13..17).contains(&y));
    let ready = |_: Vec3| true;
    for off in [0.0, 15.0, 40.0, 80.0, 130.0] {
        for side in [0.0, 150.0, 300.0] {
            let mut world = physics_floor();
            world.insert_shape(
                rapier3d::prelude::SharedShape::cuboid(
                    to_havok(45.0),
                    to_havok(195.0),
                    to_havok(30.0),
                ),
                Vec3::new(1450.0, 1500.0, 30.0),
            );
            assert!(world.settle(std::time::Duration::from_secs(5)));
            let foe = Vec3::new(1650.0, 1500.0 + off, 0.0);
            let mut s = spec(Vec3::new(1200.0, 1500.0 + off, 0.0));
            s.packages = Vec::new();
            let run = &mut s.capsule.movement.run;
            (run.forward, run.back, run.left, run.right) = (300.0, 100.0, side, side);
            world.set_actor(s.reference.0, s.feet, 22.0, 128.0);
            let mut ai = Ai::new(AiConfig::default());
            ai.add(s);
            let mut host = Host {
                refs: HashMap::new(),
            };
            // A straight run round the wall takes about two seconds.
            let there = (0..60 * 4).any(|_| {
                let to = (foe - ai.actors()[0].feet()).truncate();
                ai.set_combat(
                    gid(0x50),
                    Some(Order::Go {
                        goal: foe,
                        gait: Gait::Run,
                        tolerance: 70.0,
                        face: Some(to.y.atan2(to.x)),
                    }),
                );
                ai.tick(
                    Frame {
                        dt: 1.0 / 60.0,
                        time: GameTime::from_days_since_start(0.5),
                        nav: &nav,
                        collision: Some(&mut world),
                        player: foe,
                        ground_ready: &ready,
                    },
                    &mut host,
                );
                to.length() < 100.0
            });
            assert!(
                there,
                "off {off}, side {side}: at {}",
                ai.actors()[0].feet()
            );
        }
    }
}

/// A walker goes round the hind part of a long animal that lies across
/// its way, well past the animal's own capsule; the hull turns with it.
#[test]
fn actors_walk_round_a_long_animals_hull_which_turns_with_it() {
    let nav = floor_nav();
    let mut world = physics_floor();
    let player = Vec3::new(1500.0, 1000.0, 0.0);
    let mut ai = Ai::new(AiConfig::default());
    let mut a = spec(Vec3::new(1000.0, 2400.0, 0.0));
    a.packages = travel_to(BAR);
    // Facing +y, its rump 150 behind, onto the walker's line.
    let mut cow = spec(Vec3::new(1700.0, 2550.0, 0.0));
    cow.reference = gid(0x51);
    cow.yaw = std::f32::consts::FRAC_PI_2;
    cow.packages = Vec::new();
    for s in [&a, &cow] {
        world.set_actor(s.reference.0, s.feet, 22.0, 100.0);
    }
    let (centre, half) = (Vec3::new(0.0, 0.0, 50.0), Vec3::new(26.0, 150.0, 50.0));
    let hull = sky_physics::Hull::lying(centre, half).map(Arc::new);
    world.set_actor_hull(cow.reference.0, hull, cow.yaw);
    ai.add(a);
    ai.add(cow);
    let mut host = Host {
        refs: HashMap::from([(gid(BAR), Vec3::new(2400.0, 2400.0, 0.0))]),
    };
    let ready = |_: Vec3| true;
    let mut tick = |ai: &mut Ai, world: &mut CollisionWorld| {
        ai.tick(
            Frame {
                dt: 1.0 / 60.0,
                time: GameTime::from_days_since_start(0.5),
                nav: &nav,
                collision: Some(world),
                player,
                ground_ready: &ready,
            },
            &mut host,
        );
    };
    let (mut near, mut south) = (f32::MAX, f32::MAX);
    for _ in 0..60 * 20 {
        tick(&mut ai, &mut world);
        let feet = ai.actors()[0].feet();
        south = south.min(feet.y);
        let rump = Vec3::new(1700.0, feet.y.clamp(2426.0, 2674.0), 0.0);
        near = near.min((feet - rump).truncate().length());
    }
    assert!(near > 26.0 + 22.0 - 3.0, "into its rump: {near}");
    // Steered round it, not merely slid along it (which gets to 2377).
    assert!(south < 2370.0, "did not steer: {south}");
    let feet = ai.actors()[0].feet();
    assert!(feet.x > 2300.0, "did not get there: {feet}");
    let cow = ai.actor(gid(0x51)).expect("cow");
    let extent = |ai: &Ai, world: &CollisionWorld| {
        let at = ai.actor(gid(0x51)).expect("cow").feet();
        let hull = world.actor_hull(0x51).expect("hull");
        hull.extent(at, ai.actor(gid(0x51)).expect("cow").yaw(), at + Vec3::X)
    };
    assert!(cow.hull().is_some());
    assert!((extent(&ai, &world) - 26.0).abs() < 1.0);
    // Turned, its length lies east and the way north of it is free.
    ai.set_yaw(gid(0x51), 0.0);
    tick(&mut ai, &mut world);
    let at = ai.actor(gid(0x51)).expect("cow").feet();
    let mut p = Player::new(PlayerConfig::default(), at + Vec3::new(100.0, -200.0, 1.0));
    let north = MoveInput {
        wish: Vec2::Y,
        ..Default::default()
    };
    for _ in 0..120 {
        p.step(&mut world, &north, 1.0 / 60.0);
    }
    assert!(
        p.feet().y < at.y,
        "walked through its turned body: {}",
        p.feet()
    );
}

/// A walk from a default list waits while the player is beyond the full
/// radius: nothing would stop it at a shut gate. The actor's own does not.
#[test]
fn a_far_actor_does_not_walk_for_a_default_package() {
    let nav = floor_nav();
    for (default_list, far, walks) in [
        (false, true, true),
        (true, true, false),
        (true, false, true),
    ] {
        let mut packages = travel_to(BAR);
        packages[0].default_list = default_list;
        let mut ai = walker(packages);
        let start = ai.actors()[0].feet();
        let off = if far { 20_000.0 } else { 100.0 };
        for _ in 0..600 {
            ai.tick(
                Frame {
                    dt: 1.0 / 60.0,
                    time: GameTime::from_days_since_start(0.5),
                    nav: &nav,
                    collision: None,
                    player: start + Vec3::X * off,
                    ground_ready: &|_| true,
                },
                &mut bar_host(),
            );
        }
        let moved = ai.actors()[0].feet().distance(start);
        assert_eq!(moved > 100.0, walks, "{default_list} {far}: {moved}");
    }
}

/// A slow turner takes four seconds to turn about (the mammoth, 45
/// degrees a second): the walk does not read that as being stuck, and
/// people's 180 degrees a second still take them round a corner.
#[test]
fn a_walk_allows_for_the_time_a_turn_takes() {
    let walled = floor_nav_with(|x, y| x == 10 && y < 20);
    for (degrees, gait, seconds) in [(45.0f32, Gait::Walk, 90), (180.0, Gait::Run, 15)] {
        let mut ai = Ai::new(AiConfig::default());
        let mut s = spec(Vec3::new(500.0, 500.0, 0.0));
        s.packages = Vec::new();
        // Its way starts behind it.
        s.yaw = -std::f32::consts::FRAC_PI_2;
        let rate = degrees.to_radians();
        s.capsule.movement.turn = sky_physics::TurnRates {
            standing_walk: rate,
            standing_run: rate,
            moving_run: rate,
        };
        ai.add(s);
        let goal = Vec3::new(1600.0, 500.0, 0.0);
        ai.set_combat(
            gid(0x50),
            Some(sky_ai::Order::Go {
                goal,
                gait,
                tolerance: 40.0,
                face: None,
            }),
        );
        let mut host = Host {
            refs: HashMap::new(),
        };
        for _ in 0..60 * seconds {
            ai.tick(
                Frame {
                    dt: 1.0 / 60.0,
                    time: GameTime::from_days_since_start(0.5),
                    nav: &walled,
                    collision: None,
                    player: goal,
                    ground_ready: &|_: Vec3| true,
                },
                &mut host,
            );
        }
        let a = &ai.actors()[0];
        assert!(a.feet().distance(goal) <= 60.0, "{degrees}: {:?}", a.feet());
        assert_eq!(a.stats.paths, 1, "{degrees}");
    }
}

/// A fighter that drops to a walk on its way goes on along the path it
/// has: no new search.
#[test]
fn a_change_of_gait_keeps_the_path() {
    let nav = floor_nav();
    let mut ai = Ai::new(AiConfig::default());
    let mut s = spec(Vec3::new(500.0, 500.0, 0.0));
    s.packages = Vec::new();
    ai.add(s);
    let goal = Vec3::new(1600.0, 500.0, 0.0);
    let mut host = Host {
        refs: HashMap::new(),
    };
    for (gait, tolerance) in [(Gait::Run, 40.0), (Gait::Walk, 60.0), (Gait::Run, 40.0)] {
        ai.set_combat(
            gid(0x50),
            Some(sky_ai::Order::Go {
                goal,
                gait,
                tolerance,
                face: None,
            }),
        );
        for _ in 0..30 {
            ai.tick(
                Frame {
                    dt: 1.0 / 60.0,
                    time: GameTime::from_days_since_start(0.5),
                    nav: &nav,
                    collision: None,
                    player: goal,
                    ground_ready: &|_: Vec3| true,
                },
                &mut host,
            );
        }
    }
    assert_eq!(ai.actors()[0].stats.paths, 1);
}

/// A slow turner at a run slows into the bend to a goal close beside it,
/// where at full speed its turning circle (500 units for the mammoth's 45
/// degrees a second at 400) is wider than the way left.
#[test]
fn a_slow_turner_slows_into_the_bend_to_a_goal_beside_it() {
    let nav = floor_nav();
    for off in [40.0f32, 90.0, 150.0] {
        let mut ai = Ai::new(AiConfig::default());
        let start = Vec3::new(1500.0, 1500.0, 0.0);
        let mut s = spec(start);
        s.packages = Vec::new();
        s.yaw = 0.0;
        s.capsule.movement.run.forward = 400.0;
        let rate = 45.0f32.to_radians();
        s.capsule.movement.turn = sky_physics::TurnRates {
            standing_walk: rate,
            standing_run: rate,
            moving_run: rate,
        };
        ai.add(s);
        let goal = start + Vec3::new(0.0, off, 0.0);
        ai.set_combat(
            gid(0x50),
            Some(sky_ai::Order::Go {
                goal,
                gait: Gait::Run,
                tolerance: 24.0,
                face: None,
            }),
        );
        let mut host = Host {
            refs: HashMap::new(),
        };
        for _ in 0..60 * 4 {
            ai.tick(
                Frame {
                    dt: 1.0 / 60.0,
                    time: GameTime::from_days_since_start(0.5),
                    nav: &nav,
                    collision: None,
                    player: goal,
                    ground_ready: &|_: Vec3| true,
                },
                &mut host,
            );
        }
        let a = &ai.actors()[0];
        assert!(a.feet().distance(goal) <= 30.0, "{off}: {:?}", a.feet());
        assert_eq!(a.stats.paths, 1, "{off}");
    }
}

/// Restraint holds no one in the air, and a push still moves him.
#[test]
fn a_restrained_actor_still_falls_and_is_pushed() {
    let nav = floor_nav();
    let ready = |_: Vec3| true;
    let mut ai = Ai::new(AiConfig::default());
    let start = Vec3::new(1500.0, 1500.0, 300.0);
    ai.add(spec(start));
    let mut floor = physics_floor();
    let mut host = Host {
        refs: HashMap::new(),
    };
    let noon = GameTime::from_days_since_start(0.5);
    ai.set_restrained(&BTreeSet::from([gid(0x50)]));
    let mut ticks = |ai: &mut Ai| {
        for _ in 0..240 {
            let frame = Frame {
                dt: 1.0 / 60.0,
                time: noon,
                nav: &nav,
                collision: Some(&mut floor),
                player: start,
                ground_ready: &ready,
            };
            ai.tick(frame, &mut host);
        }
        ai.actors()[0].feet()
    };
    let down = ticks(&mut ai);
    assert!(down.z < 5.0 && down.truncate().distance(start.truncate()) < 1.0);
    ai.knock(gid(0x50), Vec3::new(600.0, 0.0, 200.0));
    let pushed = ticks(&mut ai);
    assert!(pushed.x - down.x > 100.0, "{pushed}");
    assert!(ticks(&mut ai).distance(pushed) < 1.0, "walks on");
}

/// The carriage horse's case: restrained on its way to the marker its `Sit`
/// package claimed, it still gets into harness.
#[test]
fn a_restrained_actor_still_goes_onto_the_marker_its_package_claimed() {
    use sky_ai::furniture::MarkerUse;
    // A sleeper's bed (the castle's thralls are restrained as the package
    // that has them sleep begins) and an idle marker as well.
    for (procedure, kind) in [
        (ProcedureKind::Sit, MarkerUse::Sit),
        (ProcedureKind::Sleep, MarkerUse::Sleep),
        (ProcedureKind::UseIdleMarker, MarkerUse::Stand),
    ] {
        let mut ai = restrained_on_the_way(procedure.clone(), kind, false);
        assert!(ai.actors()[0].using().is_some(), "{procedure:?}: not on it");
        // Not while the player talks to it.
        ai = restrained_on_the_way(procedure.clone(), kind, true);
        let a = &ai.actors()[0];
        assert_eq!(a.feet().truncate(), Vec2::splat(1500.0), "{procedure:?}");
    }
}

/// An actor restrained at the start of a package that has it go to a marker
/// of `kind`, `talking` with the player or not, a minute later.
fn restrained_on_the_way(
    procedure: ProcedureKind,
    kind: sky_ai::furniture::MarkerUse,
    talking: bool,
) -> Ai {
    use sky_ai::furniture::{Furniture, Marker, Side};
    let nav = floor_nav();
    let ready = |_: Vec3| true;
    let mut ai = Ai::new(AiConfig::default());
    let chair = Vec3::new(2400.0, 2400.0, 0.0);
    ai.furniture.set_cell(
        gid(0x10),
        vec![Furniture {
            reference: gid(0x300),
            markers: vec![Marker::new(chair, 0.0, kind, Side::Front)],
            bedroll: false,
            perch: false,
            keywords: Vec::new(),
            wait: 0.0,
            list: None,
        }],
    );
    let mut s = spec(Vec3::new(1500.0, 1500.0, 0.0));
    s.packages = vec![Package {
        id: gid(0x203),
        edid: "SitAtTheBar".into(),
        procedure,
        schedule: schedule(-1, 0),
        conditions: Vec::new(),
        location: Some(PackageLocation {
            place: Location::NearReference(gid(BAR)),
            radius: 300.0,
        }),
        target: None,
        gait: Gait::Walk,
        allow: Default::default(),
        tree: None,
        ignore_combat: false,
        weapon_drawn: false,
        combat_style: None,
        default_list: false,
        greet: None,
        act: None,
    }];
    ai.add(s);
    let mut host = Host {
        refs: HashMap::from([(gid(BAR), chair)]),
    };
    let noon = GameTime::from_days_since_start(0.5);
    let mut tick = |ai: &mut Ai| {
        ai.tick(
            Frame {
                dt: 1.0 / 60.0,
                time: noon,
                nav: &nav,
                collision: None,
                player: Vec3::new(1500.0, 1500.0, 0.0),
                ground_ready: &ready,
            },
            &mut host,
        );
    };
    ai.set_restrained(&BTreeSet::from([gid(0x50)]));
    ai.talk(gid(0x50), talking.then_some(0.0));
    for _ in 0..60 * 60 {
        tick(&mut ai);
    }
    ai
}

/// A host that has `target` in another space, or not (`apart`).
struct ApartHost {
    inner: Host,
    apart: bool,
}

impl AiHost for ApartHost {
    fn conditions_pass(&mut self, a: GlobalFormId, p: &Package) -> bool {
        self.inner.conditions_pass(a, p)
    }
    fn position_of(&mut self, r: GlobalFormId) -> Option<Vec3> {
        self.inner.position_of(r)
    }
    fn linked_reference(
        &mut self,
        a: GlobalFormId,
        k: Option<GlobalFormId>,
    ) -> Option<GlobalFormId> {
        self.inner.linked_reference(a, k)
    }
    fn shares_space(&mut self, _: GlobalFormId, r: GlobalFormId) -> bool {
        !(self.apart && r == gid(BAR))
    }
}

/// An actor with a package of `procedure` at and about a reference far off
/// the loaded floor, run for `seconds`: how far it walked, and the
/// triangles its searches expanded.
fn toward_far(procedure: ProcedureKind, apart: bool, seconds: u32) -> (f32, usize) {
    let nav = floor_nav();
    let start = Vec3::new(1500.0, 1500.0, 0.0);
    let follows = procedure == ProcedureKind::Follow;
    let mut package = innkeeper().remove(1);
    package.procedure = procedure;
    package.target = follows.then_some(Target::Reference(gid(BAR)));
    if follows {
        package.location = None;
    }
    let mut s = spec(start);
    s.packages = vec![package];
    let mut ai = Ai::new(AiConfig::default());
    ai.add(s);
    let mut host = ApartHost {
        inner: Host {
            refs: HashMap::from([(gid(BAR), Vec3::new(20_000.0, 1500.0, 400.0))]),
        },
        apart,
    };
    let mut nodes = 0;
    for _ in 0..60 * seconds {
        let frame = Frame {
            dt: 1.0 / 60.0,
            time: GameTime::from_days_since_start(0.5),
            nav: &nav,
            collision: None,
            player: start,
            ground_ready: &|_| true,
        };
        nodes += ai.tick(frame, &mut host).1.path_nodes;
    }
    (ai.actors()[0].feet().distance(start), nodes)
}

/// A target or a place in another space has coordinates that say nothing
/// here: nobody walks off toward them.
#[test]
fn nobody_walks_toward_the_coordinates_of_another_space() {
    for procedure in [
        ProcedureKind::Follow,
        ProcedureKind::Travel,
        ProcedureKind::Patrol,
    ] {
        let (walked, _) = toward_far(procedure.clone(), false, 5);
        assert!(walked > 200.0, "{procedure:?} here: {walked}");
        let (walked, _) = toward_far(procedure.clone(), true, 5);
        assert!(walked < 1.0, "{procedure:?} elsewhere: {walked}");
    }
}

/// At the end of the mesh, what stays off it is not searched for every
/// frame.
#[test]
fn a_follower_at_the_end_of_the_mesh_rests_between_searches() {
    let (_, long) = toward_far(ProcedureKind::Follow, false, 60);
    let (_, short) = toward_far(ProcedureKind::Follow, false, 30);
    // At most the whole floor twice a second.
    let (more, floor) = (long - short, 2 * 30 * 30);
    assert!(
        more <= 30 * 2 * floor,
        "{more} nodes in 30 s, floor {floor}"
    );
}
