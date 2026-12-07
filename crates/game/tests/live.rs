//! The AI in the game loop ([`LiveAi`]) over the door fixture of
//! `sky_world::testutil`: an innkeeper who works in the inn by day and
//! sleeps in the town at night (another space), with the script host
//! hiding and showing her and the runtime following where she is.
//!
//! No game data and no GPU: the scene is a [`RecordingScene`].

use std::sync::Arc;
use std::time::Duration;

use glam::Vec3;
use sky_ai::{ActorSpec, AiConfig, GameTime, Location, Package, PackageLocation, ProcedureKind};
use sky_game::adapt::{CellRef, Draw, actor_key};
use sky_game::ai::{CellActor, CellAi, Place};
use sky_game::boot::GameLog;
use sky_game::exterior::load_cell_with_refs;
use sky_game::live::{LiveAi, LiveConfig, LiveFrame};
use sky_game::scripts::{CellKey, FrameInput, HostConfig, ScriptHost};
use sky_game::setup::assemble_interior;
use sky_game::sink::RecordingScene;
use sky_game::sky::SkyClock;
use sky_game::travel::SpaceKey;
use sky_game::water::WaterOptions;
use sky_loadorder::GlobalFormId;
use sky_papyrus::MemorySource;
use sky_physics::{Gait, PlayerConfig};
use sky_records::package::PackageSchedule;
use sky_runtime::Runtime;
use sky_world::testutil::{self as fx, doors_world, gid};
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
        },
    ]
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
    };
    CellActor {
        spec,
        scale: 1.0,
        recipe: None,
        places: vec![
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
        ],
        home: Some(SpaceKey::Interior(gid(fx::INN))),
    }
}

fn live() -> LiveAi {
    LiveAi::new(
        LiveConfig {
            ai: AiConfig {
                full_radius: 2000.0,
                ..AiConfig::default()
            },
            ..LiveConfig::default()
        },
        Arc::new(|cell: GlobalFormId| {
            Some(CellAi {
                cell,
                navmeshes: Vec::new(),
                actors: if cell == gid(fx::INN) {
                    vec![innkeeper()]
                } else {
                    Vec::new()
                },
            })
        }),
    )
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

fn drawn_actor() -> CellRef {
    CellRef {
        id: gid(ACTOR),
        draw: Some(Draw {
            model: actor_key(gid(ACTOR)),
            transform: Transform {
                position: BAR.to_array(),
                ..Transform::default()
            },
            actor: None,
        }),
        light: None,
        enable_parent: None,
        initially_disabled: false,
        activatable: true,
        base: None,
        teleport: None,
        door: false,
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
    hour: f64,
}

impl Game {
    fn new(hour: f64) -> Game {
        let world = doors_world().expect("door fixture");
        world.prepare_lookups();
        let mut host = host(&world);
        host.cell_loaded(CellKey::Interior, inn_refs(&world));
        Game {
            world,
            host,
            scene: RecordingScene::default(),
            ai: live(),
            here: SpaceKey::Interior(gid(fx::INN)),
            player: Vec3::new(0.0, -100.0, 0.0),
            hour,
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
        let cells = self.cells();
        let ready = |_: Vec3| true;
        self.ai.update(LiveFrame {
            world: &self.world,
            host: Some(&mut self.host),
            scene: &mut self.scene,
            collision: None,
            here: Some(self.here),
            cells: &cells,
            player: self.player,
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
        self.host
            .runtime()
            .and_then(|rt| rt.position(gid(ACTOR)))
            .map(Vec3::from)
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
    // A script moves her: the AI follows.
    let moved = Vec3::new(-150.0, 20.0, 0.0);
    g.host
        .runtime_mut()
        .expect("runtime")
        .set_reference_placement(gid(ACTOR), moved.to_array(), [0.0; 3]);
    g.frame();
    let feet = g.ai.driver.ai.actor(gid(ACTOR)).map(|a| a.feet());
    assert_eq!(feet, Some(moved));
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
    // goes through the inn's door (she sleeps right by it) and is home.
    g.until(|g| g.ai.away(gid(ACTOR)).is_none());
    g.frame();
    assert!(g.ai.driver.ai.actor(gid(ACTOR)).is_none());
    assert!(!g.host.is_shown(gid(ACTOR)));
    assert!(!g.host.is_away(gid(ACTOR)));
    assert_eq!(g.position(), Some(BAR), "the runtime has her at work");
    g.go_to_inn();
    g.until(|g| g.ai.driver.ai.actor(gid(ACTOR)).is_some());
    g.frame();
    assert!(g.host.is_shown(gid(ACTOR)));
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
