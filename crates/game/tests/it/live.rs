//! The AI in the game loop ([`LiveAi`]) over the door fixture of
//! `sky_world::testutil`: an innkeeper who works in the inn by day and
//! sleeps in the town at night (another space), with the script host
//! hiding and showing her and the runtime following where she is.
//!
//! No game data and no GPU: the scene is a [`RecordingScene`].

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use glam::Vec3;
use sky_ai::navmesh::{Edge, NavMeshData, NavTri};
use sky_ai::package::Target;
use sky_ai::{
    ActorSpec, AiConfig, AiHost, GameTime, Location, Package, PackageLocation, ProcedureKind,
};
use sky_esp::testutil::{group, record, sub, tes4, zstr};
use sky_game::adapt::{CellRef, Draw, actor_key};
use sky_game::ai::{CellActor, CellAi, GameHost, Place, Places, RefCache, Ways};
use sky_game::boot::GameLog;
use sky_game::exterior::load_cell_with_refs;
use sky_game::live::{
    CellReader, LiveAi, LiveConfig, LiveFrame, People, PeopleReader, Whereabouts, ways_toward,
};
use sky_game::scripts::{CellKey, FrameInput, HostConfig, ScriptHost};
use sky_game::setup::assemble_interior;
use sky_game::sink::RecordingScene;
use sky_game::sky::SkyClock;
use sky_game::travel::SpaceKey;
use sky_game::water::WaterOptions;
use sky_loadorder::GlobalFormId;
use sky_papyrus::testutil::{Func, Script};
use sky_papyrus::{MemorySource, ObjRef, Value};
use sky_physics::{Gait, PlayerConfig};
use sky_records::package::PackageSchedule;
use sky_render::ActorRecipe;
use sky_runtime::{Runtime, form_handle};
use sky_world::magic_fixture as mx;
use sky_world::perk_fixture as px;
use sky_world::testutil::{self as fx, doors_world, gid, world_of};
use sky_world::{Transform, World};

const ACTOR: u32 = fx::INNKEEPER;
/// Her bed in town, by the inn's door outside.
const BED: Vec3 = Vec3::new(5100.0, 9100.0, 0.0);
/// Where she works in the inn.
const BAR: Vec3 = Vec3::new(50.0, 50.0, 0.0);
/// The player in town, by the inn's door.
const IN_TOWN: Vec3 = Vec3::new(5000.0, 8900.0, 0.0);

fn schedule(hour: i8, duration: i32) -> PackageSchedule {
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

/// Sleep in town 22x8 (near the town's inn door), work in the inn the
/// rest of the day.
fn packages() -> Vec<Package> {
    vec![
        Package {
            id: gid(0x1001),
            edid: "SleepInTown".into(),
            procedure: ProcedureKind::Sleep,
            schedule: schedule(22, 8 * 60),
            conditions: Vec::new(),
            location: Some(PackageLocation {
                place: Location::NearReference(gid(fx::TOWN_INN_DOOR)),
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
            id: gid(0x1002),
            edid: "WorkInInn".into(),
            procedure: ProcedureKind::Wait,
            schedule: schedule(-1, 0),
            conditions: Vec::new(),
            location: Some(PackageLocation {
                place: Location::NearEditorLocation,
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

/// The place of a package without branches.
fn own(own: Option<Place>) -> Places {
    Places {
        own,
        ..Places::default()
    }
}

fn innkeeper() -> CellActor {
    let spec = ActorSpec {
        reference: gid(ACTOR),
        packages: packages(),
        feet: BAR,
        yaw: 0.0,
        editor_cell: Some(gid(fx::INN)),
        cell: Some(gid(fx::INN)),
        capsule: PlayerConfig::default(),
        modes: Default::default(),
    };
    CellActor {
        gear: Default::default(),
        spec,
        scale: 1.0,
        recipe: None,
        project: None,
        places: [
            Some(Place {
                space: SpaceKey::Exterior(gid(fx::TOWN)),
                at: BED,
                cell: Some(gid(fx::TOWN_CELL)),
                radius: 0.0,
            }),
            Some(Place {
                space: SpaceKey::Interior(gid(fx::INN)),
                at: BAR,
                cell: Some(gid(fx::INN)),
                radius: 300.0,
            }),
        ]
        .map(own)
        .to_vec(),
        home: Some(SpaceKey::Interior(gid(fx::INN))),
        starts_dead: false,
    }
}

fn records() -> CellReader {
    Arc::new(|cell: GlobalFormId| {
        Some(CellAi {
            cell,
            navmeshes: Vec::new(),
            actors: if cell == gid(fx::INN) {
                vec![innkeeper()]
            } else {
                Vec::new()
            },
            disabled: Vec::new(),
            doors: Vec::new(),
            furniture: Vec::new(),
            inner_doors: Vec::new(),
            runes: Vec::new(),
        })
    })
}

/// An `n` × `n` floor of 100-unit cells from `origin`, at z = 0.
fn floor_mesh(id: u32, origin: Vec3, n: u32) -> NavMeshData {
    let mut vertices = Vec::new();
    for y in 0..=n {
        for x in 0..=n {
            vertices.push(origin + Vec3::new(x as f32 * 100.0, y as f32 * 100.0, 0.0));
        }
    }
    let v = |x: u32, y: u32| y * (n + 1) + x;
    let tri = |x: u32, y: u32, k: u32| (y * n + x) * 2 + k;
    let link = |ok: bool, t: u32| if ok { Edge::Local(t) } else { Edge::None };
    let mut triangles = Vec::new();
    for y in 0..n {
        for x in 0..n {
            triangles.push(NavTri {
                vertices: [v(x, y), v(x + 1, y), v(x + 1, y + 1)],
                edges: [
                    link(y > 0, tri(x, y.saturating_sub(1), 1)),
                    link(x + 1 < n, tri(x + 1, y, 1)),
                    Edge::Local(tri(x, y, 1)),
                ],
                flags: 0,
            });
            triangles.push(NavTri {
                vertices: [v(x, y), v(x + 1, y + 1), v(x, y + 1)],
                edges: [
                    Edge::Local(tri(x, y, 0)),
                    link(y + 1 < n, tri(x, y + 1, 0)),
                    link(x > 0, tri(x.saturating_sub(1), y, 0)),
                ],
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

/// [`records`] with a floor under the inn (x -600..600, y -200..1000).
fn records_with_floor() -> CellReader {
    let floor = Arc::new(floor_mesh(0x7001, Vec3::new(-600.0, -200.0, 0.0), 12));
    Arc::new(move |cell: GlobalFormId| {
        let inn = cell == gid(fx::INN);
        Some(CellAi {
            cell,
            navmeshes: if inn {
                vec![Arc::clone(&floor)]
            } else {
                Vec::new()
            },
            actors: if inn { vec![innkeeper()] } else { Vec::new() },
            disabled: Vec::new(),
            doors: Vec::new(),
            furniture: Vec::new(),
            inner_doors: Vec::new(),
            runes: Vec::new(),
        })
    })
}

/// [`records`] whose inn read also brings the load doors around it, as
/// [`LiveAi::for_world`]'s reader does (`delay`: the read takes that
/// long).
fn records_with_doors(delay: Duration) -> CellReader {
    let world = doors_world().expect("door fixture");
    world.prepare_lookups();
    let world = std::sync::Mutex::new(world);
    Arc::new(move |cell: GlobalFormId| {
        let inn = cell == gid(fx::INN);
        let doors = if inn {
            std::thread::sleep(delay);
            let w = world.lock().ok()?;
            let spaces = [
                SpaceKey::Interior(gid(fx::INN)),
                SpaceKey::Exterior(gid(fx::TOWN)),
            ];
            sky_game::routes::explore(&w, &mut sky_game::routes::SpaceGraph::new(), spaces, 48)
        } else {
            Vec::new()
        };
        Some(CellAi {
            cell,
            navmeshes: Vec::new(),
            actors: if inn { vec![innkeeper()] } else { Vec::new() },
            disabled: Vec::new(),
            doors,
            furniture: Vec::new(),
            inner_doors: Vec::new(),
            runes: Vec::new(),
        })
    })
}

fn live(reader: CellReader, patience: f32) -> LiveAi {
    LiveAi::new(
        LiveConfig {
            ai: AiConfig {
                full_radius: 2000.0,
                ..AiConfig::default()
            },
            patience,
            ..LiveConfig::default()
        },
        reader,
    )
    .expect("worker")
}

fn nat(ret: &str, params: &[(&str, &str)]) -> Func {
    Func::new(ret).params(params).native()
}

/// The natives the tests' scripts call.
fn scripts() -> MemorySource {
    let b = ("b", "Bool");
    let f = |n: &'static str| (n, "Float");
    let mut src = MemorySource::default();
    for s in [
        Script::new("Form"),
        Script::new("ObjectReference")
            .extends("Form")
            .func(
                "",
                "PlaceAtMe",
                nat(
                    "ObjectReference",
                    &[("f", "Form"), ("n", "Int"), ("p", "Bool"), b],
                ),
            )
            .func("", "Enable", nat("None", &[b]))
            .func("", "Disable", nat("None", &[b]))
            .func("", "Delete", nat("None", &[]))
            .func(
                "",
                "MoveTo",
                nat(
                    "None",
                    &[("t", "ObjectReference"), f("x"), f("y"), f("z"), b],
                ),
            ),
        Script::new("Actor")
            .extends("ObjectReference")
            .func("", "Kill", nat("None", &[("k", "Actor")]))
            .func("", "Resurrect", nat("None", &[])),
    ] {
        src.insert(s.name(), s.build());
    }
    src
}

fn host(world: &Arc<World<'static>>) -> ScriptHost {
    let mut rt = Runtime::new(
        Arc::clone(world),
        scripts(),
        GameLog::new(None).expect("log"),
    );
    rt.start_new_game().expect("startup");
    let mut h = ScriptHost::new(HostConfig::default());
    h.set_runtime(rt);
    h
}

fn drawn_actor() -> CellRef {
    CellRef {
        id: gid(ACTOR),
        draw: Some(Draw {
            model: actor_key(gid(ACTOR)),
            transform: Transform {
                position: BAR.to_array(),
                ..Transform::default()
            },
            actor: Some(Arc::new(ActorRecipe::default())),
            emittance: None,
            alternate: None,
            water: None,
            still: false,
        }),
        light: None,
        enable_parent: None,
        initially_disabled: false,
        pick: sky_game::pick::PickRole::Activate,
        base: None,
        teleport: None,
        door: false,
        activator: false,
        bench: false,
        object: None,
        level: None,
    }
}

fn inn_refs(world: &World<'_>) -> Vec<CellRef> {
    let mut refs = assemble_interior(world, gid(fx::INN), WaterOptions::default())
        .expect("inn")
        .refs;
    refs.retain(|r| r.id != gid(ACTOR));
    refs.push(drawn_actor());
    refs
}

fn town_refs(world: &World<'_>) -> Vec<CellRef> {
    let (x, y) = fx::TOWN_GRID;
    load_cell_with_refs(world, gid(fx::TOWN), x, y, true)
        .expect("town")
        .refs
}

struct Game {
    world: Arc<World<'static>>,
    host: ScriptHost,
    scene: RecordingScene,
    ai: LiveAi,
    here: SpaceKey,
    player: Vec3,
    /// Where the player looks (zero: unknown).
    view: Vec3,
    hour: f64,
    /// Another cell of the space shown.
    also: Option<GlobalFormId>,
}

impl Game {
    fn new(hour: f64) -> Game {
        Game::with(hour, records())
    }

    fn with(hour: f64, reader: CellReader) -> Game {
        Game::build(hour, reader, true, 60.0)
    }

    /// The inn with no load door out; actors wait `patience` seconds for
    /// one.
    fn doorless(hour: f64, patience: f32) -> Game {
        Game::build(hour, records(), false, patience)
    }

    fn build(hour: f64, reader: CellReader, doors: bool, patience: f32) -> Game {
        Game::build_in(
            doors_world().expect("door fixture"),
            hour,
            reader,
            doors,
            patience,
        )
    }

    fn build_in(
        world: Arc<World<'static>>,
        hour: f64,
        reader: CellReader,
        doors: bool,
        patience: f32,
    ) -> Game {
        world.prepare_lookups();
        let mut host = host(&world);
        let ai = live(reader, patience);
        ai.attach(&mut host);
        let mut refs = inn_refs(&world);
        if !doors {
            refs.retain(|r| r.teleport.is_none());
        }
        host.cell_loaded(CellKey::Interior, refs);
        Game {
            world,
            host,
            scene: RecordingScene::default(),
            ai,
            here: SpaceKey::Interior(gid(fx::INN)),
            player: Vec3::new(0.0, -100.0, 0.0),
            view: Vec3::ZERO,
            hour,
            also: None,
        }
    }

    fn cells(&self) -> Vec<(GlobalFormId, CellKey)> {
        match self.here {
            SpaceKey::Interior(c) => vec![(c, CellKey::Interior)],
            SpaceKey::Exterior(_) => vec![(gid(fx::TOWN_CELL), CellKey::Grid(fx::TOWN_GRID))],
        }
    }

    /// One frame of 1/20 s: the host, then the AI.
    fn frame(&mut self) {
        let dt = 0.05;
        self.hour += f64::from(dt) * 20.0 / 3600.0;
        self.host.frame(
            &mut self.scene,
            &FrameInput {
                dt: Duration::from_secs_f32(dt),
                clock: SkyClock::new(self.hour as f32, 20.0),
                player: self.player,
                yaw: 0.0,
            },
        );
        let mut cells = self.cells();
        cells.extend(self.also.map(|c| (c, CellKey::Grid((50, 50)))));
        let ready = |_: Vec3| true;
        self.ai.update(LiveFrame {
            world: &self.world,
            host: Some(&mut self.host),
            scene: &mut self.scene,
            collision: None,
            here: Some(self.here),
            cells: &cells,
            player: self.player,
            view: self.view,
            dt,
            time: GameTime::from_days_since_start(self.hour / 24.0),
            ground_ready: &ready,
        });
    }

    /// Frames until `done` holds (reads arrive from a worker), at most
    /// five real seconds.
    fn until(&mut self, mut done: impl FnMut(&Game) -> bool) {
        for _ in 0..500 {
            self.frame();
            if done(self) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("never happened");
    }

    fn go_to_town(&mut self) {
        self.host.cell_unloaded(CellKey::Interior);
        let refs = town_refs(&self.world);
        self.host.cell_loaded(CellKey::Grid(fx::TOWN_GRID), refs);
        self.here = SpaceKey::Exterior(gid(fx::TOWN));
        self.player = IN_TOWN;
    }

    fn go_to_inn(&mut self) {
        self.host.cell_unloaded(CellKey::Grid(fx::TOWN_GRID));
        let refs = inn_refs(&self.world);
        self.host.cell_loaded(CellKey::Interior, refs);
        self.here = SpaceKey::Interior(gid(fx::INN));
        self.player = Vec3::new(0.0, -100.0, 0.0);
    }

    fn position(&self) -> Option<Vec3> {
        self.at(ACTOR)
    }

    fn at(&self, id: u32) -> Option<Vec3> {
        self.host
            .runtime()
            .and_then(|rt| rt.position(gid(id)))
            .map(Vec3::from)
    }

    fn cell(&self) -> Option<GlobalFormId> {
        self.host
            .runtime()
            .and_then(|rt| rt.parent_cell(gid(ACTOR)))
    }

    /// Runs `innkeeper.name(args)` in the script VM, then a frame (the
    /// host applies what the script did).
    fn script(&mut self, name: &str, args: Vec<Value>) {
        let rt = self.host.runtime_mut().expect("runtime");
        let me = ObjRef::new(form_handle(gid(ACTOR)), "Actor");
        rt.vm_mut().call_method(me, name, args);
        rt.run_ops(100_000);
        self.frame();
    }

    /// A script's `MoveTo(target, dx, 0, 0)`.
    fn move_to(&mut self, target: u32, dx: f32) {
        let t = ObjRef::new(form_handle(gid(target)), "ObjectReference");
        let z = Value::Float(0.0);
        self.script(
            "MoveTo",
            vec![
                Value::Object(t),
                Value::Float(dx),
                z.clone(),
                z,
                Value::Bool(true),
            ],
        );
    }

    fn running(&self) -> bool {
        self.ai.driver.ai.actor(gid(ACTOR)).is_some()
    }

    fn shown(&self) -> bool {
        self.host.is_shown(gid(ACTOR))
    }

    fn drawn(&self) -> Option<Vec3> {
        self.scene
            .motions
            .get(&actor_key(gid(ACTOR)))
            .map(|(m, _)| m.w_axis.truncate())
    }
}

#[test]
fn by_day_the_innkeeper_runs_in_the_inn_and_the_scene_and_runtime_follow_her() {
    let mut g = Game::new(10.0);
    g.until(|g| g.ai.driver.ai.actor(gid(ACTOR)).is_some());
    assert!(g.ai.away(gid(ACTOR)).is_none());
    g.frame();
    assert!(g.host.is_shown(gid(ACTOR)));
    let key = actor_key(gid(ACTOR));
    let drawn = g.scene.motions.get(&key).map(|(m, _)| m.w_axis.truncate());
    assert_eq!(drawn, Some(BAR));
    assert_eq!(g.position(), Some(BAR), "GetPosition follows the AI");
    // A script moves her (in the inn): the AI follows.
    g.move_to(fx::INN_FRONT_DOOR, -150.0);
    let moved = Vec3::new(-150.0, 0.0, 0.0);
    let feet = g.ai.driver.ai.actor(gid(ACTOR)).map(|a| a.feet());
    assert_eq!(feet, Some(moved));
    assert_eq!(g.cell(), Some(gid(fx::INN)));
}

#[test]
fn at_night_the_innkeeper_is_in_town_and_shows_there_when_the_player_is() {
    let mut g = Game::new(23.0);
    // Her cell loads while she should be in bed in town: she was never
    // in the inn, nor in the AI here.
    g.until(|g| g.ai.away(gid(ACTOR)).is_some());
    g.frame();
    assert!(g.ai.driver.ai.actor(gid(ACTOR)).is_none());
    assert!(!g.host.is_shown(gid(ACTOR)));
    assert!(g.host.is_away(gid(ACTOR)));
    let away = g.ai.away(gid(ACTOR)).expect("away");
    assert_eq!(away.space, SpaceKey::Exterior(gid(fx::TOWN)));
    assert_eq!(away.at, BED);
    assert_eq!(g.position(), Some(BED));
    // The player walks out to town: she is there.
    g.go_to_town();
    g.until(|g| g.ai.driver.ai.actor(gid(ACTOR)).is_some());
    g.frame();
    assert!(g.host.is_shown(gid(ACTOR)));
    let drawn = g
        .scene
        .motions
        .get(&actor_key(gid(ACTOR)))
        .map(|(m, _)| m.w_axis.truncate());
    assert_eq!(drawn, Some(BED));
    // Back in the inn she is not.
    g.go_to_inn();
    g.until(|g| g.ai.pending() == 0);
    g.frame();
    assert!(!g.host.is_shown(gid(ACTOR)));
    assert!(g.ai.driver.ai.actor(gid(ACTOR)).is_none());
}

#[test]
fn in_the_morning_she_walks_back_through_the_door_near_the_player() {
    let mut g = Game::new(5.9);
    g.until(|g| g.ai.away(gid(ACTOR)).is_some());
    g.go_to_town();
    g.until(|g| g.ai.driver.ai.actor(gid(ACTOR)).is_some());
    // 06:00: her package is in the inn; the player is near, so she
    // goes through the inn's door (she sleeps right by it) and is home,
    // where she walks on from the door to the bar.
    g.until(|g| g.ai.away(gid(ACTOR)).is_none());
    g.frame();
    assert!(g.ai.driver.ai.actor(gid(ACTOR)).is_none());
    assert!(!g.host.is_shown(gid(ACTOR)));
    assert!(!g.host.is_away(gid(ACTOR)));
    assert_ne!(g.position(), Some(BAR), "she does not jump to the bar");
    g.until(|g| g.position() == Some(BAR));
    g.go_to_inn();
    g.until(|g| g.ai.driver.ai.actor(gid(ACTOR)).is_some());
    g.frame();
    assert!(g.host.is_shown(gid(ACTOR)));
}

/// Her cell loads while she is on her way through it and her package is
/// elsewhere again (Hadvar coming out of the keep ahead of the player,
/// #288): she goes on from where her way brought her, not moved there.
#[test]
fn one_on_its_way_is_not_moved_when_its_cell_loads() {
    // A read that is never in by the frame that asks for it.
    let read = records();
    let slow: CellReader = Arc::new(move |cell| {
        std::thread::sleep(Duration::from_millis(50));
        read(cell)
    });
    let mut g = Game::with(5.9, slow);
    g.until(|g| g.ai.away(gid(ACTOR)).is_some());
    g.go_to_town();
    g.until(|g| g.running());
    g.hour = 6.0;
    // Through the door and walking on to the bar, the inn not shown.
    g.until(|g| g.ai.away(gid(ACTOR)).is_none());
    assert!(g.ai.offstage(gid(ACTOR)).is_some());
    // The inn's read is in but not applied when the night's package is
    // back, so her cell is added under it.
    g.go_to_inn();
    g.frame();
    assert!(!g.running());
    std::thread::sleep(Duration::from_millis(500));
    g.hour = 5.9;
    g.frame();
    assert_eq!(g.ai.pending(), 0, "the inn's read was not applied");
    // She goes on through the door she is at, and walks from there.
    assert_ne!(g.position(), Some(BED), "moved to her bed");
}

#[test]
fn far_from_the_player_she_goes_at_once_and_comes_back_offscreen() {
    let mut g = Game::new(21.99);
    g.player = Vec3::new(9000.0, 0.0, 0.0);
    g.until(|g| g.ai.driver.ai.actor(gid(ACTOR)).is_some());
    assert!(g.ai.away(gid(ACTOR)).is_none());
    // 22:00 comes: far from the player, she leaves at once.
    g.until(|g| g.ai.away(gid(ACTOR)).is_some());
    assert!(g.ai.driver.ai.actor(gid(ACTOR)).is_none());
    // Away and unseen at 06:00, she is back at work by the offscreen
    // choice.
    g.hour = 6.5;
    g.until(|g| g.ai.away(gid(ACTOR)).is_none());
    g.until(|g| g.ai.driver.ai.actor(gid(ACTOR)).is_some());
    assert!(
        g.host.is_shown(gid(ACTOR)) || {
            g.frame();
            g.host.is_shown(gid(ACTOR))
        }
    );
}

/// The player stands at her bed in town when 22:00 comes: she does not
/// appear there out of nothing but comes out of the inn's door and walks.
#[test]
fn arriving_near_the_player_she_comes_through_the_door() {
    let mut g = Game::new(21.9);
    g.until(|g| g.running());
    g.go_to_town();
    g.player = BED;
    // She stays at work, offstage, her cell no longer shown.
    g.until(|g| !g.running() && g.ai.offstage(gid(ACTOR)).is_some());
    assert!(g.ai.away(gid(ACTOR)).is_none());
    assert!(!g.shown());
    g.until(|g| g.running());
    let door = g.at(fx::TOWN_INN_DOOR).expect("door");
    let feet = g.ai.driver.ai.actor(gid(ACTOR)).map(|a| a.feet());
    assert_eq!(feet, Some(door), "at the door, not at her bed");
    assert!(g.ai.is_visiting(gid(ACTOR)));
    // The crosshair knows who she is, to show her prompt (#374).
    assert!(g.host.base_of(gid(ACTOR)).is_some(), "a base");
    assert_eq!(g.cell(), Some(gid(fx::TOWN_CELL)));
    g.frame();
    assert!(g.shown());
    assert_eq!(g.drawn().map(|d| d.distance(door) < 10.0), Some(true));
}

/// Hours passing at once: she is where her package has her at the new
/// hour without having walked there, and back.
#[test]
fn time_passing_at_once_puts_her_where_her_package_has_her() {
    let mut g = Game::new(10.0);
    g.until(|g| g.running());
    let skip = |g: &mut Game, hour: f64| {
        g.hour = hour;
        g.ai.skip_time(
            &g.world,
            Some(&mut g.host),
            &GameTime::from_days_since_start(hour / 24.0),
        )
    };
    assert_eq!(skip(&mut g, 11.0), 0, "she is where she belongs");
    assert_eq!(skip(&mut g, 23.0), 1);
    assert!(!g.running());
    let away = g.ai.away(gid(ACTOR)).expect("in town");
    assert_eq!(away.space, SpaceKey::Exterior(gid(fx::TOWN)));
    assert_eq!(g.position(), Some(BED));
    assert_eq!(skip(&mut g, 24.0 + 9.0), 1);
    assert_eq!(g.position(), Some(BAR));
    g.until(|g| g.running());
    assert!(g.ai.away(gid(ACTOR)).is_none());
    g.frame();
    assert!(g.shown());
}

/// Hours passing at once put nobody where the player stands, and leave
/// those in a fight where they are.
#[test]
fn time_passing_at_once_spares_the_players_spot_and_fights() {
    let mut g = Game::new(10.0);
    g.until(|g| g.running());
    // The player stands at her bar; she is far across the inn.
    g.player = BAR;
    g.frame();
    let far = BAR + Vec3::new(2000.0, 0.0, 0.0);
    g.ai.driver.ai.teleport(gid(ACTOR), far);
    let skip = |g: &mut Game| {
        g.ai.skip_time(
            &g.world,
            Some(&mut g.host),
            &GameTime::from_days_since_start(11.0 / 24.0),
        )
    };
    let fight = |g: &mut Game, on: bool| {
        let rt = g.host.runtime_mut().expect("runtime");
        let player = rt.player();
        rt.set_combat_target(gid(ACTOR), on.then_some(player));
    };
    fight(&mut g, true);
    assert_eq!(skip(&mut g), 0, "in a fight");
    fight(&mut g, false);
    assert_eq!(skip(&mut g), 1);
    let at = g.position().expect("placed");
    assert!(at.distance(BAR) >= 48.0, "{at}");
    assert!(at.distance(BAR) < 256.0, "{at}");

    // Nor one coming back from another space.
    let skip_to = |g: &mut Game, hour: f64| {
        g.hour = hour;
        g.ai.skip_time(
            &g.world,
            Some(&mut g.host),
            &GameTime::from_days_since_start(hour / 24.0),
        )
    };
    assert_eq!(skip_to(&mut g, 23.0), 1);
    assert_eq!(skip_to(&mut g, 24.0 + 9.0), 1);
    let at = g.position().expect("placed");
    assert!(at.distance(BAR) >= 48.0, "{at}");
    assert!(at.distance(BAR) < 256.0, "{at}");
}

/// A script moves a running actor into another space: she goes there
/// (the runtime's cell is the target's), and stays while her package
/// holds.
#[test]
fn a_script_moves_a_running_actor_to_another_space() {
    let mut g = Game::new(10.0);
    g.until(|g| g.running());
    g.move_to(fx::TOWN_INN_DOOR, 500.0);
    let there = Vec3::new(5500.0, 9000.0, 0.0);
    assert!(!g.running());
    let away = g.ai.away(gid(ACTOR)).expect("away");
    assert_eq!(away.space, SpaceKey::Exterior(gid(fx::TOWN)));
    assert_eq!((away.at, away.cell), (there, Some(gid(fx::TOWN_CELL))));
    assert_eq!(g.cell(), Some(gid(fx::TOWN_CELL)));
    g.frame();
    assert!(!g.shown());
    // Offscreen turns pass: the script's move holds.
    for _ in 0..20 {
        g.frame();
    }
    assert_eq!(g.position(), Some(there));
    // In town she is where the script put her (and walks off to work).
    g.go_to_town();
    g.until(|g| g.running());
    g.frame();
    assert!(g.shown());
    assert_eq!(g.drawn().map(|d| d.distance(there) < 10.0), Some(true));
}

/// A script moves an actor away: it wins over the AI until her package
/// changes; moved into the shown cell, she runs there.
#[test]
fn a_script_moves_an_away_actor() {
    let mut g = Game::new(23.0);
    g.until(|g| g.ai.away(gid(ACTOR)).is_some());
    // Within the town, far from the player in the inn.
    g.move_to(fx::TOWN_INN_DOOR, 2000.0);
    let there = Vec3::new(7000.0, 9000.0, 0.0);
    for _ in 0..20 {
        g.frame();
    }
    assert_eq!(g.ai.away(gid(ACTOR)).map(|w| w.at), Some(there));
    assert_eq!(g.position(), Some(there));
    // Into the inn, where the player is.
    g.move_to(fx::INN_FRONT_DOOR, -300.0);
    g.until(|g| g.running());
    assert!(g.ai.away(gid(ACTOR)).is_none());
    assert!(!g.host.is_away(gid(ACTOR)));
    assert_eq!(g.cell(), Some(gid(fx::INN)));
    g.frame();
    assert!(g.shown());
}

/// A script moves an actor visiting the shown cell home: she leaves it.
#[test]
fn a_script_moves_a_visiting_actor_home() {
    let mut g = Game::new(23.0);
    g.until(|g| g.ai.away(gid(ACTOR)).is_some());
    g.go_to_town();
    g.until(|g| g.ai.is_visiting(gid(ACTOR)));
    g.frame();
    assert!(g.shown());
    g.move_to(fx::INN_FRONT_DOOR, -300.0);
    g.frame();
    assert!(!g.running());
    assert!(!g.ai.is_visiting(gid(ACTOR)));
    assert!(!g.shown());
    assert!(g.ai.away(gid(ACTOR)).is_none());
    assert_eq!(g.cell(), Some(gid(fx::INN)));
    assert_eq!(g.position(), Some(Vec3::new(-300.0, 0.0, 0.0)));
}

/// Whether the scene draws her, and dead.
fn drawn_dead(scene: &RecordingScene) -> Option<bool> {
    scene
        .instances
        .iter()
        .find(|i| i.model == actor_key(gid(ACTOR)))
        .map(|i| i.actor.as_ref().is_some_and(|r| r.dead))
}

#[test]
fn killed_by_a_script_she_stops_and_lies_dead_where_she_fell() {
    let mut g = Game::new(12.0);
    g.until(|g| g.running());
    g.frame();
    assert_eq!(drawn_dead(&g.scene), Some(false));
    g.script("Kill", vec![Value::None]);
    g.frame();
    assert!(!g.running(), "the dead do not run");
    assert!(g.shown());
    assert_eq!(drawn_dead(&g.scene), Some(true));
    let at = g.position().expect("placed");
    for _ in 0..20 {
        g.frame();
    }
    assert_eq!(g.position(), Some(at), "a corpse stays put");
    // Brought back, she runs again.
    g.script("Resurrect", vec![]);
    g.until(|g| g.running());
    assert_eq!(drawn_dead(&g.scene), Some(false));
}

/// Disabled while away, she does not show where she is; enabled, she
/// does.
#[test]
fn disabled_while_away_she_stays_hidden_until_enabled() {
    let mut g = Game::new(23.0);
    g.until(|g| g.ai.away(gid(ACTOR)).is_some());
    g.script("Disable", vec![Value::Bool(false)]);
    g.go_to_town();
    for _ in 0..30 {
        g.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!g.running());
    assert!(!g.shown());
    g.script("Enable", vec![Value::Bool(false)]);
    g.until(|g| g.running());
    g.frame();
    assert!(g.shown());
    assert_eq!(g.drawn(), Some(BED));
    // Disabled while visiting: she goes.
    g.script("Disable", vec![Value::Bool(false)]);
    assert!(!g.running());
    g.frame();
    assert!(!g.shown());
}

/// A cell whose read never comes: frames go on without waiting, and its
/// actors stay hidden (never shown at their record's spot).
#[test]
fn a_read_that_never_comes_does_not_hold_the_frame() {
    let (_keep, never) = std::sync::mpsc::channel::<()>();
    let never = std::sync::Mutex::new(never);
    let waited_out = Arc::new(AtomicBool::new(false));
    let gave_up = Arc::clone(&waited_out);
    let mut g = Game::with(
        10.0,
        Arc::new(move |_| {
            // A frame that waited for the read would end only here.
            let _ = never.lock().map(|rx| {
                if rx.recv_timeout(Duration::from_secs(60)).is_err() {
                    gave_up.store(true, Ordering::SeqCst);
                }
            });
            None
        }),
    );
    // And the fastest frame, which any load leaves fast and a short wait in
    // every frame does not.
    let mut fastest = Duration::MAX;
    for _ in 0..50 {
        let t = std::time::Instant::now();
        g.frame();
        fastest = fastest.min(t.elapsed());
    }
    assert!(!waited_out.load(Ordering::SeqCst), "a frame waited");
    assert!(fastest < Duration::from_millis(100), "{fastest:?}");
    assert!(g.ai.pending() > 0);
    assert!(!g.running());
    assert!(!g.shown());
    assert!(g.host.is_held(gid(ACTOR)));
}

/// With no door out and the player near, she waits at work when her
/// bed time comes; once the player has left, she goes to bed (unseen).
#[test]
fn waiting_for_a_door_she_goes_once_the_player_leaves() {
    let mut g = Game::doorless(21.95, 60.0);
    g.until(|g| g.running());
    g.until(|g| g.hour > 22.01);
    assert!(g.running(), "she waits in view");
    assert!(g.ai.away(gid(ACTOR)).is_none());
    g.go_to_town();
    g.player = Vec3::new(15000.0, -2000.0, 0.0);
    g.until(|g| g.ai.away(gid(ACTOR)).is_some_and(|w| w.at == BED));
    assert_eq!(g.position(), Some(BED));
    assert_eq!(g.cell(), Some(gid(fx::TOWN_CELL)));
}

/// Her cell unloads and loads again within one frame: the AI has it
/// read already, and she shows again (not held for ever).
#[test]
fn a_cell_reloaded_within_a_frame_shows_its_actors_again() {
    let mut g = Game::new(10.0);
    g.until(|g| g.running());
    g.frame();
    assert!(g.shown());
    g.host.cell_unloaded(CellKey::Interior);
    let refs = inn_refs(&g.world);
    g.host.cell_loaded(CellKey::Interior, refs);
    g.frame();
    g.frame();
    assert!(!g.host.is_held(gid(ACTOR)));
    assert!(g.shown());
    assert_eq!(g.ai.stats().held, 0);
}

/// She walks into the next grid cell: the runtime's cell follows
/// (`GetParentCell`).
#[test]
fn walking_into_another_grid_cell_moves_her_runtime_cell() {
    let mut g = Game::new(23.0);
    g.until(|g| g.ai.away(gid(ACTOR)).is_some());
    g.go_to_town();
    g.until(|g| g.running());
    assert_eq!(g.cell(), Some(gid(fx::TOWN_CELL)));
    g.ai.driver
        .ai
        .teleport(gid(ACTOR), Vec3::new(9000.0, 9100.0, 0.0));
    g.frame();
    assert_eq!(g.cell(), Some(gid(fx::BROKEN_CELL)));
}

/// The spaces a space is reached through, nearest first, read from the
/// load doors only: the cellar's only door leads to the inn, whose door
/// leads to the town (a door into either leads toward the cellar); the
/// town's doors (in its persistent cell) lead back in.
#[test]
fn an_interior_is_reached_through_the_spaces_its_doors_lead_to() {
    let world = doors_world().expect("door fixture");
    world.prepare_lookups();
    let mut cache = sky_game::routes::SpaceGraph::new();
    let town = SpaceKey::Exterior(gid(fx::TOWN));
    let inn = SpaceKey::Interior(gid(fx::INN));
    let cellar = SpaceKey::Interior(gid(fx::CELLAR));
    assert_eq!(ways_toward(&world, cellar, &mut cache), [inn, town]);
    let to_inn = ways_toward(&world, inn, &mut cache);
    assert!(
        to_inn.contains(&town) && to_inn.contains(&cellar),
        "{to_inn:?}"
    );
    assert_eq!(ways_toward(&world, town, &mut cache), [inn, cellar]);
}

/// No door out: once she waited, she goes to bed when the player looks
/// away from her (far enough), never while seen.
#[test]
fn with_no_door_she_goes_once_unseen_after_waiting() {
    let mut g = Game::doorless(21.99, 1.0);
    g.player = Vec3::new(0.0, -2000.0, 0.0);
    // Looking at her: she waits.
    g.view = Vec3::Y;
    g.until(|g| g.running());
    for _ in 0..200 {
        g.frame();
    }
    assert!(g.hour > 22.0);
    assert!(g.running(), "seen, she stays");
    // The player turns away.
    g.view = -Vec3::Y;
    g.until(|g| g.ai.away(gid(ACTOR)).is_some());
    assert_eq!(g.position(), Some(BED));
}

/// Issue #77: a wait for a door that ended (her package changed back)
/// does not count toward the next one: she waits her patience again.
#[test]
fn an_old_wait_for_a_door_does_not_count_again() {
    let mut g = Game::doorless(21.99, 1.0);
    g.player = Vec3::new(0.0, -2000.0, 0.0);
    g.view = Vec3::Y;
    g.until(|g| g.running());
    // Seen at 22:00, she waits half her patience...
    g.until(|g| g.hour > 22.0);
    for _ in 0..10 {
        g.frame();
    }
    // ...then her package is work again for two seconds.
    g.hour = 21.0;
    for _ in 0..40 {
        g.frame();
    }
    // 22:00 again, the player looking away: she waits anew first.
    g.hour = 22.01;
    g.view = -Vec3::Y;
    for _ in 0..10 {
        g.frame();
    }
    assert!(g.running(), "the old wait counted");
    g.until(|g| g.ai.away(gid(ACTOR)).is_some());
    assert_eq!(g.position(), Some(BED));
}

/// Issue #77: out of patience while seen, she first walks somewhere the
/// player does not see, and goes from there (never where she stood).
#[test]
fn out_of_patience_and_seen_she_walks_out_of_view_first() {
    let mut g = Game::build(21.99, records_with_floor(), false, 1.0);
    // The player looks along +x from below: the inn's west half (and
    // more than `near_view` away) is out of view.
    g.player = Vec3::new(0.0, -1100.0, 0.0);
    g.view = Vec3::X;
    g.until(|g| g.running());
    let mut last = None;
    for _ in 0..1000 {
        g.frame();
        if g.ai.away(gid(ACTOR)).is_some() {
            break;
        }
        last = g.ai.driver.ai.actor(gid(ACTOR)).map(|a| a.feet());
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(g.ai.away(gid(ACTOR)).is_some(), "she never went");
    let last = last.expect("ran");
    assert!(last.distance(BAR) > 50.0, "she went from where she stood");
    // (`last` is a frame before she went: at the edge of the view.)
    assert!(last.x < 5.0, "she went in view: {last}");
    assert_eq!(g.position(), Some(BED));
}

/// Issue #77 review: far from the player she leaves for her bed in town
/// and walks there offstage (through the inn's door), without coming
/// back to run in the inn on the way.
#[test]
fn far_from_the_player_she_walks_to_bed_offstage_without_flickering() {
    let mut g = Game::with(21.99, records_with_doors(Duration::ZERO));
    g.player = Vec3::new(9000.0, 0.0, 0.0);
    g.until(|g| g.running());
    g.until(|g| g.ai.doors_known() > 0);
    g.until(|g| !g.running());
    assert_ne!(g.position(), Some(BED), "she walks, she does not jump");
    let mut back = 0;
    for _ in 0..600 {
        g.frame();
        if g.running() {
            back += 1;
        }
        if g.position() == Some(BED) {
            break;
        }
    }
    assert_eq!(back, 0, "ran again in the inn {back} frames");
    assert_eq!(g.position(), Some(BED));
}

/// Issue #77 review: no door she can reach, patience out and unseen,
/// she goes, with the doors read, and gets to her bed.
#[test]
fn with_no_reachable_door_she_walks_to_bed_once_unseen() {
    let mut g = Game::build(21.99, records_with_doors(Duration::ZERO), false, 1.0);
    g.player = Vec3::new(0.0, -2000.0, 0.0);
    g.view = -Vec3::Y;
    g.until(|g| g.running());
    g.until(|g| g.ai.doors_known() > 0);
    g.until(|g| !g.running());
    assert_ne!(g.position(), Some(BED), "she walks, she does not jump");
    let mut back = 0;
    for _ in 0..600 {
        g.frame();
        if g.running() {
            back += 1;
        }
        if g.position() == Some(BED) {
            break;
        }
    }
    assert_eq!(back, 0, "ran again in the inn {back} frames");
    assert_eq!(g.position(), Some(BED));
}

/// The inn with a floor at `floor` and its door out at height 0, the
/// innkeeper far across it, her bed in town a location of `radius`: she
/// sets out at 22:00 and never gives up on the door.
fn walking_to_the_door(floor: f32, radius: f32) -> Game {
    let mesh = Arc::new(floor_mesh(0x7001, Vec3::new(-600.0, -200.0, floor), 12));
    let reader: CellReader = Arc::new(move |cell: GlobalFormId| {
        let inn = cell == gid(fx::INN);
        let mut actor = innkeeper();
        let bed = &mut actor.spec.packages[0].location;
        bed.as_mut().expect("a bed").radius = radius;
        if let Some(town) = actor.places[0].own.as_mut() {
            town.radius = radius;
        }
        Some(CellAi {
            cell,
            navmeshes: if inn {
                vec![Arc::clone(&mesh)]
            } else {
                Vec::new()
            },
            actors: if inn { vec![actor] } else { Vec::new() },
            disabled: Vec::new(),
            doors: Vec::new(),
            furniture: Vec::new(),
            inner_doors: Vec::new(),
            runes: Vec::new(),
        })
    });
    let mut g = Game::build(21.99, reader, true, 1.0e6);
    g.until(|g| g.running());
    let far = Vec3::new(0.0, 700.0, floor);
    g.ai.driver.ai.teleport(gid(ACTOR), far);
    g
}

/// How far from the door's origin she runs, in plan view.
fn from_the_door(g: &Game) -> Option<f32> {
    Some(g.ai.driver.ai.actor(gid(ACTOR))?.feet().truncate().length())
}

/// A walk that ended at a door goes through it: under a door whose origin
/// is below the floor (Helgen's keep's way out), and short of it by what
/// the package's location allows.
#[test]
fn a_walk_that_ends_at_a_door_goes_through_it() {
    for (floor, radius) in [(68.0, 150.0), (-68.0, 150.0), (0.0, 256.0), (0.0, 500.0)] {
        let mut g = walking_to_the_door(floor, radius);
        for _ in 0..600 {
            g.frame();
            if !g.running() {
                break;
            }
        }
        let at = from_the_door(&g);
        assert_eq!(at, None, "floor {floor}, radius {radius}");
    }
}

/// One on a floor above or below a door is not at it.
#[test]
fn a_door_a_floor_away_is_not_reached() {
    for floor in [200.0, -200.0] {
        let mut g = walking_to_the_door(floor, 150.0);
        for _ in 0..600 {
            g.frame();
        }
        let at = from_the_door(&g);
        assert!(at.is_some_and(|d| d < 200.0), "floor {floor}: {at:?}");
    }
}

/// Issue #77 review: a cell read that arrives after the cell went still
/// teaches the AI its doors.
#[test]
fn the_doors_of_a_read_dropped_on_arrival_are_kept() {
    let mut g = Game::with(10.0, records_with_doors(Duration::from_millis(300)));
    g.frame();
    g.go_to_town();
    g.until(|g| g.ai.doors_known() > 0);
}

/// So do those of a read of a cell's people that waits for the cell's own
/// when the cell goes, or a save loads.
#[test]
fn the_doors_of_a_peoples_read_never_applied_are_kept() {
    for load in [false, true] {
        let hold = Arc::new(AtomicBool::new(true));
        let held = Arc::clone(&hold);
        let cells: CellReader = Arc::new(move |cell| {
            while cell == gid(fx::TOWN_CELL) && held.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
            records()(cell)
        });
        // The first read brings the doors: the real readers share one
        // graph, and read no space twice.
        let (inn, asked) = (records_with_doors(Duration::ZERO), AtomicBool::new(false));
        let people: PeopleReader = Arc::new(move |_: GlobalFormId, _: &Whereabouts| {
            let first = !asked.swap(true, Ordering::SeqCst);
            Some(People {
                read: inn(gid(fx::INN)).filter(|_| first)?,
                persisting: Vec::new(),
            })
        });
        let mut g = Game::new(10.0);
        let cfg = LiveConfig::default();
        g.ai = LiveAi::with_readers(cfg, cells, Arc::new(|_, _| None), people).expect("worker");
        g.ai.attach(&mut g.host);
        g.go_to_town();
        g.frames();
        assert_eq!(g.ai.doors_known(), 0, "it waits");
        if load {
            g.ai.loaded(Vec::new());
        } else {
            g.go_to_inn();
            g.frame();
        }
        hold.store(false, Ordering::SeqCst);
        settle(&mut g);
        assert!(g.ai.doors_known() > 0, "a load: {load}");
    }
}

/// Issue #77 review: a visitor in the shown town, far from the player,
/// leaves for work in the inn and walks there offstage without coming
/// back to run in town on the way.
#[test]
fn a_far_visitor_walks_home_offstage_without_flickering() {
    let mut g = Game::with(5.9, records_with_doors(Duration::ZERO));
    g.until(|g| g.ai.away(gid(ACTOR)).is_some());
    g.until(|g| g.ai.doors_known() > 0);
    g.go_to_town();
    g.player = IN_TOWN + Vec3::new(9000.0, 0.0, 0.0);
    g.until(|g| g.running());
    g.until(|g| !g.running());
    assert_ne!(g.position(), Some(BAR), "she walks, she does not jump");
    let mut back = 0;
    for _ in 0..600 {
        g.frame();
        if g.running() {
            back += 1;
        }
        if g.position() == Some(BAR) {
            break;
        }
    }
    assert_eq!(back, 0, "ran again in town {back} frames");
    assert_eq!(g.position(), Some(BAR));
}

/// [`records`] whose innkeeper was placed dead ("starts dead"): the cell
/// read keeps her (so a resurrection can bring her back), marked dead.
fn records_dead_innkeeper() -> CellReader {
    let world = doors_world().expect("door fixture");
    world.prepare_lookups();
    let world = std::sync::Mutex::new(world);
    Arc::new(move |cell: GlobalFormId| {
        let inn = cell == gid(fx::INN);
        let mut actors = Vec::new();
        if inn {
            let w = world.lock().ok()?;
            let placed = [sky_world::ActorInstance {
                level: 1,
                reference: gid(ACTOR),
                base: gid(fx::INNKEEPER_BASE),
                appearance: Arc::new(sky_world::Appearance {
                    traits: gid(fx::INNKEEPER_BASE),
                    race: gid(fx::INNKEEPER_BASE),
                    female: true,
                    skeleton: String::new(),
                    behavior: None,
                    weight: 0.5,
                    height: 1.0,
                    parts: Vec::new(),
                    face_tris: Vec::new(),
                    skin_tone: None,
                    hair_color: None,
                    face_paint: None,
                    face_morphs: None,
                    weapon: None,
                    ranged: None,
                    left: None,
                    armor: Vec::new(),
                    decapitation: None,
                }),
                transform: Transform {
                    position: BAR.to_array(),
                    ..Transform::default()
                },
                flags: sky_world::RefFlags {
                    starts_dead: true,
                    ..Default::default()
                },
                ragdoll: Arc::from([]),
            }];
            let read = CellAi::read(&w, cell, &placed, PlayerConfig::default());
            let corpse = read
                .actors
                .iter()
                .find(|a| a.spec.reference == gid(ACTOR))
                .expect("the corpse is read");
            assert!(corpse.starts_dead, "read as dead");
            actors.push(CellActor {
                starts_dead: true,
                ..innkeeper()
            });
        }
        Some(CellAi {
            cell,
            navmeshes: Vec::new(),
            actors,
            disabled: Vec::new(),
            doors: Vec::new(),
            furniture: Vec::new(),
            inner_doors: Vec::new(),
            runes: Vec::new(),
        })
    })
}

/// Placed dead, she lies still; resurrected by a script, she runs her
/// packages.
#[test]
fn placed_dead_she_runs_once_resurrected() {
    let mut g = Game::with(12.0, records_dead_innkeeper());
    // The runtime has her dead as her record says.
    g.script("Kill", vec![Value::None]);
    for _ in 0..30 {
        g.frame();
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(!g.running(), "the dead do not run");
    g.script("Resurrect", vec![]);
    g.until(|g| g.running());
}

/// Her sword and armor.
fn gear() -> sky_game::combat::Gear {
    use sky_world::actors::{EquippedWeapon, WeaponInfo, WornArmor};
    sky_game::combat::Gear {
        weapon: Some(EquippedWeapon {
            form: gid(0x9000),
            info: WeaponInfo {
                damage: 7,
                animation_type: 1,
                reach: 1.0,
                ..WeaponInfo::default()
            },
        }),
        armor: vec![WornArmor {
            rating: 1000,
            armor_type: 0,
            slots: 4,
            weight: 0.0,
            form: None,
        }],
        ..Default::default()
    }
}

fn records_armed() -> CellReader {
    Arc::new(|cell: GlobalFormId| {
        Some(CellAi {
            cell,
            navmeshes: Vec::new(),
            actors: if cell == gid(fx::INN) {
                vec![CellActor {
                    gear: gear(),
                    ..innkeeper()
                }]
            } else {
                Vec::new()
            },
            disabled: Vec::new(),
            doors: Vec::new(),
            furniture: Vec::new(),
            inner_doors: Vec::new(),
            runes: Vec::new(),
        })
    })
}

/// Visiting the town, she fights with what her record gives her.
#[test]
fn a_visitor_keeps_her_gear() {
    let mut g = Game::with(23.0, records_armed());
    g.until(|g| g.ai.away(gid(ACTOR)).is_some());
    g.go_to_town();
    g.until(|g| g.ai.is_visiting(gid(ACTOR)));
    assert!(g.running());
    assert_eq!(g.ai.driver.combat.gear(gid(ACTOR)), Some(&gear()));
}

/// Back from away (her cell not shown), she still has her gear.
#[test]
fn back_from_away_she_keeps_her_gear() {
    let mut g = Game::with(21.99, records_armed());
    g.player = Vec3::new(9000.0, 0.0, 0.0);
    g.until(|g| g.running());
    g.until(|g| g.ai.away(gid(ACTOR)).is_some());
    assert_eq!(g.ai.driver.combat.gear(gid(ACTOR)), None, "forgotten away");
    g.hour = 6.5;
    g.until(|g| g.ai.away(gid(ACTOR)).is_none());
    g.until(|g| g.running());
    assert_eq!(g.ai.driver.combat.gear(gid(ACTOR)), Some(&gear()));
}

/// Moved away mid-fight, she is out of combat for the scripts.
#[test]
fn leaving_mid_fight_ends_her_combat() {
    let mut g = Game::with(10.0, records_armed());
    g.until(|g| g.running());
    let player = g.host.runtime().expect("runtime").player();
    // A loaded save (or anything outside the AI) has her fighting.
    let rt = g.host.runtime_mut().expect("runtime");
    rt.set_combat_target(gid(ACTOR), Some(player));
    g.frame();
    let fighter = g.ai.driver.combat.fighter(gid(ACTOR)).expect("fighter");
    assert_eq!(fighter.target, Some(player), "the fight goes on");
    let rt = g.host.runtime().expect("runtime");
    assert_eq!(rt.combat_target(gid(ACTOR)), Some(player));
    g.move_to(fx::TOWN_INN_DOOR, 500.0);
    assert!(!g.running());
    g.frame();
    let rt = g.host.runtime().expect("runtime");
    assert_eq!(rt.combat_target(gid(ACTOR)), None);
}

/// Game settings are read when the game starts, never in a frame (a read
/// walks every plugin's settings).
#[test]
fn no_game_settings_are_read_in_a_frame() {
    let mut g = Game::with(10.0, records_armed());
    let reads = g.world.settings_reads();
    g.until(|g| g.running());
    for _ in 0..40 {
        g.frame();
    }
    assert_eq!(g.world.settings_reads(), reads);
}

// ------------------------------------------------------------ summons

/// A creature with a race, in a second plugin (the doors fixture's
/// actors have none, so cannot be drawn).
const SUMMONED: u32 = 0x800;
const SUMMONED_RACE: u32 = 0x801;

fn summoned_plugin() -> Vec<u8> {
    use sky_esp::testutil::{group, record, sub, tes4, zstr};
    let mut f = tes4(0, 0, &[], None);
    f.extend(group(
        *b"RACE",
        0,
        &record(
            b"RACE",
            0,
            SUMMONED_RACE,
            &[
                sub(b"EDID", &zstr("SummonRace")),
                sub(b"MNAM", &[]),
                sub(b"ANAM", &zstr("Actors/Character/skeleton.nif")),
            ]
            .concat(),
        ),
    ));
    f.extend(group(
        *b"NPC_",
        0,
        &record(
            b"NPC_",
            0,
            SUMMONED,
            &[
                sub(b"EDID", &zstr("Atronach")),
                sub(b"RNAM", &SUMMONED_RACE.to_le_bytes()),
            ]
            .concat(),
        ),
    ));
    f
}

/// The inn with a creature to summon.
fn summoning_game() -> Game {
    let world = sky_world::testutil::world_of(vec![
        ("Doors.esm", sky_world::testutil::doors_plugin()),
        ("Summons.esp", summoned_plugin()),
    ])
    .expect("fixture");
    Game::build_in(world, 10.0, records(), true, 60.0)
}

fn summon_state(id: GlobalFormId, caster: GlobalFormId, left: f32) -> sky_save::SummonState {
    sky_save::SummonState {
        creature: id,
        caster,
        left,
    }
}

impl Game {
    /// A creature made at play beside the inn's door, as a summon spell
    /// makes one, with the AI told it is a save's summon to bring back.
    fn made_summon(&mut self, left: f32) -> GlobalFormId {
        let rt = self.host.runtime_mut().expect("runtime");
        let player = rt.player();
        let id = rt
            .place_at(GlobalFormId::new(1, SUMMONED), player, 1)
            .expect("placed");
        rt.set_reference_location(id, [100.0, 0.0, 0.0], [0.0; 3], gid(fx::INN));
        self.ai
            .restore_summons(vec![summon_state(id, player, left)]);
        id
    }

    fn summoner(&self, id: GlobalFormId) -> Option<GlobalFormId> {
        self.ai.driver.combat.summoner(id)
    }

    /// Saves as the viewer does: the runtime and the game's state, then
    /// reads it back over `world`'s load order.
    fn saved(&mut self) -> sky_save::SaveGame {
        let world = sky_game::saves::world_state(Some(&self.ai), None);
        let mut save = sky_save::SaveGame {
            runtime: self.host.runtime_mut().expect("runtime").snapshot(),
            world,
            ..Default::default()
        };
        save.runtime.vm = Default::default();
        let bytes = sky_save::write(&save, self.world.load_order());
        sky_save::read(&bytes, self.world.load_order())
            .expect("reads")
            .0
    }

    /// Loads `save` as the session does.
    fn load(&mut self, save: sky_save::SaveGame) {
        self.ai.drop_summons(Some(&mut self.host));
        self.ai.forget_fights();
        sky_game::saves::apply_world(save.world, Some(&mut self.ai), None);
        let mut rt = Runtime::new(
            Arc::clone(&self.world),
            scripts(),
            GameLog::new(None).expect("log"),
        );
        rt.restore(&save.runtime);
        self.host.load_runtime(rt, None, true);
    }
}

#[test]
fn a_summon_of_a_save_comes_back_at_its_casters_side_with_its_time_left() {
    let mut a = summoning_game();
    a.until(|g| g.running());
    let id = a.made_summon(20.0);
    let player = a.host.runtime().expect("runtime").player();
    a.until(|g| g.summoner(id) == Some(player));
    assert!(a.host.is_shown(id), "drawn again");
    assert!(a.host.base_of(id).is_some(), "with a base to name it");
    assert!(a.ai.driver.ai.actor(id).is_some(), "its AI runs");
    assert_eq!(a.ai.summons_restoring(), 0);
    // A second goes by; the save keeps what is left, and the reference
    // as any made at play.
    for _ in 0..20 {
        a.frame();
    }
    let save = a.saved();
    let [s] = save.world.summons[..] else {
        panic!("{:?}", save.world.summons);
    };
    assert_eq!((s.creature, s.caster), (id, player));
    assert!((17.5..19.5).contains(&s.left), "{}", s.left);
    assert!(save.runtime.refs.iter().any(|r| r.id == id));

    // A new game loads it: the creature is a summon again, with the time
    // the save had left, the summon list was not lost on the way.
    let mut b = summoning_game();
    b.until(|g| g.running());
    b.load(save);
    assert!(b.host.runtime().expect("runtime").base_of(id).is_some());
    b.until(|g| g.summoner(id) == Some(player));
    assert!(b.host.is_shown(id));
    let [now] = b.ai.summon_states()[..] else {
        panic!("{:?}", b.ai.summon_states());
    };
    assert!((s.left - 1.0..=s.left).contains(&now.left), "{}", now.left);
    // A save right after the load loses none either.
    let again = b.saved();
    assert_eq!(again.world.summons.len(), 1);
    // Its time up, it goes and its reference with it.
    b.until(|g| g.summoner(id).is_none());
    b.frame();
    b.frame();
    assert!(b.host.runtime().expect("runtime").base_of(id).is_none());
    assert!(b.ai.driver.ai.actor(id).is_none());
}

#[test]
fn a_summon_that_died_before_the_save_is_not_brought_back() {
    let mut a = summoning_game();
    a.until(|g| g.running());
    let id = a.made_summon(20.0);
    let player = a.host.runtime().expect("runtime").player();
    a.until(|g| g.summoner(id) == Some(player));
    a.host.runtime_mut().expect("runtime").kill(id, None);
    let save = a.saved();
    // It was listed (so that its reference leaves with it), fading.
    assert_eq!(save.world.summons.len(), 1);
    let mut b = summoning_game();
    b.until(|g| g.running());
    b.load(save);
    for _ in 0..10 {
        b.frame();
    }
    assert_eq!(b.summoner(id), None);
    assert!(b.host.runtime().expect("runtime").base_of(id).is_none());
    assert_eq!(b.ai.summons_restoring(), 0);
}

#[test]
fn a_summon_whose_cell_never_shows_is_taken_out_of_the_game() {
    let mut a = summoning_game();
    a.until(|g| g.running());
    let id = a.made_summon(20.0);
    // Its reference is in a cell the AI never shows.
    a.host
        .runtime_mut()
        .expect("runtime")
        .set_reference_location(id, [0.0; 3], [0.0; 3], gid(fx::CELLAR));
    a.frame();
    assert_eq!(a.ai.summons_restoring(), 1);
    assert_eq!(a.ai.summon_states().len(), 1, "a save keeps it meanwhile");
    // Waiting costs nothing but time; a load that comes first drops it.
    for _ in 0..(11.0 / 0.05) as usize {
        a.frame();
    }
    assert_eq!(a.ai.summons_restoring(), 0);
    assert!(a.host.runtime().expect("runtime").base_of(id).is_none());
}

#[test]
fn a_load_drops_the_summons_still_waiting_for_their_cell() {
    let mut a = summoning_game();
    a.until(|g| g.running());
    let id = a.made_summon(20.0);
    a.host
        .runtime_mut()
        .expect("runtime")
        .set_reference_location(id, [0.0; 3], [0.0; 3], gid(fx::CELLAR));
    a.frame();
    assert_eq!(a.ai.summons_restoring(), 1);
    a.ai.drop_summons(Some(&mut a.host));
    assert_eq!(a.ai.summons_restoring(), 0);
    assert!(a.host.runtime().expect("runtime").base_of(id).is_none());
}

#[test]
fn a_summon_whose_caster_is_gone_is_taken_out_of_the_game() {
    let mut a = summoning_game();
    a.until(|g| g.running());
    let id = a.made_summon(20.0);
    // Its caster's plugin was gone when the save loaded: the null form.
    a.ai.restore_summons(vec![summon_state(id, GlobalFormId::NULL, 20.0)]);
    for _ in 0..5 {
        a.frame();
    }
    assert_eq!(a.ai.summons_restoring(), 0);
    assert_eq!(a.summoner(id), None);
    assert!(a.host.runtime().expect("runtime").base_of(id).is_none());
}

#[test]
fn a_load_without_an_ai_takes_the_saved_summons_out_of_the_game() {
    let mut a = summoning_game();
    a.until(|g| g.running());
    let id = a.made_summon(20.0);
    let world = sky_save::WorldState {
        summons: vec![summon_state(
            id,
            a.host.runtime().expect("rt").player(),
            20.0,
        )],
        ..Default::default()
    };
    let rt = a.host.runtime_mut().expect("runtime");
    assert!(rt.base_of(id).is_some());
    sky_game::saves::drop_summons_without_ai(&world, rt);
    assert!(rt.base_of(id).is_none());
}

#[test]
fn a_save_with_two_summons_of_a_caster_brings_back_both() {
    // (Twin Souls: the save kept what the limit allowed.)
    let mut a = summoning_game();
    a.until(|g| g.running());
    let player = a.host.runtime().expect("runtime").player();
    let rt = a.host.runtime_mut().expect("runtime");
    let ids: Vec<GlobalFormId> = (0..2)
        .map(|i| {
            let id = rt
                .place_at(GlobalFormId::new(1, SUMMONED), player, 1)
                .expect("placed");
            rt.set_reference_location(
                id,
                [100.0 + 60.0 * i as f32, 0.0, 0.0],
                [0.0; 3],
                gid(fx::INN),
            );
            id
        })
        .collect();
    a.ai.restore_summons(
        ids.iter()
            .map(|&id| summon_state(id, player, 30.0))
            .collect(),
    );
    a.until(|g| ids.iter().all(|&id| g.summoner(id) == Some(player)));
    assert_eq!(a.ai.driver.combat.summons().len(), 2);
    assert!(a.ai.driver.combat.take_dismissed().is_empty());
}

// ------------------------------------------------------------- ragdolls

/// She fights the player, and a strong push lands.
fn thrown_down() -> Game {
    let mut g = Game::with(10.0, records_armed());
    g.until(|g| g.running());
    let rt = g.host.runtime_mut().expect("runtime");
    let player = rt.player();
    rt.set_combat_target(gid(ACTOR), Some(player));
    g.frame();
    g.frame();
    let rt = g.host.runtime_mut().expect("runtime");
    rt.push_actor_away(player, gid(ACTOR), 15.0);
    for _ in 0..10 {
        g.frame();
        if g.fallen() {
            break;
        }
    }
    g
}

impl Game {
    fn fallen(&self) -> bool {
        self.host
            .runtime()
            .is_some_and(|rt| rt.is_ragdolled(gid(ACTOR)))
    }
}

#[test]
fn thrown_down_she_stops_lies_as_a_ragdoll_and_gets_up_to_fight_again() {
    let mut g = thrown_down();
    assert!(g.fallen(), "a strong push throws her down");
    g.frame();
    assert!(!g.running(), "the AI does not run her while she lies");
    assert_eq!(drawn_dead(&g.scene), Some(true), "drawn as a ragdoll");
    let player = g.host.runtime().expect("runtime").player();
    assert_eq!(
        g.host.runtime().expect("runtime").combat_target(gid(ACTOR)),
        None,
        "she fights nobody while she lies"
    );
    // No collision here to make her ragdoll: she gets up after waiting.
    let at = g.position().expect("placed");
    g.until(|g| g.running());
    assert!(!g.fallen());
    assert_eq!(g.position(), Some(at), "she gets up where she lay");
    g.frame();
    assert_eq!(drawn_dead(&g.scene), Some(false), "drawn standing again");
    let fighter = g.ai.driver.combat.fighter(gid(ACTOR)).expect("fighter");
    assert_eq!(fighter.target, Some(player), "back at her foe");
}

#[test]
fn killed_while_down_she_stays_a_corpse() {
    let mut g = thrown_down();
    assert!(g.fallen());
    g.script("Kill", vec![Value::None]);
    for _ in 0..80 {
        g.frame();
    }
    assert!(!g.fallen(), "the dead are not down, they are dead");
    assert!(!g.running(), "she does not get up");
    assert_eq!(drawn_dead(&g.scene), Some(true));
}

#[test]
fn a_cell_that_goes_while_she_lies_lets_the_runtime_forget_her_fall() {
    let mut g = thrown_down();
    assert!(g.fallen());
    g.go_to_town();
    for _ in 0..80 {
        g.frame();
    }
    assert!(!g.fallen());
}

fn lying_body(node: u32, at: Vec3) -> sky_physics::RagdollBodyState {
    sky_physics::RagdollBodyState {
        node,
        position: at,
        rotation: glam::Quat::IDENTITY,
        velocity: Vec3::ZERO,
        spin: Vec3::ZERO,
    }
}

/// A ragdoll left for an actor that got up on the frame of the save is not
/// kept (it would be applied to a standing one); a dead one's is.
#[test]
fn a_living_actors_ragdoll_is_left_out_of_a_save_a_dead_ones_is_kept() {
    let mut g = Game::with(10.0, records_armed());
    g.until(|g| g.running());
    let lying = || {
        vec![sky_physics::RagdollState {
            key: gid(ACTOR).0,
            bodies: vec![lying_body(1, Vec3::new(400.0, 200.0, 6.0))],
            asleep: true,
        }]
    };
    let mut world = sky_game::saves::world_state(Some(&g.ai), None);
    world.ragdolls = lying();
    let (save, _) =
        sky_game::saves::capture(&mut g.host, None, world, "test", &|_| None).expect("running");
    assert!(save.world.ragdolls.is_empty(), "she is up");
    g.script("Kill", vec![Value::None]);
    for _ in 0..10 {
        g.frame();
    }
    let mut world = sky_game::saves::world_state(Some(&g.ai), None);
    world.ragdolls = lying();
    let (save, _) =
        sky_game::saves::capture(&mut g.host, None, world, "test", &|_| None).expect("running");
    assert_eq!(save.world.ragdolls.len(), 1, "her corpse keeps its ragdoll");
}

/// Who is down is not saved: she is saved standing where her ragdoll
/// lies, with no ragdoll kept for a living actor, and comes back running
/// there.
#[test]
fn saved_while_down_she_comes_back_standing_where_she_lay() {
    let mut g = thrown_down();
    assert!(g.fallen());
    let mut world = sky_game::saves::world_state(Some(&g.ai), None);
    world.ragdolls = vec![sky_physics::RagdollState {
        key: gid(ACTOR).0,
        bodies: vec![
            lying_body(1, Vec3::new(400.0, 200.0, 40.0)),
            lying_body(2, Vec3::new(430.0, 200.0, 6.0)),
        ],
        asleep: true,
    }];
    let lay = g.position();
    let feet = |id| (id == gid(ACTOR)).then_some(Vec3::new(400.0, 200.0, 6.0));
    let (mut save, _) =
        sky_game::saves::capture(&mut g.host, None, world, "test", &feet).expect("running");
    assert!(save.world.ragdolls.is_empty(), "no ragdoll for the living");
    assert_eq!(g.position(), lay, "the live runtime is not moved");
    assert!(g.fallen(), "and she is still down");
    save.runtime.vm = Default::default();
    let bytes = sky_save::write(&save, g.world.load_order());
    let save = sky_save::read(&bytes, g.world.load_order())
        .expect("reads")
        .0;
    assert!(save.world.ragdolls.is_empty());
    g.load(save);
    assert!(!g.fallen(), "nobody is down after a load");
    assert_eq!(g.position(), Some(Vec3::new(400.0, 200.0, 6.0)));
    g.until(|g| g.running());
    assert_eq!(drawn_dead(&g.scene), Some(false));
    assert!(!g.fallen());
}

// ------------------------------------------------------------- crime

/// Another of her crime faction, looking on.
const WITNESS: u32 = fx::INNKEEPER_BASE;

fn crime_faction() -> GlobalFormId {
    GlobalFormId::new(2, px::CRIME_FACTION)
}

/// The player, in the inn (or, at `night`, in town), has hit her once,
/// seen by another of her faction: an assault.
fn assaulted(night: bool) -> Game {
    let reader: CellReader = Arc::new(move |cell: GlobalFormId| {
        let mut witness = innkeeper();
        witness.spec.reference = gid(WITNESS);
        witness.spec.packages = Vec::new();
        let (stage, near) = if night {
            (fx::TOWN_CELL, BED)
        } else {
            (fx::INN, BAR)
        };
        witness.spec.feet = near + Vec3::new(0.0, 200.0, 0.0);
        witness.spec.yaw = std::f32::consts::PI;
        witness.places = Vec::new();
        Some(CellAi {
            cell,
            navmeshes: Vec::new(),
            actors: [
                (cell == gid(fx::INN)).then(innkeeper),
                (cell == gid(stage)).then_some(witness),
            ]
            .into_iter()
            .flatten()
            .collect(),
            disabled: Vec::new(),
            doors: Vec::new(),
            furniture: Vec::new(),
            inner_doors: Vec::new(),
            runes: Vec::new(),
        })
    });
    let world = sky_world::testutil::world_of(vec![
        ("Doors.esm", sky_world::testutil::doors_plugin()),
        ("Magic.esp", mx::magic_plugin(None)),
        ("Perks.esp", px::perk_plugin()),
    ])
    .expect("world");
    let hour = if night { 23.0 } else { 10.0 };
    let mut g = Game::build_in(world, hour, reader, true, 60.0);
    if night {
        g.until(|g| g.ai.away(gid(ACTOR)).is_some());
        g.go_to_town();
    }
    g.until(|g| g.running());
    let faction = crime_faction();
    let rt = g.host.runtime_mut().expect("runtime");
    for id in [ACTOR, WITNESS] {
        rt.set_crime_faction(gid(id), Some(faction));
        rt.set_actor_value(gid(id), "Health", 500.0);
        rt.set_actor_value(gid(id), "Confidence", 4.0);
    }
    for _ in 0..40 {
        g.frame();
    }
    let at = g.position().expect("placed");
    g.player = at - Vec3::new(70.0, 0.0, 0.0);
    for _ in 0..20 {
        g.frame();
    }
    let rt = g.host.runtime_mut().expect("runtime");
    let p = rt.player();
    rt.set_actor_value(p, "UnarmedDamage", 20.0);
    g.ai.driver
        .player_attack(rt, g.player, 0.0, false)
        .expect("in reach");
    for _ in 0..30 {
        g.frame();
    }
    assert_eq!(g.bounty(), 40, "an assault");
    g
}

impl Game {
    fn bounty(&mut self) -> u32 {
        let rt = self.host.runtime_mut().expect("runtime");
        rt.crime_gold(crime_faction()).total()
    }

    /// The player's damage runs out her health.
    fn finish_her(&mut self) {
        let rt = self.host.runtime_mut().expect("runtime");
        let p = rt.player();
        rt.damage_health(gid(ACTOR), Some(p), 1000.0);
        assert!(rt.is_dead(gid(ACTOR)));
        for _ in 0..10 {
            self.frame();
        }
    }
}

/// A damage effect of the player's kills her after the last blow.
#[test]
fn she_dies_of_a_lingering_spell_it_is_murder() {
    let mut g = assaulted(false);
    let rt = g.host.runtime_mut().expect("runtime");
    let player = rt.player();
    // A few points of health left of the 500.
    rt.damage_actor_value(gid(ACTOR), "Health", 470.0);
    let item = rt
        .magic_item(GlobalFormId::new(1, mx::BURNING))
        .expect("burning");
    rt.apply_magic(sky_runtime::magic::Cast {
        item: &item,
        target: gid(ACTOR),
        caster: Some(player),
        seconds: None,
        splash: false,
    });
    assert!(!rt.is_dead(gid(ACTOR)));
    for _ in 0..100 {
        g.frame();
    }
    let rt = g.host.runtime().expect("runtime");
    assert!(rt.is_dead(gid(ACTOR)));
    assert_eq!(g.bounty(), 1040);
}

/// Thrown down, the AI does not run her; she is here all the same.
#[test]
fn she_dies_while_thrown_down_it_is_murder() {
    let mut g = assaulted(false);
    let rt = g.host.runtime_mut().expect("runtime");
    let player = rt.player();
    rt.push_actor_away(player, gid(ACTOR), 15.0);
    for _ in 0..10 {
        g.frame();
        if g.fallen() {
            break;
        }
    }
    assert!(g.fallen() && !g.running());
    g.finish_her();
    assert_eq!(g.bounty(), 1040);
}

/// Damage that runs on once the player has left has no witness.
#[test]
fn she_dies_after_the_player_left_it_is_not_seen() {
    let mut g = assaulted(false);
    g.go_to_town();
    g.frame();
    g.finish_her();
    assert_eq!(g.bounty(), 40);
}

/// Nor does one in a part of the worldspace that is not loaded.
#[test]
fn she_dies_far_off_in_the_same_worldspace_it_is_not_seen() {
    for (far, bounty) in [(false, 1040), (true, 40)] {
        let mut g = assaulted(true);
        if far {
            let at = BED + Vec3::new(100_000.0, 0.0, 0.0);
            let rt = g.host.runtime_mut().expect("runtime");
            rt.set_reference_placement(gid(ACTOR), at.to_array(), [0.0; 3]);
        }
        g.finish_her();
        assert_eq!(g.bounty(), bounty, "far: {far}");
    }
}

/// Sleeping and waiting near a summon: the player's own is no enemy unless
/// it fights the player, another's is one as its summoner is.
#[test]
fn a_summon_is_an_enemy_as_its_summoner_is() {
    let mut a = summoning_game();
    a.until(|g| g.running());
    let id = a.made_summon(20.0);
    let player = a.host.runtime().expect("runtime").player();
    a.until(|g| g.summoner(id) == Some(player));
    // As the atronachs are.
    a.host
        .runtime_mut()
        .expect("runtime")
        .set_actor_value(id, "Aggression", 2.0);
    let feet = a.ai.driver.ai.actor(id).expect("runs").feet();
    let threatened = |g: &Game| {
        g.ai.threatened(g.host.runtime().expect("runtime"), feet, 16.0)
    };
    assert!(!threatened(&a), "the player's own");
    let rt = a.host.runtime_mut().expect("runtime");
    rt.set_combat_target(id, Some(player));
    assert!(threatened(&a), "it fights the player");
    let rt = a.host.runtime_mut().expect("runtime");
    rt.set_combat_target(id, None);

    // The innkeeper's: none while she is at peace with the player.
    a.ai.driver.combat.drop_summons();
    a.ai.driver.combat.summoned(id, gid(ACTOR), 20.0);
    assert!(!threatened(&a));
    let rt = a.host.runtime_mut().expect("runtime");
    rt.set_combat_target(gid(ACTOR), Some(player));
    assert!(threatened(&a), "its summoner fights the player");
}

/// Hours passing at once use up a summon's time.
#[test]
fn time_passing_at_once_uses_up_a_summons_time() {
    let mut a = summoning_game();
    a.until(|g| g.running());
    let id = a.made_summon(60.0);
    let player = a.host.runtime().expect("runtime").player();
    a.until(|g| g.summoner(id) == Some(player));
    // As the atronachs are.
    a.host
        .runtime_mut()
        .expect("runtime")
        .set_actor_value(id, "Aggression", 2.0);
    let feet = a.ai.driver.ai.actor(id).expect("runs").feet();
    a.ai.pass_summons(&mut a.host, 30.0);
    assert_eq!(a.summoner(id), Some(player), "time left");
    a.ai.pass_summons(&mut a.host, 180.0);
    // Before any frame: the hours after this one find no enemy in it, and
    // a save does not keep its reference.
    assert_eq!(a.summoner(id), None);
    let rt = a.host.runtime().expect("runtime");
    assert!(!a.ai.threatened(rt, feet, 4096.0), "it is gone");
    assert!(rt.base_of(id).is_none());
    assert!(!a.host.is_shown(id));
    assert!(a.saved().runtime.refs.iter().all(|r| r.id != id));
}

/// Hours passing before a loaded summon is back: a save made then is still
/// read, and the summon goes.
#[test]
fn time_passing_at_once_leaves_a_waiting_summon_that_can_be_saved() {
    let mut a = summoning_game();
    a.until(|g| g.running());
    let id = a.made_summon(20.0);
    a.ai.pass_summons(&mut a.host, 180.0);
    assert_eq!(
        a.saved().world.summons,
        [summon_state(
            id,
            a.host.runtime().expect("runtime").player(),
            0.0
        )]
    );
    a.frame();
    assert_eq!(a.ai.summons_restoring(), 0);
    assert!(a.host.runtime().expect("runtime").base_of(id).is_none());
}

/// Cells whose records place nobody, but for `disabled`, initially
/// disabled ones.
fn records_with_disabled(disabled: Vec<CellActor>) -> CellReader {
    Arc::new(move |cell: GlobalFormId| {
        Some(CellAi {
            cell,
            navmeshes: Vec::new(),
            actors: Vec::new(),
            disabled: if cell == gid(fx::INN) {
                disabled.clone()
            } else {
                Vec::new()
            },
            doors: Vec::new(),
            furniture: Vec::new(),
            inner_doors: Vec::new(),
            runes: Vec::new(),
        })
    })
}

/// A game whose actors can also be read alone (the innkeeper, or one made
/// at play); only the inn's read places her.
fn brought_in(hour: f64) -> Game {
    let actors: sky_game::live::ActorReader = Arc::new(|reference, _base| {
        let mut a = innkeeper();
        if reference != gid(ACTOR) {
            a.spec.reference = reference;
            a.spec.packages.clear();
            a.places.clear();
            a.home = None;
        }
        Some(a)
    });
    with_actors(hour, records(), actors)
}

/// A game reading cells with `cells` and lone actors with `actors`.
fn with_actors(hour: f64, cells: CellReader, actors: sky_game::live::ActorReader) -> Game {
    let mut g = Game::with(hour, Arc::clone(&cells));
    let cfg = LiveConfig {
        ai: AiConfig {
            full_radius: 2000.0,
            ..AiConfig::default()
        },
        ..LiveConfig::default()
    };
    g.ai = LiveAi::with_actor_reader(cfg, cells, actors).expect("worker");
    g.ai.attach(&mut g.host);
    g
}

impl Game {
    fn frames(&mut self) {
        for _ in 0..30 {
            self.frame();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Saves, and loads the save into a new runtime over the same place.
    fn save_and_load(&mut self) {
        let save = self.host.runtime_mut().expect("runtime").snapshot();
        let mut h = host(&self.world);
        h.runtime_mut().expect("runtime").restore(&save);
        self.host = h;
        self.scene = RecordingScene::default();
        self.ai.loaded(Vec::new());
        self.ai.attach(&mut self.host);
        match self.here {
            SpaceKey::Interior(_) => {
                let refs = inn_refs(&self.world);
                self.host.cell_loaded(CellKey::Interior, refs);
            }
            SpaceKey::Exterior(_) => {
                let refs = town_refs(&self.world);
                self.host.cell_loaded(CellKey::Grid(fx::TOWN_GRID), refs);
            }
        }
    }
}

/// A script's `MoveTo` brings an actor out of a cell never read into the
/// shown one, and takes it away again; a save keeps either.
#[test]
fn an_actor_moved_in_from_a_cell_never_read_runs_and_leaves_again() {
    let mut g = brought_in(10.0);
    g.go_to_town();
    g.frames();
    assert!(!g.running());
    g.move_to(fx::TOWN_INN_DOOR, 500.0);
    let there = Vec3::new(5500.0, 9000.0, 0.0);
    g.until(|g| g.running());
    g.frame();
    assert!(g.shown());
    assert_eq!(g.drawn().map(|d| d.distance(there) < 10.0), Some(true));
    // Saved and loaded: there still.
    g.save_and_load();
    g.until(|g| g.running());
    g.frame();
    assert!(g.shown());
    assert_eq!(g.position().map(|p| p.distance(there) < 100.0), Some(true));
    // Out again: not run nor drawn.
    g.move_to(fx::INN_FRONT_DOOR, -300.0);
    g.frames();
    assert!(!g.running());
    assert!(!g.shown());
    assert_eq!(g.cell(), Some(gid(fx::INN)));
    // Saved while out: the inn has it when shown.
    g.save_and_load();
    g.frames();
    assert!(!g.running());
    g.go_to_inn();
    g.until(|g| g.running());
    g.frame();
    assert!(g.shown());
    assert_eq!(g.cell(), Some(gid(fx::INN)));
}

/// An actor moved within its worldspace goes on visiting when the grid
/// cell of its record comes in and goes again, and scripts still rule it:
/// disabled or thrown down it stops, and then runs there again.
#[test]
fn a_moved_actor_outlasts_the_cell_of_its_record() {
    let record_cell = gid(0xABC);
    let townswoman = || {
        let mut a = innkeeper();
        a.spec.packages.clear();
        a.places.clear();
        a.home = Some(SpaceKey::Exterior(gid(fx::TOWN)));
        a
    };
    let empty = records_with_disabled(Vec::new());
    let cells: CellReader = Arc::new(move |cell| {
        let mut c = empty(cell)?;
        if cell == record_cell {
            c.actors.push(townswoman());
        }
        Some(c)
    });
    let mut g = with_actors(10.0, cells, Arc::new(move |_, _| Some(townswoman())));
    g.go_to_town();
    g.move_to(fx::TOWN_INN_DOOR, 500.0);
    g.until(|g| g.running());
    let set = |g: &mut Game, on: bool| {
        let name = if on { "Enable" } else { "Disable" };
        g.script(name, vec![Value::Bool(false)]);
        g.frames();
        assert_eq!((g.running(), g.shown()), (on, on), "{:?}", g.also);
    };
    for also in [Some(record_cell), None] {
        g.also = also;
        g.frames();
        assert!(g.running() && g.shown(), "{also:?}");
        set(&mut g, false);
        set(&mut g, true);
        // Also when moved meanwhile.
        set(&mut g, false);
        g.move_to(fx::TOWN_INN_DOOR, 400.0);
        set(&mut g, true);
        assert_eq!(g.position(), Some(Vec3::new(5400.0, 9000.0, 0.0)));
        let rt = g.host.runtime_mut().expect("runtime");
        assert!(rt.ragdoll_actor(gid(ACTOR), None));
        g.ai.driver.remove_actor(gid(ACTOR));
        g.until(|g| g.running());
        assert!(g.shown());
    }
    // Disabled there, and enabled when the player is back from elsewhere
    // and its record's cell is shown.
    set(&mut g, false);
    g.go_to_inn();
    g.frames();
    assert!(!g.ai.is_visiting(gid(ACTOR)));
    g.go_to_town();
    let refs = vec![drawn_actor()];
    g.host.cell_loaded(CellKey::Grid((50, 50)), refs);
    g.also = Some(record_cell);
    g.frames();
    set(&mut g, true);
}

/// One its record places disabled runs once a script enables it, and
/// stops when disabled again; a save keeps either.
#[test]
fn an_initially_disabled_actor_runs_once_enabled() {
    let mut g = Game::with(12.0, records_with_disabled(vec![innkeeper()]));
    g.script("Disable", vec![Value::Bool(false)]);
    g.frames();
    assert!(!g.running());
    g.save_and_load();
    g.frames();
    assert!(!g.running());
    g.script("Enable", vec![Value::Bool(false)]);
    g.until(|g| g.running());
    g.frame();
    assert!(g.shown());
    g.save_and_load();
    g.until(|g| g.running());
    g.script("Disable", vec![Value::Bool(false)]);
    assert!(!g.running());
    g.frame();
    assert!(!g.shown());
}

/// `PlaceAtMe` of an actor base: it runs where it was placed, also after
/// a load and when its cell comes back.
#[test]
fn an_actor_made_at_play_runs_where_it_is() {
    let mut g = brought_in(12.0);
    g.frames();
    let base = ObjRef::new(form_handle(gid(fx::INNKEEPER_BASE)), "ActorBase");
    g.script(
        "PlaceAtMe",
        vec![
            Value::Object(base),
            Value::Int(1),
            Value::Bool(false),
            Value::Bool(false),
        ],
    );
    let made = |g: &Game| {
        let rt = g.host.runtime().expect("runtime");
        rt.moved_actors().first().map(|m| m.0)
    };
    let id = made(&g).expect("made");
    let runs = move |g: &Game| g.ai.driver.ai.actor(id).is_some();
    g.until(runs);
    g.frame();
    assert!(g.host.is_shown(id));
    g.save_and_load();
    g.until(runs);
    g.go_to_town();
    g.frames();
    assert!(!runs(&g));
    g.go_to_inn();
    g.until(runs);
    // Deleted: gone from the AI and the scene.
    let rt = g.host.runtime_mut().expect("runtime");
    let me = ObjRef::new(form_handle(id), "Actor");
    rt.vm_mut().call_method(me, "Delete", Vec::new());
    rt.run_ops(100_000);
    g.frames();
    assert!(!runs(&g));
    assert!(!g.host.is_shown(id));
}

/// [`records_with_floor`] with a floor in town too, around [`IN_TOWN`].
fn records_with_two_floors() -> CellReader {
    let inn = records_with_floor();
    let town = Arc::new(floor_mesh(
        0x7002,
        IN_TOWN - Vec3::new(600.0, 600.0, 0.0),
        12,
    ));
    Arc::new(move |cell: GlobalFormId| {
        let mut read = inn(cell)?;
        if cell == gid(fx::TOWN_CELL) {
            read.navmeshes = vec![Arc::clone(&town)];
        }
        Some(read)
    })
}

/// A teammate comes through a load door with the player and catches up when
/// left far behind outdoors; one told to wait stays.
#[test]
fn a_teammate_comes_along_unless_told_to_wait() {
    let mut g = Game::with(10.0, records_with_package(follow_player()));
    g.until(|g| g.running());
    let team = |g: &mut Game, waiting: f32| {
        let rt = g.host.runtime_mut().expect("runtime");
        rt.set_player_teammate(gid(ACTOR), true);
        rt.set_actor_value(gid(ACTOR), "WaitingForPlayer", waiting);
    };
    team(&mut g, 1.0);
    g.go_to_town();
    for _ in 0..20 {
        g.frame();
    }
    assert_eq!(g.cell(), Some(gid(fx::INN)), "waiting");
    team(&mut g, 0.0);
    let beside = |g: &Game| {
        let d = g.position().map_or(f32::MAX, |p| p.distance(IN_TOWN));
        g.running() && (48.0..=256.0).contains(&d)
    };
    g.until(beside);
    assert_eq!(g.cell(), Some(gid(fx::TOWN_CELL)));
    let far = IN_TOWN + Vec3::new(sky_game::live::CATCH_UP + 100.0, 0.0, 0.0);
    g.ai.driver.ai.teleport(gid(ACTOR), far);
    g.frame();
    g.frame();
    assert!(beside(&g), "{:?}", g.position());
    // It sneaks with the player, and no longer once dismissed.
    let player = g.host.runtime().expect("runtime").player();
    let rt = g.host.runtime_mut().expect("runtime");
    rt.set_sneaking(player, true);
    g.frame();
    let rt = g.host.runtime_mut().expect("runtime");
    assert!(rt.is_sneaking(gid(ACTOR)));
    rt.set_player_teammate(gid(ACTOR), false);
    assert!(!rt.is_sneaking(gid(ACTOR)));
}

/// A package that follows the player.
fn follow_player() -> Package {
    Package {
        id: gid(0x1003),
        edid: "FollowPlayer".into(),
        procedure: ProcedureKind::Follow,
        schedule: schedule(-1, 0),
        conditions: Vec::new(),
        location: None,
        target: Some(Target::Reference(GlobalFormId(0x14))),
        gait: Gait::Walk,
        allow: Default::default(),
        tree: None,
        ignore_combat: false,
        weapon_drawn: false,
        combat_style: None,
        default_list: false,
        greet: None,
        act: None,
    }
}

/// A package that stays where the actor is.
fn stay() -> Package {
    Package {
        id: gid(0x1004),
        edid: "Stay".into(),
        procedure: ProcedureKind::Wait,
        location: Some(PackageLocation {
            place: Location::NearSelf,
            radius: 0.0,
        }),
        target: None,
        ..follow_player()
    }
}

/// The innkeeper with `package` alone.
fn with_package(package: Package) -> CellActor {
    let mut a = innkeeper();
    a.spec.packages = vec![package];
    a.places = vec![own(None)];
    a
}

/// [`records_with_two_floors`], the innkeeper running `package` alone.
fn records_with_package(package: Package) -> CellReader {
    let inner = records_with_two_floors();
    Arc::new(move |cell: GlobalFormId| {
        let mut read = inner(cell)?;
        if !read.actors.is_empty() {
            read.actors = vec![with_package(package.clone())];
        }
        Some(read)
    })
}

/// A teammate whose package does not follow the player (a quest's escort,
/// a stand-in) is neither brought through a door nor caught up.
#[test]
fn a_teammate_that_does_not_follow_stays_where_it_is() {
    let mut g = Game::with(10.0, records_with_package(stay()));
    g.until(|g| g.running());
    let rt = g.host.runtime_mut().expect("runtime");
    rt.set_player_teammate(gid(ACTOR), true);
    g.go_to_town();
    for _ in 0..60 {
        g.frame();
    }
    assert_eq!(g.cell(), Some(gid(fx::INN)), "stays in the inn");
    // Outdoors too, however far behind.
    g.move_to(fx::TOWN_INN_DOOR, 0.0);
    g.until(|g| g.running());
    let far = IN_TOWN + Vec3::new(sky_game::live::CATCH_UP + 100.0, 0.0, 0.0);
    g.ai.driver.ai.teleport(gid(ACTOR), far);
    for _ in 0..5 {
        g.frame();
    }
    let at = g.position().expect("placed");
    assert!(at.distance(far) < 1.0, "{at}");
}

/// A teammate nothing was read about (its cell never shown) has its
/// packages read before it is moved.
#[test]
fn an_unread_teammate_is_brought_only_when_it_follows() {
    for (package, comes) in [(stay(), false), (follow_player(), true)] {
        let mut g = Game::with(10.0, records_with_two_floors());
        let actor = package.clone();
        g.ai = LiveAi::with_actor_reader(
            LiveConfig::default(),
            records_with_two_floors(),
            Arc::new(move |_, _| Some(with_package(actor.clone()))),
        )
        .expect("worker");
        g.ai.attach(&mut g.host);
        g.go_to_town();
        g.until(|g| g.host.is_running());
        let rt = g.host.runtime_mut().expect("runtime");
        rt.set_player_teammate(gid(ACTOR), true);
        g.until(|g| g.ai.known() > 0);
        for _ in 0..60 {
            g.frame();
        }
        let cell = if comes { fx::TOWN_CELL } else { fx::INN };
        assert_eq!(g.cell(), Some(gid(cell)), "follows: {comes}");
    }
}

/// An actor gone from its cell since the save is back, and drawn, once the
/// save is loaded.
#[test]
fn an_actor_that_left_after_the_save_is_drawn_again_by_the_load() {
    let mut g = Game::new(12.0);
    g.until(|g| g.running() && g.shown());
    let save = g.saved();
    g.move_to(fx::TOWN_INN_DOOR, 500.0);
    g.until(|g| g.host.is_away(gid(ACTOR)));
    g.load(save);
    g.until(|g| g.running() && g.shown());
    assert!(!g.host.is_away(gid(ACTOR)));
}

#[test]
fn a_corpse_of_a_visitor_stays_after_a_load() {
    let mut g = with_actors(23.0, records(), Arc::new(|_, _| Some(innkeeper())));
    g.until(|g| g.ai.away(gid(ACTOR)).is_some());
    g.go_to_town();
    g.until(|g| g.ai.is_visiting(gid(ACTOR)) && g.shown());
    g.host.runtime_mut().expect("rt").kill(gid(ACTOR), None);
    for _ in 0..40 {
        g.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(g.host.runtime().expect("rt").is_dead(gid(ACTOR)));
    assert!(g.shown(), "corpse before the save");
    let save = g.saved();
    g.load(save);
    for _ in 0..200 {
        g.frame();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(g.host.runtime().expect("rt").is_dead(gid(ACTOR)));
    assert!(g.shown(), "corpse after the load");
}

#[test]
fn who_is_away_in_the_save_never_shows_at_home() {
    let mut g = with_actors(23.0, records(), Arc::new(|_, _| Some(innkeeper())));
    g.until(|g| g.ai.away(gid(ACTOR)).is_some());
    for _ in 0..20 {
        g.frame();
    }
    assert!(!g.shown());
    let save = g.saved();
    g.load(save);
    let mut n = 0;
    for _ in 0..200 {
        g.frame();
        n += usize::from(g.shown());
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(n, 0, "frames shown at home while away in both games");
}

#[test]
fn a_visitor_whose_own_cell_is_shown_too_stays_after_a_load() {
    let record_cell = gid(0xABC);
    let townswoman = || {
        let mut a = innkeeper();
        a.spec.packages.clear();
        a.places.clear();
        a.home = Some(SpaceKey::Exterior(gid(fx::TOWN)));
        a
    };
    let empty = records_with_disabled(Vec::new());
    let cells: CellReader = Arc::new(move |cell| {
        let mut c = empty(cell)?;
        if cell == record_cell {
            c.actors.push(townswoman());
        }
        Some(c)
    });
    let mut g = with_actors(10.0, cells, Arc::new(move |_, _| Some(townswoman())));
    g.go_to_town();
    g.move_to(fx::TOWN_INN_DOOR, 500.0);
    g.until(|g| g.running() && g.shown() && g.ai.is_visiting(gid(ACTOR)));
    // The cell of her record comes in: she goes on visiting.
    g.host
        .cell_loaded(CellKey::Grid((50, 50)), vec![drawn_actor()]);
    g.also = Some(record_cell);
    g.frames();
    assert!(g.running() && g.shown());
    let save = g.saved();
    g.load(save);
    g.until(|g| g.running());
    g.frames();
    assert!(g.shown(), "runs, listed: {}", g.host.is_listed(gid(ACTOR)));
}

/// A visitor a load left in the host goes from the picture when she goes
/// elsewhere: moved by a script, or, by her package, before she runs.
#[test]
fn a_visitor_kept_by_a_load_leaves_no_figure_behind() {
    let record_cell = gid(0xABC);
    for by_package in [false, true] {
        let to_the_inn = Arc::new(AtomicBool::new(false));
        let goes = Arc::clone(&to_the_inn);
        let townswoman = move || {
            let mut a = innkeeper();
            a.home = Some(SpaceKey::Exterior(gid(fx::TOWN)));
            if !goes.load(Ordering::SeqCst) {
                a.spec.packages.clear();
                a.places.clear();
            }
            a
        };
        let (empty, hers) = (records(), townswoman.clone());
        let cells: CellReader = Arc::new(move |cell| {
            let mut c = empty(cell)?;
            c.actors.clear();
            if cell == record_cell {
                c.actors.push(hers());
            }
            Some(c)
        });
        let mut g = with_actors(10.0, cells, Arc::new(move |_, _| Some(townswoman())));
        g.go_to_town();
        g.move_to(fx::TOWN_INN_DOOR, 500.0);
        g.until(|g| g.running() && g.shown() && g.ai.is_visiting(gid(ACTOR)));
        g.host
            .cell_loaded(CellKey::Grid((50, 50)), vec![drawn_actor()]);
        g.also = Some(record_cell);
        g.frames();
        let save = g.saved();
        to_the_inn.store(by_package, Ordering::SeqCst);
        g.load(save);
        if !by_package {
            g.until(|g| g.running() && g.shown());
            g.move_to(fx::INN_FRONT_DOOR, -150.0);
        }
        g.until(|g| g.cell() == Some(gid(fx::INN)));
        g.frames();
        assert!(!g.running());
        assert!(!g.shown(), "in the inn, drawn in town ({by_package})");
    }
}

/// Someone of another grid cell of the space goes on running where she
/// stands after a load, the cell of her record not shown.
#[test]
fn a_visitor_of_the_same_space_runs_again_after_a_load() {
    let townswoman = || {
        let mut a = innkeeper();
        a.spec.packages.clear();
        a.places.clear();
        a.home = Some(SpaceKey::Exterior(gid(fx::TOWN)));
        a
    };
    let mut g = with_actors(10.0, records(), Arc::new(move |_, _| Some(townswoman())));
    g.go_to_town();
    g.move_to(fx::TOWN_INN_DOOR, 500.0);
    g.until(|g| g.running() && g.shown() && g.ai.is_visiting(gid(ACTOR)));
    let save = g.saved();
    g.load(save);
    g.until(|g| g.running() && g.ai.is_visiting(gid(ACTOR)));
    g.frames();
    assert!(g.shown());
}

/// A reference of the fixture to stand for a horse.
const HORSE: u32 = fx::INN_BOTTLE;

/// The innkeeper on a horse in the town: her package asks for it and,
/// from 22:00, has its place far off; from then on the horse's own
/// package is in the inn.
fn mounted_in_town() -> Game {
    let far = Vec3::new(9000.0, 9000.0, 0.0);
    let reader: CellReader = Arc::new(move |cell: GlobalFormId| {
        let actors = (cell == gid(fx::TOWN_CELL)).then(|| {
            let town = |at| {
                Some(Place {
                    space: SpaceKey::Exterior(gid(fx::TOWN)),
                    at,
                    cell: Some(gid(fx::TOWN_CELL)),
                    radius: 100.0,
                })
            };
            let package = |id: u32, hour: i8, ride: bool| {
                let mut p = packages().remove(1);
                p.id = gid(id);
                p.schedule = schedule(hour, if hour < 0 { 0 } else { 8 * 60 });
                p.allow.ride = ride;
                p
            };
            let actor = |id: u32| {
                let mut a = innkeeper();
                a.spec.reference = gid(id);
                a.spec.feet = BED;
                a.spec.cell = Some(gid(fx::TOWN_CELL));
                a.spec.editor_cell = Some(gid(fx::TOWN_CELL));
                a.home = Some(SpaceKey::Exterior(gid(fx::TOWN)));
                a
            };
            let mut rider = actor(ACTOR);
            rider.spec.packages = vec![package(0x1003, 22, true), package(0x1004, -1, true)];
            rider.places = vec![own(town(far)), own(town(BED))];
            let mut horse = actor(HORSE);
            horse.spec.packages = vec![package(0x1005, 22, false), package(0x1006, -1, false)];
            let inn = Place {
                space: SpaceKey::Interior(gid(fx::INN)),
                at: BAR,
                cell: Some(gid(fx::INN)),
                radius: 0.0,
            };
            horse.places = vec![own(Some(inn)), own(town(BED))];
            vec![rider, horse]
        });
        Some(CellAi {
            cell,
            navmeshes: Vec::new(),
            actors: actors.unwrap_or_default(),
            furniture: Vec::new(),
            disabled: Vec::new(),
            doors: Vec::new(),
            inner_doors: Vec::new(),
            runes: Vec::new(),
        })
    });
    let mut g = Game::with(10.0, reader);
    let rt = g.host.runtime_mut().expect("runtime");
    for id in [ACTOR, HORSE] {
        rt.set_reference_location(gid(id), BED.to_array(), [0.0; 3], gid(fx::TOWN_CELL));
    }
    g.go_to_town();
    g.until(|g| g.running() && g.ai.driver.ai.actor(gid(HORSE)).is_some());
    g.frame();
    g.ai.driver.ai.set_horse(gid(ACTOR), Some(gid(HORSE)));
    g
}

fn ridden(g: &Game) -> bool {
    g.ai.driver
        .ai
        .actor(gid(HORSE))
        .is_some_and(|h| h.is_ridden())
}

/// A ridden horse is not sent after its own package, however far.
#[test]
fn a_ridden_horse_is_not_taken_from_under_its_rider() {
    let mut g = mounted_in_town();
    for _ in 0..60 {
        g.frame();
    }
    g.hour = 22.5;
    g.player = Vec3::new(20_000.0, 0.0, 0.0);
    for _ in 0..60 {
        g.frame();
    }
    assert!(ridden(&g));
    assert!(g.ai.away(gid(HORSE)).is_none());
    g.ai.skip_time(
        &g.world,
        Some(&mut g.host),
        &GameTime::from_days_since_start(22.6 / 24.0),
    );
    // It went where its rider was put, not to its own place indoors.
    assert_eq!(g.at(HORSE), g.position());
}

/// Hours passing at once take a rider's horse where they take the rider,
/// also out of the cells shown.
#[test]
fn time_passing_at_once_moves_the_horse_with_its_rider() {
    let mut g = mounted_in_town();
    for _ in 0..60 {
        g.frame();
    }
    assert!(ridden(&g));
    g.hour = 23.0;
    g.ai.skip_time(
        &g.world,
        Some(&mut g.host),
        &GameTime::from_days_since_start(23.0 / 24.0),
    );
    // Both are far off, out of the cells shown.
    let rider = g.position().expect("rider");
    assert!(rider.distance(BED) > 1000.0, "{rider}");
    assert_eq!(g.at(HORSE), Some(rider));
}

/// The innkeeper, read for `cell` as one sent there.
fn people_of(cell: GlobalFormId) -> CellAi {
    CellAi {
        cell,
        navmeshes: Vec::new(),
        actors: vec![innkeeper()],
        disabled: Vec::new(),
        doors: Vec::new(),
        furniture: Vec::new(),
        inner_doors: Vec::new(),
        runes: Vec::new(),
    }
}

/// The innkeeper as one of a place never visited: sent into the town's
/// cell by her sleep package, her own cell (the inn) not yet read.
fn never_visited(hour: f64) -> Game {
    let mut g = Game::new(hour);
    let people: PeopleReader = Arc::new(|cell: GlobalFormId, _: &Whereabouts| {
        (cell == gid(fx::TOWN_CELL)).then(|| People {
            read: people_of(cell),
            persisting: Vec::new(),
        })
    });
    let cfg = LiveConfig::default();
    g.ai = LiveAi::with_readers(cfg, records(), Arc::new(|_, _| None), people).expect("worker");
    g.ai.attach(&mut g.host);
    g.go_to_town();
    g
}

#[test]
fn a_first_visit_finds_who_a_package_sends_there() {
    let mut g = never_visited(23.0);
    g.until(|g| g.running() && g.shown());
    assert_eq!(g.drawn(), Some(BED));
    assert_eq!(g.ai.unseen(), 0, "seen now: the runtime has her");
    assert_eq!(g.position(), Some(BED));
}

#[test]
fn one_who_is_elsewhere_stays_out_of_the_runtime_until_her_hour() {
    let mut g = never_visited(10.0);
    let record = g.position();
    g.until(|g| g.ai.pending() == 0);
    for _ in 0..5 {
        g.frame();
    }
    let rt = g.host.runtime().expect("runtime");
    assert_eq!(rt.moved_actor(gid(ACTOR)), None, "nothing a save holds");
    assert_eq!(g.position(), record);
    assert!(g.ai.is_unseen(gid(ACTOR)) && !g.running());
    // A script that changes her without moving her leaves her where her
    // package has her.
    g.script("Disable", vec![Value::Bool(false)]);
    g.script("Enable", vec![Value::Bool(false)]);
    assert!(g.ai.is_unseen(gid(ACTOR)));
    assert_eq!(g.ai.offstage(gid(ACTOR)).map(|w| w.at), Some(BAR));
    // Time passing within the day writes nothing either.
    let time = GameTime::from_days_since_start(12.0 / 24.0);
    g.ai.skip_time(&g.world, Some(&mut g.host), &time);
    assert!(g.ai.is_unseen(gid(ACTOR)));
    assert_eq!(g.position(), record);
    // Her hour comes while the player is there: she comes.
    g.hour = 22.0;
    g.until(|g| g.running() && g.shown());
    assert_eq!(g.ai.unseen(), 0);
}

#[test]
fn waiting_brings_her_to_the_shown_cell() {
    let mut g = never_visited(10.0);
    g.until(|g| g.ai.is_unseen(gid(ACTOR)));
    g.hour = 22.5;
    let time = GameTime::from_days_since_start(g.hour / 24.0);
    assert_eq!(g.ai.skip_time(&g.world, Some(&mut g.host), &time), 1);
    g.until(|g| g.running() && g.shown());
    assert!(g.drawn().is_some_and(|at| at.distance(BED) < 1.0));
}

#[test]
fn one_never_seen_goes_with_the_cell_that_listed_her_and_with_a_load() {
    let mut g = never_visited(10.0);
    g.until(|g| g.ai.is_unseen(gid(ACTOR)));
    g.ai.loaded(Vec::new());
    assert_eq!((g.ai.unseen(), g.ai.known()), (0, 0));
    g.until(|g| g.ai.is_unseen(gid(ACTOR)));
    // Her own cell is shown: it is read as ever.
    g.go_to_inn();
    g.until(|g| g.running());
    assert_eq!((g.ai.unseen(), g.ai.known()), (0, 1));
    assert!(g.ai.away(gid(ACTOR)).is_none());
}

/// She came to town once and went home: the runtime, and so a save, has
/// her there, and after a load nothing else is known of her.
#[test]
fn one_seen_before_a_load_comes_to_the_place_of_her_hour() {
    let mut g = never_visited(23.0);
    g.until(|g| g.running() && g.shown());
    let home = BAR + Vec3::new(150.0, 0.0, 0.0);
    for (hour, comes) in [(47.0, true), (58.0, false)] {
        let rt = g.host.runtime_mut().expect("runtime");
        rt.set_reference_location(gid(ACTOR), home.to_array(), [0.0; 3], gid(fx::INN));
        g.hour = hour;
        g.save_and_load();
        g.until(|g| g.ai.offstage(gid(ACTOR)).is_some());
        g.frames();
        assert_eq!((g.running(), g.shown()), (comes, comes), "at {hour}");
        let at = if comes { BED } else { home };
        let off = g.position().map(|p| p.distance(at));
        assert!(off.is_some_and(|d| d < 256.0), "at {hour}: {off:?}");
    }
}

/// Whoever waits for the reads waits for the lone actors too.
#[test]
fn a_lone_actor_asked_for_is_pending() {
    let slow: sky_game::live::ActorReader = Arc::new(|_, _| {
        std::thread::sleep(Duration::from_millis(300));
        Some(innkeeper())
    });
    let mut g = with_actors(23.0, records(), slow);
    let rt = g.host.runtime_mut().expect("runtime");
    rt.set_reference_location(gid(ACTOR), BED.to_array(), [0.0; 3], gid(fx::TOWN_CELL));
    g.go_to_town();
    g.until(|g| g.ai.pending() == 0);
    assert_eq!(g.ai.known(), 1, "read");
}

/// The innkeeper as one who persists with the town: read for the town's
/// cell only while the player is in it.
fn kept_by_the_town(hour: f64) -> Game {
    let world = fx::located_doors_world().expect("fixture");
    let mut g = Game::build_in(world, hour, records(), true, 60.0);
    let people: PeopleReader = Arc::new(|cell: GlobalFormId, at: &Whereabouts| {
        let town = gid(fx::TOWN_LOCATION);
        let comes =
            at.here.contains(&town) && !at.was.as_ref().is_some_and(|was| was.contains(&town));
        (cell == gid(fx::TOWN_CELL) && comes).then(|| People {
            read: people_of(cell),
            persisting: vec![(gid(ACTOR), town)],
        })
    });
    let cfg = LiveConfig::default();
    g.ai = LiveAi::with_readers(cfg, records(), Arc::new(|_, _| None), people).expect("worker");
    g.ai.attach(&mut g.host);
    g.go_to_town();
    g
}

/// Outside the town's cell, which stays shown.
const AWAY_FROM_TOWN: Vec3 = Vec3::new(20_000.0, 8900.0, 0.0);

fn settle(g: &mut Game) {
    g.until(|g| g.ai.pending() == 0);
    for _ in 0..5 {
        g.frame();
    }
}

#[test]
fn one_who_persists_with_a_location_is_there_while_the_player_is() {
    let mut g = kept_by_the_town(10.0);
    g.player = AWAY_FROM_TOWN;
    settle(&mut g);
    assert_eq!((g.ai.unseen(), g.ai.known()), (0, 0), "not there yet");
    for _ in 0..2 {
        g.player = IN_TOWN;
        g.until(|g| g.ai.is_unseen(gid(ACTOR)));
        g.player = AWAY_FROM_TOWN;
        settle(&mut g);
        assert_eq!((g.ai.unseen(), g.ai.known()), (0, 0), "forgotten");
        assert!(g.ai.offstage(gid(ACTOR)).is_none());
    }
    // A load asks anew.
    g.player = IN_TOWN;
    g.until(|g| g.ai.is_unseen(gid(ACTOR)));
    g.ai.loaded(Vec::new());
    assert_eq!((g.ai.unseen(), g.ai.known()), (0, 0));
    g.until(|g| g.ai.is_unseen(gid(ACTOR)));
}

#[test]
fn one_the_runtime_was_told_of_stays_when_the_player_leaves() {
    let mut g = kept_by_the_town(23.0);
    g.until(|g| g.running() && g.shown());
    assert_eq!(g.position(), Some(BED));
    g.player = AWAY_FROM_TOWN;
    settle(&mut g);
    assert!(g.running() && g.shown());
    assert!(g.position().is_some_and(|at| at.distance(BED) < 64.0));
}

#[test]
fn one_dead_where_he_was_placed_is_not_taken_to_his_post() {
    let mut g = kept_by_the_town(10.0);
    g.player = AWAY_FROM_TOWN;
    settle(&mut g);
    let at = g.position();
    g.script("Kill", vec![Value::None]);
    g.player = IN_TOWN;
    settle(&mut g);
    assert_eq!((g.ai.unseen(), g.ai.known()), (0, 0));
    assert_eq!(g.position(), at);
    assert!(!g.running() && !g.shown());
}

#[test]
fn crossing_the_edge_of_his_location_leaves_one_of_him() {
    let mut g = kept_by_the_town(10.0);
    for i in 0..400 {
        g.player = if i % 2 == 0 { IN_TOWN } else { AWAY_FROM_TOWN };
        g.frame();
        // Nor is one taken in whose read came once the player had left.
        assert!(i % 2 == 0 || g.ai.known() == 0, "outside, frame {i}");
    }
    g.player = IN_TOWN;
    g.until(|g| g.ai.is_unseen(gid(ACTOR)));
    settle(&mut g);
    assert_eq!((g.ai.unseen(), g.ai.known(), g.ai.pending()), (1, 1, 0));
    g.player = Vec3::new(f32::NAN, f32::INFINITY, 1e30);
    g.frame();
    g.player = IN_TOWN;
    settle(&mut g);
    assert_eq!(g.ai.known(), 1);
    g.go_to_inn();
    g.until(|g| g.running());
    settle(&mut g);
    assert_eq!((g.ai.unseen(), g.ai.known()), (0, 1));
}

/// Where the guide leads, far from the door outside.
const FAR_GOAL: Vec3 = Vec3::new(7000.0, 9100.0, 0.0);

/// The innkeeper as a guide: she escorts the player into town.
fn guide_reader() -> CellReader {
    let floor = Arc::new(floor_mesh(0x7001, Vec3::new(-600.0, -200.0, 0.0), 12));
    let doors = records_with_doors(Duration::ZERO);
    Arc::new(move |cell: GlobalFormId| {
        let mut read = doors(cell)?;
        if cell == gid(fx::INN) {
            read.navmeshes = vec![Arc::clone(&floor)];
            let a = &mut read.actors[0];
            let mut lead = a.spec.packages.remove(1);
            lead.id = gid(0x1003);
            lead.procedure = ProcedureKind::Escort;
            lead.target = Some(Target::Reference(gid(0x14)));
            lead.location = Some(PackageLocation {
                place: Location::NearReference(gid(fx::TOWN_INN_DOOR)),
                radius: 0.0,
            });
            a.spec.packages = vec![lead];
            a.places = vec![own(Some(Place {
                space: SpaceKey::Exterior(gid(fx::TOWN)),
                at: FAR_GOAL,
                cell: Some(gid(fx::TOWN_CELL)),
                radius: 0.0,
            }))];
        }
        Some(read)
    })
}

/// A guide who goes through a load door ahead of the player waits on the
/// other side, not walking on to where she leads, and takes him on from
/// there.
#[test]
fn a_guide_who_went_through_a_door_first_waits_on_the_other_side() {
    let mut g = Game::with(10.0, guide_reader());
    g.player = BAR;
    // Near the door, she is through at once: she walks, never moved to
    // where she leads as her cell loads.
    g.until(|g| !g.running() && g.ai.away(gid(ACTOR)).is_some());
    let out = g.ai.away(gid(ACTOR)).expect("away");
    assert_eq!(out.space, SpaceKey::Exterior(gid(fx::TOWN)));
    for _ in 0..600 {
        g.frame();
    }
    let waits = g.ai.away(gid(ACTOR)).expect("away").at;
    assert!(waits.distance(out.at) < 160.0, "walked on to {waits}");
    // A load keeps nothing of the wait: it is told by where she stands.
    g.ai.loaded(Vec::new());
    for _ in 0..100 {
        g.frame();
        std::thread::sleep(Duration::from_millis(2));
    }
    let loaded = g.ai.away(gid(ACTOR)).expect("away").at;
    assert!(loaded.distance(waits) < 1.0, "walked on to {loaded}");
    // The player follows: she leads on.
    g.go_to_town();
    g.player = out.at;
    g.until(|g| g.running());
    let ai = &g.ai.driver.ai;
    let a = ai.actor(gid(ACTOR)).expect("running");
    assert_eq!(a.package().map(|p| p.id), Some(gid(0x1003)));
    assert!(a.feet().distance(waits) < 160.0, "from where she waited");
}

/// The player right behind her, the door's far side not read yet: she
/// runs there all the same, not walking on offstage.
#[test]
fn a_guide_followed_at_once_runs_on_the_other_side() {
    let mut g = Game::with(10.0, guide_reader());
    g.player = BAR;
    g.until(|g| !g.running() && g.ai.away(gid(ACTOR)).is_some());
    let out = g.ai.away(gid(ACTOR)).expect("away").at;
    g.go_to_town();
    g.player = out;
    g.until(|g| g.running());
}

/// The player opens the first of two doors before his guide: she is
/// behind him, not ahead, and comes after him instead of waiting there.
#[test]
fn a_guide_left_behind_a_door_on_her_way_comes_through_it() {
    // A cellar with its door in town: the inn, the town, the cellar.
    let cellar = SpaceKey::Interior(gid(0x9001));
    let guide = guide_reader();
    let reader: CellReader = Arc::new(move |cell: GlobalFormId| {
        let mut read = guide(cell)?;
        if let Some(a) = read.actors.first_mut() {
            a.spec.packages[0].schedule = schedule(12, 4 * 60);
            a.places = vec![own(Some(Place {
                space: cellar,
                at: Vec3::ZERO,
                cell: None,
                radius: 0.0,
            }))];
            let door = sky_game::routes::Door {
                at: Vec3::ZERO,
                to: SpaceKey::Exterior(gid(fx::TOWN)),
                arrival: BED,
                reference: None,
                partner: None,
                back: None,
            };
            read.doors.push((cellar, vec![door]));
        }
        Some(read)
    });
    let mut g = Game::with(10.0, reader);
    g.player = BAR;
    g.until(|g| g.running());
    g.go_to_town();
    g.until(|g| !g.running() && g.ai.offstage(gid(ACTOR)).is_some());
    g.hour = 13.0;
    let inn = SpaceKey::Interior(gid(fx::INN));
    g.until(|g| {
        let at = g.ai.offstage(gid(ACTOR)).map(|w| w.space);
        at.is_some_and(|s| s != inn)
    });
}

/// A guide whose place is in her own space walks there too: her cell's
/// first load does not put her at it.
#[test]
fn a_guide_is_not_put_where_she_leads_as_her_cell_loads() {
    let goal = Vec3::new(500.0, 900.0, 0.0);
    let guide = guide_reader();
    let reader: CellReader = Arc::new(move |cell: GlobalFormId| {
        let mut read = guide(cell)?;
        if let Some(a) = read.actors.first_mut() {
            a.places = vec![own(Some(Place {
                space: SpaceKey::Interior(gid(fx::INN)),
                at: goal,
                cell: Some(gid(fx::INN)),
                radius: 0.0,
            }))];
        }
        Some(read)
    });
    let mut g = Game::with(10.0, reader);
    g.player = BAR;
    g.until(|g| g.running());
    let ai = &g.ai.driver.ai;
    let feet = ai.actor(gid(ACTOR)).expect("running").feet();
    assert!(feet.distance(BAR) < 100.0, "put at {feet}");
}

/// The same at the next door: she came after him through the first one,
/// visits the town, and is left behind there again.
#[test]
fn a_guide_left_behind_at_the_second_door_comes_through_it_too() {
    // The inn, the town, a cellar, and the vault under it she leads to.
    let town = SpaceKey::Exterior(gid(fx::TOWN));
    let cellar = SpaceKey::Interior(gid(0x9001));
    let vault = SpaceKey::Interior(gid(0x9002));
    let guide = guide_reader();
    let reader: CellReader = Arc::new(move |cell: GlobalFormId| {
        let mut read = guide(cell)?;
        if let Some(a) = read.actors.first_mut() {
            a.places = vec![own(Some(Place {
                space: vault,
                at: Vec3::ZERO,
                cell: None,
                radius: 0.0,
            }))];
            let door = |to, arrival| sky_game::routes::Door {
                at: Vec3::ZERO,
                to,
                arrival,
                reference: None,
                partner: None,
                back: None,
            };
            read.doors.push((cellar, vec![door(town, BED)]));
            read.doors.push((vault, vec![door(cellar, Vec3::ZERO)]));
        }
        Some(read)
    });
    let mut g = Game::with(10.0, reader);
    g.player = BAR;
    g.until(|g| g.running());
    g.go_to_town();
    g.until(|g| g.running() && g.ai.is_visiting(gid(ACTOR)));
    g.host.cell_unloaded(CellKey::Grid(fx::TOWN_GRID));
    g.host.cell_loaded(CellKey::Interior, Vec::new());
    g.here = cellar;
    g.player = Vec3::ZERO;
    g.until(|g| {
        let at = g.ai.offstage(gid(ACTOR)).map(|w| w.space);
        at.is_some_and(|s| s != town)
    });
}

/// One offstage in a cell shown but still being read does not set out from
/// it: there is no floor under her yet.
#[test]
fn one_in_a_cell_still_being_read_does_not_set_out() {
    let (release, held) = std::sync::mpsc::channel::<()>();
    let held = std::sync::Mutex::new(held);
    let inn = records();
    let reader: CellReader = Arc::new(move |cell: GlobalFormId| {
        if cell == gid(fx::TOWN_CELL) {
            let _ = held
                .lock()
                .map(|rx| rx.recv_timeout(Duration::from_secs(60)));
        }
        inn(cell)
    });
    let mut g = Game::with(22.5, reader);
    // In bed in the town, the inn's cell the only one shown.
    g.until(|g| g.ai.offstage(gid(ACTOR)).is_some());
    let at = |g: &Game| g.ai.offstage(gid(ACTOR)).map(|w| w.at);
    let bed = at(&g);
    g.go_to_town();
    g.player = Vec3::new(9000.0, 0.0, 0.0);
    g.hour = 6.5;
    for _ in 0..30 {
        g.frame();
    }
    assert!(g.ai.pending() > 0, "the town is in already");
    assert_eq!(at(&g), bed, "set out without a floor");
    release.send(()).expect("the reader");
    g.until(|g| at(g) != bed);
}

const HER_QUEST: u32 = 0x800;
const HER_SCENE: u32 = 0x801;
const TO_TOWN: u32 = 0x802;

/// The doors' plugin and, over it, a quest whose one alias the innkeeper
/// fills and its scene: one package action, a travel to the town's side of
/// the inn's door on the condition that `GetStageDone(20)` is `done`.
fn directed_world(done: f32) -> Arc<World<'static>> {
    let u32s = |v: &[u32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let here = |local: u32| 0x0100_0000 | local;
    let mut quest = [
        sub(b"EDID", &zstr("HerQuest")),
        sub(b"DNAM", &[0, 0, 50, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        sub(b"NEXT", &[]),
        sub(b"INDX", &[20, 0, 0, 0]),
        sub(b"ALST", &u32s(&[0])),
        sub(b"ALID", &zstr("Her")),
        sub(b"FNAM", &u32s(&[0])),
        sub(b"ALFR", &u32s(&[ACTOR])),
        sub(b"ALED", &[]),
    ]
    .concat();
    quest = record(b"QUST", 0, here(HER_QUEST), &quest);

    // `GetStageDone(HerQuest, 20) == done`.
    let mut ctda = vec![0u8; 32];
    ctda[4..8].copy_from_slice(&done.to_le_bytes());
    ctda[8..10].copy_from_slice(&59u16.to_le_bytes());
    ctda[12..20].copy_from_slice(&u32s(&[here(HER_QUEST), 20]));
    let pack = [
        sub(b"EDID", &zstr("ToTown")),
        sub(b"PKDT", &[0, 0, 0, 0, 18, 0, 0, 0, 0, 0, 0, 0]),
        sub(b"CTDA", &ctda),
        sub(b"PKCU", &u32s(&[1, 0, 10])),
        sub(b"ANAM", &zstr("Location")),
        sub(b"PLDT", &u32s(&[0, fx::TOWN_INN_DOOR, 100])),
        sub(b"UNAM", &[0]),
        sub(b"XNAM", &[0x20]),
        sub(b"ANAM", &zstr("Procedure")),
        sub(b"CITC", &u32s(&[0])),
        sub(b"PNAM", &zstr("Travel")),
    ]
    .concat();

    let scene = [
        sub(b"EDID", &zstr("HerScene")),
        sub(b"FNAM", &u32s(&[0])),
        sub(b"HNAM", &[]),
        sub(b"NAM0", &zstr("")),
        sub(b"NEXT", &[]),
        sub(b"NEXT", &[]),
        sub(b"WNAM", &u32s(&[200])),
        sub(b"HNAM", &[]),
        sub(b"ALID", &u32s(&[0])),
        sub(b"LNAM", &u32s(&[0])),
        sub(b"DNAM", &u32s(&[0])),
        sub(b"ANAM", &1u16.to_le_bytes()),
        sub(b"NAM0", &zstr("")),
        sub(b"ALID", &u32s(&[0])),
        sub(b"INAM", &u32s(&[1])),
        sub(b"SNAM", &u32s(&[0])),
        sub(b"ENAM", &u32s(&[0])),
        sub(b"PNAM", &u32s(&[here(TO_TOWN)])),
        sub(b"ANAM", &[]),
        sub(b"PNAM", &u32s(&[here(HER_QUEST)])),
        sub(b"INAM", &u32s(&[1])),
    ]
    .concat();

    let mut plugin = tes4(0, 0, &["Doors.esm"], None);
    plugin.extend(group(*b"QUST", 0, &quest));
    let pack = record(b"PACK", 0, here(TO_TOWN), &pack);
    plugin.extend(group(*b"PACK", 0, &pack));
    let scene = record(b"SCEN", 0, here(HER_SCENE), &scene);
    plugin.extend(group(*b"SCEN", 0, &scene));
    world_of(vec![
        ("Doors.esm", fx::doors_plugin()),
        ("Scene.esp", plugin),
    ])
    .expect("directed world")
}

/// A scene's package is asked its conditions as its action starts, offstage
/// as on screen: one that stops holding stays, and the arrival is told to
/// the scene; one refused at the start is not taken up later, and is not
/// waited for.
#[test]
fn offstage_a_scene_package_keeps_the_answer_of_its_start() {
    let id = |local: u32| GlobalFormId::new(1, local);
    for held in [true, false] {
        // Stage 20 is set after the start: it ends the one and would
        // begin the other.
        let world = directed_world(if held { 0.0 } else { 1.0 });
        let reader = records_with_doors(Duration::ZERO);
        let mut g = Game::build_in(world, 10.0, reader, true, 60.0);
        g.until(|g| g.running());
        g.go_to_town();
        g.player = BED;
        g.until(|g| !g.running() && g.ai.offstage(gid(ACTOR)).is_some());
        let rt = g.host.runtime_mut().expect("runtime");
        assert!(rt.start_quest(id(HER_QUEST)));
        rt.run_ops(1_000_000);
        assert!(rt.start_scene(id(HER_SCENE), true));
        // The action starts, and is asked. Refused, it is complete and the
        // scene ends.
        for _ in 0..3 {
            g.frame();
        }
        let rt = g.host.runtime_mut().expect("runtime");
        let given = if held {
            vec![(gid(ACTOR), id(TO_TOWN))]
        } else {
            Vec::new()
        };
        assert_eq!(rt.scene_packages(), given);
        assert_eq!(rt.scene_playing(id(HER_SCENE)), held);
        rt.set_stage(id(HER_QUEST), 20);
        rt.run_ops(1_000_000);
        for _ in 0..300 {
            g.frame();
            let rt = g.host.runtime_mut().expect("runtime");
            if !rt.scene_playing(id(HER_SCENE)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let rt = g.host.runtime_mut().expect("runtime");
        assert!(!rt.scene_playing(id(HER_SCENE)), "the arrival, told");
        assert_eq!(rt.scene_packages(), []);
    }
}

/// The way to a reference, and whether it is in the walker's space, are by
/// where it is now, not by where its record has it.
#[test]
fn the_way_to_one_moved_to_another_space_is_by_where_it_is_now() {
    let world = doors_world().expect("door fixture");
    let mut h = host(&world);
    let (actor, door) = (gid(ACTOR), gid(fx::INN_FRONT_DOOR));
    let ways = Ways {
        here: Some(SpaceKey::Interior(gid(fx::INN))),
        doors: Vec::new(),
        toward: Default::default(),
    };
    let ask = |h: &ScriptHost| {
        let mut refs = RefCache::default();
        let mut host = GameHost {
            world: &world,
            runtime: h.runtime(),
            refs: &mut refs,
            ways: Some(&ways),
            nav: None,
            owners: None,
        };
        (host.way_to(actor, door), host.shares_space(actor, door))
    };
    let (way, here) = ask(&h);
    assert!(way.is_some() && here, "in the inn: {way:?} {here}");
    let rt = h.runtime_mut().expect("runtime");
    assert!(rt.set_reference_location(door, [0.0; 3], [0.0; 3], gid(fx::CELLAR)));
    assert_eq!(ask(&h), (None, false));
}

/// A body in a cell its record does not place it in is still there.
#[test]
fn a_body_that_lies_away_from_its_cell_is_there_to_be_seen() {
    let mut g = Game::new(12.0);
    g.until(|g| g.running());
    g.move_to(fx::TOWN_INN_DOOR, 2000.0);
    g.script("Kill", vec![Value::None]);
    let lies = g.position();
    g.go_to_town();
    g.until(|g| g.shown());
    for _ in 0..10 {
        g.frame();
    }
    assert!(!g.running(), "the dead do not run");
    assert_eq!(g.position(), lies);
    // And once more, after the cell was away.
    g.go_to_inn();
    g.frame();
    assert!(!g.shown());
    g.go_to_town();
    g.until(|g| g.shown());
}

/// A script takes a body away while the player is elsewhere: it is not
/// put back where it fell.
#[test]
fn a_body_a_script_moved_stays_where_it_was_moved() {
    let mut g = Game::new(12.0);
    g.until(|g| g.running());
    g.move_to(fx::TOWN_INN_DOOR, 2000.0);
    g.script("Kill", vec![Value::None]);
    let lay = g.position().expect("placed").to_array();
    let rt = g.host.runtime_mut().expect("runtime");
    assert!(rt.set_reference_location(gid(ACTOR), lay, [0.0; 3], gid(fx::CELLAR)));
    g.go_to_town();
    for _ in 0..30 {
        g.frame();
    }
    assert_eq!(g.cell(), Some(gid(fx::CELLAR)));
    assert!(!g.shown());
}
