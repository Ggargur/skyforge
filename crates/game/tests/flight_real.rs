//! A dragon on the vanilla data: its movement types, and a flight on its
//! behavior graph (take off, fly a circle, hover, land); never run in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --release --test flight_real -- --ignored --nocapture`

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use glam::{Vec2, Vec3};
use sky_ai::flight::Order;
use sky_ai::{ActorSpec, Ai, AiConfig, GraphPose, Phase};
use sky_game::animation::{Animator, vfs_projects};
use sky_game::flight::Flights;
use sky_loadorder::GlobalFormId;
use sky_physics::PlayerConfig;
use sky_records::RecordView;

const DT: f32 = 1.0 / 30.0;
fn dragon() -> GlobalFormId {
    GlobalFormId::new(0, 0x50)
}

fn race_named(world: &sky_world::World<'_>, edid: &str) -> GlobalFormId {
    world
        .ids_with_signature(*b"RACE")
        .into_iter()
        .find(|&id| {
            matches!(
                world.with_record(id, |_, body| {
                    sky_records::Race::decode(body, false).is_ok_and(|r| r.edid == edid)
                }),
                Some(Ok(true))
            )
        })
        .unwrap_or_else(|| panic!("no race {edid}"))
}

fn data() -> Option<PathBuf> {
    std::env::var_os("SKYRIM_DATA").map(PathBuf::from)
}

/// The races that name their movement types (`WKMV`...), and the ones the
/// editor-ID rule could not reach.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_races_name_their_movement_types() {
    let Some(dir) = data() else { return };
    let sources = sky_game::load::Sources::from_data(&dir, None, None).expect("sources");
    let world = sources.open_world().expect("world");
    let base = sky_game::physics::movement(&world);
    let speeds = sky_game::physics::RaceSpeeds::read(&world);
    let of = |edid: &str| speeds.movement(&world, race_named(&world, edid), base);

    // The dragon: its ground type, and the flying and hovering types.
    let dragon = of("DragonRace");
    println!("dragon: {dragon:?}");
    assert_eq!(dragon.default.walk.forward, 384.0);
    let flight = dragon.modes.flight.expect("the dragon flies");
    assert_eq!((flight.cruise, flight.fast), (2000.0, 7400.0));
    assert!(
        (flight.turn - std::f32::consts::FRAC_PI_2).abs() < 0.01,
        "{flight:?}"
    );
    assert!(
        (flight.hover_turn - std::f32::consts::FRAC_PI_4).abs() < 0.01,
        "{flight:?}"
    );
    // Alduin and the undead dragon fly the same way.
    for edid in ["AlduinRace", "UndeadDragonRace"] {
        assert_eq!(of(edid).modes.flight, Some(flight), "{edid}");
    }
    // The dragon priest is no dragon, and does not fly.
    assert!(of("DragonPriestRace").modes.flight.is_none());
    assert_eq!(of("DragonPriestRace").default.run.forward, 300.0);

    // A giant outside the prefix rule moves as a giant: it walks at
    // 62 and runs at 415 in combat only.
    for edid in ["GiantRace", "C00GiantOutsideWhiterunRace"] {
        let giant = of(edid);
        assert!((giant.default.run.forward - 61.84).abs() < 0.1, "{edid}");
        let combat = giant.modes.combat.expect("a giant has a combat type");
        assert!((combat.run.forward - 415.0).abs() < 1.0, "{edid}");
    }
    // A wolf spirit moves as a wolf.
    let wolf = of("C06WolfSpiritRace");
    assert!((wolf.default.run.forward - 555.56).abs() < 0.1, "{wolf:?}");
    // The dwarven machines: their combat types.
    let steam = of("DwarvenCenturionRace");
    assert!((steam.default.run.forward - 192.0).abs() < 0.5, "{steam:?}");
    let combat = steam.modes.combat.expect("the centurion has a combat type");
    assert!((combat.run.forward - 415.0).abs() < 0.5, "{combat:?}");
    let sphere = of("DwarvenSphereRace");
    assert!(sphere.modes.combat.is_some(), "{sphere:?}");
    // Creatures of the DLCs and the creation content, outside the prefix
    // rule, move as their kind.
    for (edid, run) in [
        ("DLC2MudcrabSolstheimRace", 146.0),
        ("ccVSVSSE002_SpiderRace", 360.2),
    ] {
        let r = of(edid).default.run.forward;
        assert!((r - run).abs() < 1.0, "{edid}: {r}");
    }
    // The people keep the player's types.
    assert_eq!(of("NordRace").default, base);
}

/// What a flight of the dragon did.
struct Flown {
    /// The graph's top state each time it changed, with the time.
    poses: Vec<(f32, GraphPose)>,
    /// The flier's phase each time it changed.
    phases: Vec<(f32, Phase)>,
    path: Vec<(f32, Vec3, f32)>,
    events: Vec<String>,
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_dragon_takes_off_flies_a_circle_and_lands_on_its_graph() {
    let Some(dir) = data() else { return };
    let sources = sky_game::load::Sources::from_data(&dir, None, None).expect("sources");
    let world = sources.open_world().expect("world");
    let vfs = Arc::new(sources.build_vfs().expect("vfs"));
    let base = sky_game::physics::movement(&world);
    let types = sky_game::physics::RaceSpeeds::read(&world).movement(
        &world,
        race_named(&world, "DragonRace"),
        base,
    );
    let project = vfs_projects(vfs)("meshes/actors/dragon/dragonproject.hkx").expect("dragon");

    let mut ai = Ai::new(AiConfig::default());
    ai.add(ActorSpec {
        reference: dragon(),
        packages: Vec::new(),
        feet: Vec3::ZERO,
        yaw: 0.0,
        editor_cell: None,
        cell: None,
        capsule: PlayerConfig {
            movement: types.default,
            ..PlayerConfig::default()
        },
        modes: types.modes,
    });
    let mut animators = HashMap::from([(dragon(), Animator::new(Arc::clone(&project), 0.0))]);
    // Settle in its ground idle.
    for _ in 0..30 {
        animators
            .get_mut(&dragon())
            .unwrap()
            .update(Vec3::ZERO, 0.0, 0.0, None, DT);
    }
    assert_eq!(
        animators[&dragon()].flight_pose(),
        Some(GraphPose::Ground),
        "{:?}",
        animators[&dragon()].states()
    );

    let centre = Vec3::new(0.0, 5000.0, 2200.0);
    let circle = Order::Circle {
        centre,
        radius: 3500.0,
        clockwise: false,
    };
    let mut flights = Flights::default();
    assert!(flights.fly(&mut ai, dragon(), circle));

    let mut flown = Flown {
        poses: Vec::new(),
        phases: Vec::new(),
        path: Vec::new(),
        events: Vec::new(),
    };
    let mut t = 0.0;
    let mut order = circle;
    let mut landed_at = None;
    let place = Vec3::new(1500.0, 1500.0, 0.0);
    while t < 240.0 {
        flights.step(DT, &mut ai, &mut animators, None);
        let a = ai.actor(dragon()).unwrap();
        let (feet, yaw) = (a.feet(), a.yaw());
        let anim = animators.get_mut(&dragon()).unwrap();
        anim.update(feet, yaw, 0.0, None, DT);
        t += DT;
        for e in anim.raised_events() {
            if flown.events.last().map(String::as_str) != Some(e) {
                flown.events.push(e.to_owned());
            }
        }
        if let Some(p) = anim.flight_pose()
            && flown.poses.last().map(|(_, q)| *q) != Some(p)
        {
            flown.poses.push((t, p));
        }
        if let Some(f) = flights.flier(dragon()) {
            if flown.phases.last().map(|(_, q)| *q) != Some(f.phase()) {
                flown.phases.push((t, f.phase()));
            }
            flown.path.push((t, f.pos(), f.speed()));
        }
        // Circle for a minute, then land.
        if t > 60.0 && matches!(order, Order::Circle { .. }) {
            order = Order::Land {
                at: place,
                heading: 0.5,
            };
            flights.fly(&mut ai, dragon(), order);
        }
        if flights.is_empty() && t > 61.0 {
            landed_at = Some(t);
            break;
        }
    }
    println!("graph states: {:?}", flown.poses);
    println!("flier phases: {:?}", flown.phases);
    println!("events: {:?}", flown.events);
    let landed_at = landed_at.expect("the dragon never landed");

    // The graph went through its states in order.
    let seen: Vec<GraphPose> = flown.poses.iter().map(|(_, p)| *p).collect();
    assert_eq!(
        seen,
        vec![
            GraphPose::TakeOff,
            GraphPose::Flight,
            GraphPose::Land,
            GraphPose::Ground
        ],
        "{:?}",
        flown.poses
    );
    // The flier waited for its clips: the take-off lasts as long as the
    // graph played it, and the landing too.
    let phases: Vec<Phase> = flown.phases.iter().map(|(_, p)| *p).collect();
    assert_eq!(
        phases,
        vec![Phase::TakingOff, Phase::Flying, Phase::Landing,]
    );
    // It reached its height and flew the circle at cruise speed.
    let aloft: Vec<_> = flown
        .path
        .iter()
        .filter(|(t, ..)| *t > 40.0 && *t < 60.0)
        .collect();
    assert!(!aloft.is_empty());
    for (_, p, speed) in &aloft {
        let r = p.truncate().distance(Vec2::new(centre.x, centre.y));
        assert!((r - 3500.0).abs() < 600.0, "radius {r} at {p:?}");
        assert!((p.z - centre.z).abs() < 200.0, "height {} at {p:?}", p.z);
        assert!((speed - 2000.0).abs() < 100.0, "speed {speed}");
    }
    // It landed on the place.
    let a = ai.actor(dragon()).unwrap();
    println!("landed at {landed_at:.1} s on {:?}", a.feet());
    assert!(
        a.feet().truncate().distance(place.truncate()) < 500.0,
        "{:?}",
        a.feet()
    );
    assert!(a.feet().z.abs() < 1.0);
    assert!(!ai.is_flying(dragon()));
    assert!(!animators[&dragon()].flies());
}
