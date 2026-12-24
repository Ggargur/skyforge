//! A dragon on the vanilla data: its movement types, and a flight on its
//! behavior graph (take off, fly a circle, hover, land); never run in CI:
//! `SKYRIM_DATA=... cargo test -p sky-game --test it flight_real:: -- --ignored --nocapture`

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

/// What a fight of the vanilla test cell's dragon did.
#[derive(Default)]
struct Fought {
    /// Seconds into the fight: the flier's phase each time it changed
    /// (none: on foot), and the brain's mode.
    phases: Vec<(f32, Option<Phase>)>,
    modes: Vec<(f32, String)>,
    /// When it shouted: the second, and whether it was in the air.
    shouts: Vec<(f32, bool)>,
}

/// The dragon of `aaaMarkers` (`--fly-actor 10fe97`) fights the player:
/// it takes off, shouts at the player from the air, lands to fight on
/// foot (the combat style's ground attack), takes off again and, killed
/// in the air, falls with the speed it flew at. Runs the game's AI with
/// its scripts and combat, no collision (the floor is the dragon's own
/// height).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_dragon_fights_takes_off_attacks_from_the_air_lands_and_dies() {
    use sky_ai::GameTime;
    use sky_game::ai::{AiDriver, AiFrame, CellAi};
    use sky_game::boot::{GameLog, boot};
    use sky_papyrus::{ObjRef, Value};
    use sky_runtime::form_handle;

    let Some(dir) = data() else { return };
    let setup = sky_game::setup::load_cell(&dir, None, None, "aaaMarkers").expect("load");
    let world = Arc::clone(&setup.world);
    let log = GameLog::new(None).expect("log");
    let mut rt = boot(Arc::clone(&world), Arc::clone(&setup.vfs), log)
        .expect("script startup")
        .runtime;
    let cell = setup.interior.cell;
    let scene = world.interior_cell(cell).expect("cell");
    let id = GlobalFormId::new(0, 0x10fe97);
    let placed = scene
        .actors
        .iter()
        .find(|a| a.reference == id)
        .expect("the dragon of aaaMarkers")
        .clone();
    assert!(!rt.is_disabled(id) && !rt.is_dead(id));
    let mut c = CellAi::read(
        &world,
        cell,
        std::slice::from_ref(&placed),
        setup.physics.player(),
    );
    sky_game::live::AiAssets::from_vfs(Arc::clone(&setup.vfs)).fill(&world, &scene, &mut c);
    assert!(
        c.actors.iter().all(|a| a.project.is_some()),
        "the dragon's behavior graph"
    );
    let start = Vec3::from(placed.transform.position);
    let mut driver = AiDriver::new(AiConfig::default());
    driver.combat.config = sky_game::combat::CombatConfig::from_world(&world);
    driver.add_cell(c);
    assert!(
        driver.ai.actor(id).unwrap().flight_speeds().is_some(),
        "its race flies"
    );

    // The foe: the player, standing 2500 units off, tough enough to last.
    let player = rt.player();
    rt.vm_mut().call_method(
        ObjRef::new(form_handle(player), "Actor"),
        "ModActorValue",
        vec![Value::from("Health"), Value::Float(1.0e6)],
    );
    rt.run_ops(100_000);
    let foe = start + Vec3::new(2500.0, 0.0, 0.0);
    driver.combat.start(id, player);
    let shouts = rt.actor_shouts(id);
    println!("the dragon's shouts: {shouts:?}");

    const DT: f32 = 1.0 / 60.0;
    let ready = |_: Vec3| true;
    let mut fought = Fought::default();
    let mut t = 0.0f32;
    let mut hour = 12.0f64;
    let mut voice = rt.voice_recovery(id);
    let mut went_up = false;
    let mut landed = false;
    let mut up_again = None;
    while t < 900.0 && !rt.is_dead(id) {
        hour += f64::from(DT) / 3600.0;
        driver.tick(AiFrame {
            world: &world,
            runtime: Some(&mut rt),
            collision: None,
            player: foe,
            dt: DT,
            time: GameTime::from_days_since_start(hour / 24.0),
            ground_ready: &ready,
            ways: None,
        });
        t += DT;
        let flier = driver.flights().flier(id);
        let phase = flier.map(|f| f.phase());
        if fought.phases.last().map(|(_, p)| *p) != Some(phase) {
            fought.phases.push((t, phase));
        }
        if let Some(b) = driver.flights().brain(id) {
            let m = format!("{:?}", b.mode())
                .split([' ', '{'])
                .next()
                .unwrap_or("")
                .to_owned();
            if fought.modes.last().map(|(_, q)| q) != Some(&m) {
                fought.modes.push((t, m));
            }
        }
        let v = rt.voice_recovery(id);
        if v > voice + 0.1 {
            fought.shouts.push((t, flier.is_some_and(|f| f.airborne())));
        }
        voice = v;
        let up = flier.is_some_and(|f| f.airborne());
        went_up |= up && flier.is_some_and(|f| f.pos().z > start.z + 800.0);
        landed |= went_up && flier.is_none() && !driver.ai.is_flying(id);
        // On foot after being up, and then up again: kill it in the air.
        if landed && up && up_again.is_none() {
            up_again = Some(t);
        }
        if up_again.is_some_and(|u| t > u + 12.0) {
            let f = driver.flights().flier(id).expect("still flying");
            println!(
                "killed at {t:.1} s, flying at {:.0} u/s, {:?}",
                f.speed(),
                f.pos()
            );
            assert!(rt.kill(id, Some(player)));
        }
    }
    // The frame after it died: it leaves its flight.
    driver.tick(AiFrame {
        world: &world,
        runtime: Some(&mut rt),
        collision: None,
        player: foe,
        dt: DT,
        time: GameTime::from_days_since_start(hour / 24.0),
        ground_ready: &ready,
        ways: None,
    });
    println!("phases: {:?}", fought.phases);
    println!("modes: {:?}", fought.modes);
    println!("shouts (s, airborne): {:?}", fought.shouts);

    assert!(went_up, "the dragon never took off");
    assert!(
        fought.shouts.iter().any(|(_, air)| *air),
        "it never shouted from the air: {:?}",
        fought.shouts
    );
    assert!(landed, "it never landed to fight on foot");
    assert!(up_again.is_some(), "it never took off again");
    assert!(rt.is_dead(id), "it did not die");
    // Dead in the air, it left its flight and its corpse gets its speed.
    assert!(driver.flights().flier(id).is_none());
    let crashes = driver.take_crashes();
    println!("crashes: {crashes:?}");
    let (who, v) = crashes.first().copied().expect("it crashed");
    assert_eq!(who, id);
    assert!(v.truncate().length() > 800.0, "{v:?}");
    assert!(driver.ai.actor(id).is_none(), "the dead are not run");
}

/// Dragonrend on the dragon of `aaaMarkers` in the air: it comes down
/// straight ahead, fights on foot, and is up again once the shout's
/// effect ends.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn dragonrend_brings_a_dragon_down_until_it_ends() {
    use sky_ai::GameTime;
    use sky_game::ai::{AiDriver, AiFrame, CellAi};
    use sky_game::boot::{GameLog, boot};
    use sky_papyrus::{ObjRef, Value};
    use sky_runtime::form_handle;

    let Some(dir) = data() else { return };
    let setup = sky_game::setup::load_cell(&dir, None, None, "aaaMarkers").expect("load");
    let world = Arc::clone(&setup.world);
    let log = GameLog::new(None).expect("log");
    let mut rt = boot(Arc::clone(&world), Arc::clone(&setup.vfs), log)
        .expect("script startup")
        .runtime;
    let cell = setup.interior.cell;
    let scene = world.interior_cell(cell).expect("cell");
    let id = GlobalFormId::new(0, 0x10fe97);
    let placed = scene.actors.iter().find(|a| a.reference == id);
    let placed = placed.expect("the dragon of aaaMarkers").clone();
    let mut c = CellAi::read(
        &world,
        cell,
        std::slice::from_ref(&placed),
        setup.physics.player(),
    );
    sky_game::live::AiAssets::from_vfs(Arc::clone(&setup.vfs)).fill(&world, &scene, &mut c);
    let start = Vec3::from(placed.transform.position);
    let mut driver = AiDriver::new(AiConfig::default());
    driver.combat.config = sky_game::combat::CombatConfig::from_world(&world);
    driver.add_cell(c);

    let player = rt.player();
    rt.vm_mut().call_method(
        ObjRef::new(form_handle(player), "Actor"),
        "ModActorValue",
        vec![Value::from("Health"), Value::Float(1.0e6)],
    );
    rt.run_ops(100_000);
    let foe = start + Vec3::new(2500.0, 0.0, 0.0);
    driver.combat.start(id, player);
    let rend = world
        .ids_with_signature(*b"SPEL")
        .into_iter()
        .find(|&s| world.edid_of(s).is_some_and(|e| e == "VoiceDragonrend1"))
        .expect("the first word's spell");

    const DT: f32 = 1.0 / 60.0;
    let ready = |_: Vec3| true;
    let (mut t, mut cast, mut down, mut over, mut up) = (0.0f32, None, None, None, None);
    while t < 400.0 && up.is_none() {
        rt.run_ops(10_000);
        driver.tick(AiFrame {
            world: &world,
            runtime: Some(&mut rt),
            collision: None,
            player: foe,
            dt: DT,
            time: GameTime::from_days_since_start(0.5 + f64::from(t) / 86_400.0),
            ground_ready: &ready,
            ways: None,
        });
        t += DT;
        let flier = driver.flights().flier(id);
        let high = flier.is_some_and(|f| f.pos().z > start.z + 800.0);
        match (cast, down, over) {
            (None, ..) if high && flier.is_some_and(|f| f.phase() == Phase::Flying) => {
                // What the shout's projectile does when it hits.
                let item = rt.magic_item(rend).expect("the spell");
                rt.apply_magic(sky_runtime::magic::Cast {
                    item: &item,
                    target: id,
                    caster: Some(player),
                    seconds: None,
                    splash: false,
                });
                rt.run_ops(10_000);
                assert!(!rt.allowed_to_fly(id), "the effect is on it");
                cast = Some((t, flier.unwrap().pos()));
            }
            (Some((at, from)), None, _) => {
                if flier.is_none() && !driver.ai.is_flying(id) {
                    let feet = driver.ai.actor(id).unwrap().feet();
                    println!(
                        "down {:.1} s after the shout, {:.0} units off",
                        t - at,
                        feet.truncate().distance(from.truncate())
                    );
                    assert!(!rt.allowed_to_fly(id), "it landed before the end");
                    down = Some(t);
                }
            }
            (Some((at, _)), Some(_), None) => {
                assert!(flier.is_none(), "up while it may not");
                if rt.allowed_to_fly(id) {
                    println!("the shout ended after {:.1} s", t - at);
                    over = Some(t);
                }
            }
            (_, _, Some(end)) if high => {
                println!("up again {:.1} s later", t - end);
                up = Some(t);
            }
            _ => {}
        }
    }
    assert!(cast.is_some() && down.is_some() && over.is_some() && up.is_some());
}
