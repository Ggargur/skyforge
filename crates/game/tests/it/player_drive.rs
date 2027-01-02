//! `SetPlayerAIDriven`: the player walked by a package over a synthetic
//! navmesh.

use std::sync::Arc;

use glam::Vec3;
use sky_ai::furniture::{Furniture, Marker, MarkerUse, Side};
use sky_ai::procedure::Allow;
use sky_ai::{ActorSpec, AiConfig, GameTime, Location, Package, PackageLocation, ProcedureKind};
use sky_esp::testutil::{group, record, sub, tes4};
use sky_game::ai::{AiDriver, AiFrame, load_navmesh};
use sky_game::boot::GameLog;
use sky_game::session::Input;
use sky_papyrus::MemorySource;
use sky_physics::{Gait, PlayerConfig};
use sky_records::navmesh::{NavTriangle, encode_nvnm};
use sky_records::package::PackageSchedule;
use sky_runtime::Runtime;
use sky_world::World;
use sky_world::testutil::{gid, world_of};
use winit::keyboard::KeyCode;

use crate::common::{Headless, boot};

const ME: u32 = 0x14;
const MARKER: u32 = 0x912;
const MARK: Vec3 = Vec3::new(900.0, 500.0, 0.0);

/// A floor of 1000 by 1000 units with a marker on it.
fn floor() -> Arc<World<'static>> {
    let triangle = |vertices, edges| NavTriangle {
        vertices,
        edges,
        flags: 0,
        cover: 0,
    };
    let nvnm = encode_nvnm(
        0x920,
        &[
            [0.0, 0.0, 0.0],
            [1000.0, 0.0, 0.0],
            [1000.0, 1000.0, 0.0],
            [0.0, 1000.0, 0.0],
        ],
        &[
            triangle([0, 1, 2], [-1, -1, 1]),
            triangle([0, 2, 3], [0, -1, -1]),
        ],
        &[],
    );
    let mut data = Vec::new();
    for v in MARK.to_array().into_iter().chain([0.0; 3]) {
        data.extend(v.to_le_bytes());
    }
    let mut marker = sub(b"NAME", &0x3bu32.to_le_bytes());
    marker.extend(sub(b"DATA", &data));
    let mut f = tes4(1, 2, &[], None);
    f.extend(group(*b"REFR", 0, &record(b"REFR", 0, MARKER, &marker)));
    let navm = record(b"NAVM", 0, 0x930, &sub(b"NVNM", &nvnm));
    f.extend(group(*b"NAVM", 0, &navm));
    world_of(vec![("Skyrim.esm", f)]).expect("world")
}

fn travel() -> Package {
    Package {
        id: gid(0x200),
        edid: "ToTheMarker".into(),
        procedure: ProcedureKind::Travel,
        schedule: PackageSchedule {
            month: -1,
            day_of_week: -1,
            date: 0,
            hour: -1,
            minute: -1,
            unused: [0; 3],
            duration: 0,
        },
        conditions: Vec::new(),
        location: Some(PackageLocation {
            place: Location::NearReference(gid(MARKER)),
            radius: 0.0,
        }),
        target: None,
        gait: Gait::Walk,
        allow: Allow::default(),
        tree: None,
        ignore_combat: false,
        weapon_drawn: false,
        combat_style: None,
        default_list: false,
        greet: None,
        act: None,
    }
}

struct Drive {
    world: Arc<World<'static>>,
    driver: AiDriver,
    feet: Vec3,
}

impl Drive {
    fn spec(&self) -> ActorSpec {
        ActorSpec {
            reference: gid(ME),
            packages: Vec::new(),
            feet: self.feet,
            yaw: 0.0,
            editor_cell: None,
            cell: None,
            capsule: PlayerConfig::default(),
            modes: Default::default(),
        }
    }

    /// Frames as the session runs them; where the player was put.
    fn run(&mut self, seconds: f32) -> Vec3 {
        for _ in 0..(seconds * 30.0) as usize {
            self.driver.drive_player(Some(self.spec()));
            self.driver.tick(AiFrame {
                world: &self.world,
                runtime: None,
                collision: None,
                player: self.feet,
                dt: 1.0 / 30.0,
                time: GameTime::from_days_since_start(0.5),
                ground_ready: &|_| true,
                ways: None,
            });
            if let Some((feet, _)) = self.driver.player_walked() {
                self.feet = feet;
                self.driver.player_put(feet);
            }
        }
        self.feet
    }
}

#[test]
fn a_package_walks_the_player_and_goes_on_from_where_it_is_moved() {
    let world = floor();
    let mut driver = AiDriver::new(AiConfig::default());
    let mesh = load_navmesh(&world, gid(0x930)).expect("navmesh");
    driver.nav.add(Arc::new(mesh));
    // Above the navmesh, as a script may leave it: it walks all the same.
    let start = Vec3::new(100.0, 500.0, 120.0);
    let mut d = Drive {
        world,
        driver,
        feet: start,
    };
    let me = gid(ME);
    d.driver.drive_player(Some(d.spec()));
    let ai = d.driver.ai_of(me, me);
    assert!(ai.set_scene_package(me, Some(travel())));
    assert!(d.run(2.0).x > start.x + 50.0);
    // The actors' AI never has the player.
    assert!(d.driver.ai.actors().is_empty());

    // Moved by a script: the walk goes on from there, not from where it
    // was.
    d.feet = Vec3::new(500.0, 100.0, 120.0);
    let after = d.run(0.5);
    assert!(after.y < 200.0, "{after}");
    let end = d.run(20.0);
    assert!(end.distance(MARK) < 100.0, "{end}");

    d.driver.drive_player(None);
    assert_eq!(d.driver.player_walked(), None);
    d.driver.drive_player(Some(d.spec()));
    d.driver.reset(Vec::new());
    assert_eq!(d.driver.player_walked(), None);
}

/// The seat is reserved for the whole walk there; the player is on it only
/// once it has got to it.
#[test]
fn a_player_on_its_way_to_a_seat_does_not_sit_yet() {
    let world = floor();
    let log = GameLog::new(None).expect("log");
    let mut rt = Runtime::new(Arc::clone(&world), MemorySource::default(), log);
    rt.start_new_game().expect("startup");
    let mut driver = AiDriver::new(AiConfig::default());
    let mesh = load_navmesh(&world, gid(0x930)).expect("navmesh");
    driver.nav.add(Arc::new(mesh));
    driver.ai.furniture.set_cell(
        gid(0x920),
        vec![Furniture {
            reference: gid(MARKER),
            markers: vec![Marker::new(MARK, 0.0, MarkerUse::Sit, Side::Front)],
            bedroll: false,
            perch: false,
            keywords: Vec::new(),
            wait: 0.0,
            list: None,
        }],
    );
    let mut d = Drive {
        world,
        driver,
        feet: Vec3::new(300.0, 500.0, 0.0),
    };
    let me = gid(ME);
    d.driver.drive_player(Some(d.spec()));
    let sit = Package {
        procedure: ProcedureKind::Sit,
        ..travel()
    };
    d.driver.ai_of(me, me).set_scene_package(me, Some(sit));
    let mut sitting = |d: &mut Drive| {
        d.driver.tell_furniture(&mut rt);
        let used = rt.with_queries(|q| q.furniture_use(me));
        used.expect("told").sitting
    };
    d.run(2.0);
    assert!(d.driver.ai.furniture.seat_of(me).is_some(), "reserved");
    assert_eq!(sitting(&mut d), 0, "walking at {}", d.feet);
    d.run(20.0);
    assert_eq!(sitting(&mut d), 3, "at {}", d.feet);
}

/// At its seat the walk names the furniture, for the player to take with
/// its own graph; the walk ending then keeps the player's seat, and gives
/// it up when the player took none.
#[test]
fn a_walk_that_ends_on_furniture_leaves_the_players_own_seat() {
    for takes in [true, false] {
        let world = floor();
        let mut driver = AiDriver::new(AiConfig::default());
        let mesh = load_navmesh(&world, gid(0x930)).expect("navmesh");
        driver.nav.add(Arc::new(mesh));
        driver.ai.furniture.set_cell(
            gid(0x920),
            vec![Furniture {
                reference: gid(MARKER),
                markers: vec![Marker::new(MARK, 0.0, MarkerUse::Sit, Side::Front)],
                bedroll: false,
                perch: false,
                keywords: Vec::new(),
                wait: 0.0,
                list: None,
            }],
        );
        let mut d = Drive {
            world,
            driver,
            feet: Vec3::new(300.0, 500.0, 0.0),
        };
        let me = gid(ME);
        d.driver.drive_player(Some(d.spec()));
        let sit = Package {
            procedure: ProcedureKind::Sit,
            ..travel()
        };
        d.driver.ai_of(me, me).set_scene_package(me, Some(sit));
        d.run(2.0);
        assert_eq!(d.driver.player_package_seat(), None, "still walking");
        d.run(20.0);
        assert_eq!(d.driver.player_package_seat(), Some(gid(MARKER)));
        assert_eq!(d.driver.player_package(), Some(gid(0x200)));
        if takes {
            let seat = d.driver.player_take_seat(me, gid(MARKER), d.feet);
            assert!(seat.is_some());
        }
        d.driver.drive_player(None);
        assert_eq!(d.driver.player_package_seat(), None);
        assert_eq!(d.driver.ai.furniture.seat_of(me).is_some(), takes);
    }
}

/// Through a session: the movement keys do nothing while the AI drives the
/// player, and its death ends the driving.
#[test]
fn a_session_holds_a_driven_players_keys_and_death_ends_the_driving() {
    let mut r = boot();
    r.until("the scripts", 30, |s, _| s.runtime().is_some());
    let drive = |r: &mut Headless, on| {
        let rt = r.session.runtime_mut().expect("scripts");
        rt.edit_controls(|c| c.ai_driven = on);
    };
    let travel = |r: &mut Headless| {
        let from = r.step(&Input::default()).camera.position;
        r.step(&Input::press(KeyCode::KeyW));
        for _ in 0..60 {
            r.step(&Input::default());
        }
        let to = r.step(&Input::release(KeyCode::KeyW)).camera.position;
        to.truncate().distance(from.truncate())
    };
    drive(&mut r, true);
    assert!(travel(&mut r) < 1.0);
    // Put where the walk has it every frame, it is not falling.
    assert!(r.session.player_grounded());
    drive(&mut r, false);
    assert!(travel(&mut r) > 1.0);
    drive(&mut r, true);
    let rt = r.session.runtime_mut().expect("scripts");
    let me = rt.player();
    rt.kill(me, None);
    r.until("the dead to be let go", 30, |s, _| {
        !s.player_controls().ai_driven
    });
}
