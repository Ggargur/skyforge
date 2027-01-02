//! A rider and its horse: a package that asks for the horse is walked by
//! it, and every way off.

use std::collections::HashMap;

use glam::Vec3;
use sky_ai::navmesh::NavWorld;
use sky_ai::procedure::Allow;
use sky_ai::{
    ActorSpec, Ai, AiConfig, AiEvent, AiHost, Frame, GameTime, Location, Order, Package,
    PackageLocation, ProcedureKind,
};
use sky_loadorder::GlobalFormId;
use sky_physics::{Gait, PlayerConfig};

use crate::actors::{floor_nav, gid, schedule};

const RIDER: u32 = 0x50;
const HORSE: u32 = 0x51;
const MARKER: u32 = 0x100;
const RIDE: u32 = 0x200;
const AFOOT: u32 = 0x201;
const STAY: u32 = 0x202;

struct Host {
    refs: HashMap<GlobalFormId, Vec3>,
    /// The horse has a cart tied to it.
    cart: bool,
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
    fn draws_cart(&mut self, actor: GlobalFormId) -> bool {
        self.cart && actor == gid(HORSE)
    }
}

fn travel(id: u32, ride: bool) -> Package {
    Package {
        id: gid(id),
        edid: format!("Travel{id:x}"),
        procedure: ProcedureKind::Travel,
        schedule: schedule(-1, 0),
        conditions: Vec::new(),
        location: (id != STAY).then(|| PackageLocation {
            place: Location::NearReference(gid(MARKER)),
            radius: 0.0,
        }),
        target: None,
        gait: Gait::Walk,
        allow: Allow {
            ride,
            ..Allow::default()
        },
        tree: None,
        ignore_combat: false,
        weapon_drawn: false,
        combat_style: None,
        default_list: false,
        greet: None,
        act: None,
    }
}

struct World {
    ai: Ai,
    nav: NavWorld,
    host: Host,
    player: Vec3,
    /// The ground is loaded up to this far along x.
    ground: f32,
}

impl World {
    fn new() -> World {
        let mut ai = Ai::new(AiConfig::default());
        for (r, packages, x) in [
            (RIDER, vec![travel(RIDE, true)], 500.0),
            (HORSE, vec![travel(STAY, false)], 600.0),
        ] {
            ai.add(ActorSpec {
                reference: gid(r),
                packages,
                feet: Vec3::new(x, 500.0, 0.0),
                yaw: 0.0,
                editor_cell: None,
                cell: None,
                capsule: PlayerConfig::default(),
                modes: Default::default(),
            });
        }
        ai.set_horse(gid(RIDER), Some(gid(HORSE)));
        World {
            player: Vec3::new(1500.0, 500.0, 0.0),
            ai,
            nav: floor_nav(),
            host: Host {
                refs: HashMap::from([(gid(MARKER), Vec3::new(2400.0, 500.0, 0.0))]),
                cart: false,
            },
            ground: f32::INFINITY,
        }
    }

    fn tick(&mut self, seconds: f32) -> Vec<AiEvent> {
        let mut events = Vec::new();
        let ground = self.ground;
        for _ in 0..(seconds * 30.0) as usize {
            let (e, _) = self.ai.tick(
                Frame {
                    dt: 1.0 / 30.0,
                    time: GameTime::from_days_since_start(0.5),
                    nav: &self.nav,
                    collision: None,
                    player: self.player,
                    ground_ready: &|p| p.x < ground,
                },
                &mut self.host,
            );
            events.extend(e);
        }
        events
    }

    /// A scene gives the rider a package without the ride, or takes it
    /// back.
    fn on_foot(&mut self, yes: bool) {
        let package = yes.then(|| travel(AFOOT, false));
        assert!(self.ai.set_scene_package(gid(RIDER), package));
    }

    fn feet(&self, r: u32) -> Vec3 {
        self.ai.actor(gid(r)).expect("run").feet()
    }

    fn mounted(&self) -> bool {
        let on = self.ai.actor(gid(RIDER)).expect("rider").mount();
        let ridden = self.ai.actor(gid(HORSE)).is_some_and(|h| h.is_ridden());
        assert_eq!(on.is_some(), ridden);
        on == Some(gid(HORSE))
    }
}

#[test]
fn the_horse_walks_the_riders_package_and_the_rider_hears_its_end() {
    let mut w = World::new();
    w.tick(3.0);
    assert!(w.mounted());
    assert_eq!(w.feet(RIDER), w.feet(HORSE));
    assert!(w.feet(HORSE).x > 650.0, "{}", w.feet(HORSE));
    let events = w.tick(40.0);
    assert!(w.feet(HORSE).x > 2300.0, "{}", w.feet(HORSE));
    assert_eq!(w.feet(RIDER), w.feet(HORSE));
    let ended = AiEvent::End {
        actor: gid(RIDER),
        package: gid(RIDE),
    };
    assert_eq!(
        events.iter().filter(|e| **e == ended).count(),
        1,
        "{events:?}"
    );
}

#[test]
fn a_package_that_does_not_ask_puts_the_rider_down_beside_its_horse() {
    let mut w = World::new();
    w.tick(3.0);
    w.on_foot(true);
    w.tick(0.1);
    assert!(!w.mounted());
    let (rider, horse) = (w.feet(RIDER), w.feet(HORSE));
    assert!(rider.truncate().distance(horse.truncate()) > 20.0);
    // It walks on by itself, and the horse stays.
    w.tick(3.0);
    assert!(w.feet(RIDER).x > rider.x + 50.0);
    assert_eq!(w.feet(HORSE), horse);
}

#[test]
fn a_fight_a_vehicle_a_script_or_a_horse_gone_take_the_rider_off() {
    type Way = fn(&mut World);
    let ways: [(&str, Way); 6] = [
        ("the rider fights", |w| {
            w.ai.set_combat(gid(RIDER), Some(Order::Stand));
        }),
        ("the horse fights", |w| {
            w.ai.set_combat(gid(HORSE), Some(Order::Stand));
        }),
        ("the rider on a vehicle", |w| {
            w.ai.ride(gid(RIDER), Some((Vec3::new(100.0, 100.0, 0.0), 0.0)));
        }),
        ("the horse on a vehicle", |w| {
            w.ai.ride(gid(HORSE), Some((Vec3::new(100.0, 100.0, 0.0), 0.0)));
        }),
        ("a script moves the rider", |w| {
            w.ai.unseat(gid(RIDER));
            w.ai.teleport(gid(RIDER), Vec3::new(100.0, 100.0, 0.0));
        }),
        ("a script moves the horse", |w| {
            w.ai.unseat(gid(HORSE));
            w.ai.teleport(gid(HORSE), Vec3::new(100.0, 100.0, 0.0));
        }),
    ];
    for (name, way) in ways {
        let mut w = World::new();
        w.tick(3.0);
        assert!(w.mounted(), "{name}");
        way(&mut w);
        w.tick(2.0);
        assert!(!w.mounted(), "{name}");
    }
    let mut w = World::new();
    w.tick(3.0);
    w.ai.remove(gid(HORSE));
    let at = w.feet(RIDER);
    w.tick(2.0);
    assert!(w.ai.actor(gid(RIDER)).expect("rider").mount().is_none());
    // Left where the horse was, on foot.
    assert!(w.feet(RIDER).x > at.x + 50.0);
}

#[test]
fn a_script_s_move_holds_until_another_package_runs() {
    let mut w = World::new();
    w.tick(3.0);
    w.ai.unseat(gid(RIDER));
    w.tick(2.0);
    assert!(!w.mounted());
    w.on_foot(true);
    w.tick(0.5);
    w.on_foot(false);
    w.tick(0.5);
    assert!(w.mounted());
}

#[test]
fn a_load_puts_the_rider_back_and_its_package_goes_on() {
    let mut w = World::new();
    w.tick(10.0);
    let memories = w.ai.memories();
    let (at, horse) = (w.feet(RIDER), w.feet(HORSE));
    let mut again = World::new();
    again.ai.restore(memories);
    for (r, feet) in [(RIDER, at), (HORSE, horse)] {
        again.ai.teleport(gid(r), feet);
    }
    let events = again.tick(1.5);
    assert!(again.mounted());
    let restarted = events
        .iter()
        .any(|e| matches!(e, AiEvent::Start { actor, .. } if *actor == gid(RIDER)));
    assert!(!restarted, "{events:?}");
    assert!(again.feet(HORSE).x > horse.x);
}

/// Data a mod could hold: two riders of one horse, riders of each other,
/// a horse that is its own rider, one that is not run.
#[test]
fn a_horse_takes_one_rider_and_a_rider_is_no_horse() {
    let mut w = World::new();
    w.ai.add(ActorSpec {
        reference: gid(0x52),
        packages: vec![travel(RIDE, true)],
        feet: Vec3::new(700.0, 500.0, 0.0),
        yaw: 0.0,
        editor_cell: None,
        cell: None,
        capsule: PlayerConfig::default(),
        modes: Default::default(),
    });
    w.host.refs.insert(gid(0x52), Vec3::ZERO);
    let count = |w: &World| {
        let on = w.ai.actors().iter().filter(|a| a.mount().is_some());
        (
            on.count(),
            w.ai.actors().iter().filter(|a| a.is_ridden()).count(),
        )
    };
    for (second, horse) in [(0x52, HORSE), (HORSE, RIDER), (0x52, 0x52), (0x52, 0x999)] {
        w.ai.set_horse(gid(second), Some(gid(horse)));
        for _ in 0..10 {
            w.tick(0.2);
            assert_eq!(count(&w), (1, 1), "{second:x} on {horse:x}");
        }
        w.ai.set_horse(gid(second), None);
    }
}

fn rides_ended(events: &[AiEvent]) -> usize {
    let ended = AiEvent::End {
        actor: gid(RIDER),
        package: gid(RIDE),
    };
    events.iter().filter(|e| **e == ended).count()
}

#[test]
fn a_mounted_rider_s_detour_ends_and_its_package_goes_on() {
    let mut w = World::new();
    w.tick(3.0);
    let aside = w.feet(HORSE) + Vec3::new(0.0, 300.0, 0.0);
    w.ai.detour(gid(RIDER), Some(aside));
    let events = w.tick(20.0);
    assert!(!w.ai.on_detour(gid(RIDER)));
    assert_eq!(rides_ended(&events), 0, "{events:?}");
    let events = w.tick(40.0);
    assert!(w.mounted());
    assert!(w.feet(HORSE).x > 2300.0, "{}", w.feet(HORSE));
    assert_eq!(rides_ended(&events), 1, "{events:?}");
}

#[test]
fn a_save_keeps_a_script_s_move() {
    let mut w = World::new();
    w.tick(3.0);
    w.ai.unseat(gid(RIDER));
    w.ai.teleport(gid(RIDER), Vec3::new(2000.0, 900.0, 0.0));
    w.tick(1.0);
    let memories = w.ai.memories();
    let (at, horse) = (w.feet(RIDER), w.feet(HORSE));
    let mut again = World::new();
    again.ai.restore(memories);
    for (r, feet) in [(RIDER, at), (HORSE, horse)] {
        again.ai.teleport(gid(r), feet);
    }
    again.tick(1.5);
    assert!(!again.mounted());
    assert!(
        again.feet(RIDER).distance(at) < 200.0,
        "{}",
        again.feet(RIDER)
    );
    // A save of the loaded game keeps it too.
    assert!(again.ai.memories().iter().any(|m| m.unseated));
}

#[test]
fn a_script_s_move_of_a_rider_off_its_horse_holds_too() {
    let mut w = World::new();
    w.tick(3.0);
    w.ai.set_combat(gid(RIDER), Some(Order::Stand));
    w.tick(1.0);
    assert!(!w.mounted());
    w.ai.unseat(gid(RIDER));
    w.ai.teleport(gid(RIDER), Vec3::new(2000.0, 2000.0, 0.0));
    w.ai.set_combat(gid(RIDER), None);
    w.tick(1.0);
    assert!(!w.mounted());
}

#[test]
fn a_move_by_the_game_takes_the_horse_with_its_rider() {
    let mut w = World::new();
    w.tick(3.0);
    let to = Vec3::new(2000.0, 900.0, 0.0);
    w.ai.teleport(gid(RIDER), to);
    assert_eq!(w.feet(HORSE), to);
    w.tick(0.1);
    assert!(w.mounted());
    assert!(w.feet(RIDER).distance(to) < 50.0, "{}", w.feet(RIDER));
}

#[test]
fn a_horse_taken_from_its_marker_stays_where_its_rider_left_it() {
    use sky_ai::furniture::{Furniture, Marker, MarkerUse, Side};
    let mut w = World::new();
    let at = Vec3::new(700.0, 500.0, 0.0);
    w.ai.furniture.set_cell(
        gid(0x10),
        vec![Furniture {
            reference: gid(0x300),
            markers: vec![Marker::new(at, 0.0, MarkerUse::Sit, Side::Front)],
            bedroll: false,
            perch: false,
            keywords: Vec::new(),
            wait: 0.0,
            list: None,
        }],
    );
    w.host.refs.insert(gid(0x300), at);
    let mut graze = travel(STAY, false);
    graze.procedure = ProcedureKind::Sit;
    graze.location = Some(PackageLocation {
        place: Location::NearReference(gid(0x300)),
        radius: 300.0,
    });
    w.ai.add(ActorSpec {
        reference: gid(HORSE),
        packages: vec![graze],
        feet: Vec3::new(600.0, 500.0, 0.0),
        yaw: 0.0,
        editor_cell: None,
        cell: None,
        capsule: PlayerConfig::default(),
        modes: Default::default(),
    });
    w.on_foot(true);
    w.tick(5.0);
    let using = |w: &World| {
        let h = w.ai.actor(gid(HORSE)).expect("horse");
        (h.using().is_some(), h.pose().is_some())
    };
    assert_eq!(using(&w), (true, true));
    w.on_foot(false);
    w.tick(8.0);
    assert!(w.mounted());
    assert_eq!(using(&w), (false, false));
    let left = w.feet(HORSE);
    assert!(left.x > 900.0, "{left}");
    w.on_foot(true);
    w.tick(0.1);
    assert!(!w.mounted());
    assert!(w.feet(HORSE).distance(left) < 50.0, "{}", w.feet(HORSE));
}

#[test]
fn a_far_rider_goes_by_its_own_package_not_its_horses_default_one() {
    let mut w = World::new();
    let mut own = travel(STAY, false);
    own.default_list = true;
    w.ai.add(ActorSpec {
        reference: gid(HORSE),
        packages: vec![own],
        feet: Vec3::new(600.0, 500.0, 0.0),
        yaw: 0.0,
        editor_cell: None,
        cell: None,
        capsule: PlayerConfig::default(),
        modes: Default::default(),
    });
    w.ai.set_horse(gid(RIDER), Some(gid(HORSE)));
    w.player = Vec3::new(100_000.0, 500.0, 0.0);
    w.tick(10.0);
    assert!(w.mounted());
    assert!(w.feet(HORSE).x > 1000.0, "{}", w.feet(HORSE));
}

/// A cart stays where the ground under it is not loaded: the horse that
/// draws it waits there too, near the player or far, rather than walk on
/// alone.
#[test]
fn a_horse_drawing_a_cart_waits_for_the_ground_to_load() {
    for (cart, player) in [(true, 1500.0), (true, 100_000.0), (false, 100_000.0)] {
        let mut w = World::new();
        w.host.cart = cart;
        w.player.x = player;
        w.ground = 1000.0;
        w.tick(40.0);
        let at = w.feet(HORSE).x;
        if cart {
            assert!((900.0..1100.0).contains(&at), "{at}");
            w.ground = f32::INFINITY;
            w.tick(40.0);
            assert!(w.feet(HORSE).x > 2300.0, "{}", w.feet(HORSE));
        } else {
            assert!(at > 2300.0, "no cart: {at}");
        }
    }
}
