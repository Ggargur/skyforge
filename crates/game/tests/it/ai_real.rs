//! NPCs following their packages on the real game data, headless: the
//! Bannered Mare (with physics capsules) and Whiterun's streets (navmesh
//! only) for game hours at a high time scale, with the script runtime
//! answering package conditions. Reports each NPC's packages and where it
//! ends up, the AI tick cost and the pathfinding time. A third test
//! renders an NPC mid-walk (needs a GPU).
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it ai_real:: -- --ignored --nocapture --test-threads 1
//! ```

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_ai::actor::RESCUE_DEPTH;
use sky_ai::furniture::MarkerUse;
use sky_ai::navmesh::STAND_TOLERANCE;
use sky_ai::{AiConfig, GameTime};
use sky_game::ai::{AiDriver, AiFrame, CellAi};
use sky_game::boot::{GameLog, boot};
use sky_game::doors::{self, Destination};
use sky_game::physics::{PhysicsData, PhysicsSink, collision_layers, vfs_source};
use sky_game::sink::{RecordingScene, SceneSink};
use sky_hkx::AnimationContainer;
use sky_loadorder::GlobalFormId;
use sky_physics::CollisionWorld;
use sky_runtime::Runtime;
use sky_vfs::Vfs;
use sky_world::World;

const THREADS: usize = 4;
const DT: f32 = 1.0 / 60.0;
/// Of the 31 enabled living Whiterun actors in range (the skeleton corpse
/// starts dead and runs no AI), those placed on the
/// navmesh (within [`STAND_TOLERANCE`] of it) and those over one in plan
/// view: most stand about 300 units above the only navmesh under them
/// (checked against every `NAVM` of the worldspace), so they stay put. A
/// lookup regression shows up as fewer.
const ON_NAV: usize = 1;
const OVER_NAV: usize = 16;

fn data_dir() -> Option<PathBuf> {
    let d = std::env::var_os("SKYRIM_DATA").map(PathBuf::from);
    if d.is_none() {
        eprintln!("SKYRIM_DATA not set; skipping");
    }
    d
}

/// The first `EDID` of a record.
fn edid(world: &World<'_>, id: GlobalFormId) -> String {
    world
        .with_record(id, |_, body| {
            let d = body.data();
            if d.len() >= 6 && &d[..4] == b"EDID" {
                let n = u16::from_le_bytes([d[4], d[5]]) as usize;
                let s = d.get(6..6 + n).unwrap_or_default();
                String::from_utf8_lossy(s).trim_end_matches('\0').to_owned()
            } else {
                format!("{id:?}")
            }
        })
        .and_then(Result::ok)
        .unwrap_or_else(|| format!("{id:?}"))
}

fn start_runtime(world: &Arc<World<'static>>, vfs: &Arc<sky_vfs::Vfs>) -> Runtime {
    let t = Instant::now();
    let log = GameLog::new(None).expect("log");
    let b = boot(Arc::clone(world), Arc::clone(vfs), log).expect("script startup");
    eprintln!("scripts started in {:.2?}", t.elapsed());
    b.runtime
}

#[derive(Default)]
struct Report {
    ticks: Vec<Duration>,
    /// The CPU time of each `tick` call, which load does not stretch.
    cpu_ticks: Vec<Duration>,
    path_time: Duration,
    max_path_tick: Duration,
    /// Path work (triangles expanded and string-pulled) of the tick that
    /// did the most.
    max_path_nodes: usize,
    paths: usize,
    path_failures: usize,
    deferred: usize,
    /// Collision world steps (not part of the AI tick).
    physics: Duration,
    /// Package changes per actor: (game hour, package).
    history: BTreeMap<GlobalFormId, Vec<(f32, String)>>,
    /// Actor-ticks spent on furniture or markers, by use.
    uses: BTreeMap<String, usize>,
    /// Actors that used furniture or a marker, by use.
    users: BTreeMap<String, std::collections::BTreeSet<GlobalFormId>>,
    /// Actors that ran a furniture package (sleep, sit, eat, idle
    /// marker) at some point, and those of them that held a pose.
    wanted: std::collections::BTreeSet<GlobalFormId>,
    reached: std::collections::BTreeSet<GlobalFormId>,
}

/// Runs the AI from game hour `start` for `hours` at `time_scale` game
/// seconds per real second, 60 ticks a second.
#[allow(clippy::too_many_arguments)]
fn simulate(
    world: &World<'_>,
    driver: &mut AiDriver,
    mut runtime: Option<&mut Runtime>,
    mut collision: Option<&mut CollisionWorld>,
    player: Vec3,
    start: f64,
    hours: f64,
    time_scale: f64,
) -> Report {
    let ticks = (hours * 3600.0 / time_scale / f64::from(DT)) as usize;
    let ready = |_: Vec3| true;
    let trace = std::env::var("TRACE_REF").ok();
    let mut r = Report::default();
    for k in 0..ticks {
        let hour = start + k as f64 * f64::from(DT) * time_scale / 3600.0;
        // The game loop steps the collision world before the actors move
        // (as the player's rig does).
        let step_started = Instant::now();
        if let Some(c) = collision.as_deref_mut() {
            c.update(Duration::from_millis(2));
            c.set_focus(player);
            c.step();
        }
        r.physics += step_started.elapsed();
        let tick_cpu = cpu_time::ThreadTime::now();
        let (_, s) = driver.tick(AiFrame {
            world,
            runtime: runtime.as_deref_mut(),
            collision: collision.as_deref_mut(),
            player,
            dt: DT,
            time: GameTime::from_days_since_start(hour / 24.0),
            ground_ready: &ready,
            ways: None,
        });
        // The sky_ai tick and the combat brain (#100).
        r.ticks.push(s.time + driver.combat.last_time);
        r.cpu_ticks.push(tick_cpu.elapsed());
        r.max_path_nodes = r.max_path_nodes.max(s.path_nodes);
        r.path_time += s.path_time;
        r.max_path_tick = r.max_path_tick.max(s.path_time);
        r.paths += s.paths;
        r.path_failures += s.path_failures;
        r.deferred += s.deferred;
        // TRACE_REF=<raw reference> prints that actor's state every four game
        // minutes.
        if k % (60 * 240 / 240) == 0
            && let Some(want) = trace.as_deref()
        {
            for a in driver.ai.actors() {
                if format!("{:?}", a.reference) == format!("GlobalFormId({want})") {
                    eprintln!(
                        "{:05.2}h {:?} {:?} at {:.0?} pose {:?} using {:?} paths {} failed {} pkg {:?}",
                        hour % 24.0,
                        a.activity(),
                        a.procedure_kind(),
                        a.feet(),
                        a.pose(),
                        a.using(),
                        a.stats.paths,
                        a.stats.path_failures,
                        a.package().map(|p| p.edid.clone())
                    );
                }
            }
        }
        for a in driver.ai.actors() {
            if matches!(
                a.procedure_kind(),
                Some(
                    sky_ai::ProcedureKind::Sleep
                        | sky_ai::ProcedureKind::Sit
                        | sky_ai::ProcedureKind::Eat
                        | sky_ai::ProcedureKind::UseIdleMarker
                )
            ) {
                r.wanted.insert(a.reference);
            }
            if a.pose().is_some() {
                r.reached.insert(a.reference);
            }
            if let Some((kind, _, _)) = a.pose() {
                let k = format!("{kind:?}");
                *r.uses.entry(k.clone()).or_default() += 1;
                r.users.entry(k).or_default().insert(a.reference);
            }
            let name = a.package().map_or("-".to_owned(), |p| p.edid.clone());
            let h = r.history.entry(a.reference).or_default();
            if h.last().is_none_or(|(_, n)| *n != name) {
                h.push(((hour % 24.0) as f32, name));
            }
        }
    }
    r
}

fn print_report(
    label: &str,
    world: &World<'_>,
    driver: &AiDriver,
    r: &Report,
    bases: &BTreeMap<GlobalFormId, GlobalFormId>,
) {
    let mut t = r.ticks.clone();
    t.sort_unstable();
    let pct = |p: f64| t[((t.len() - 1) as f64 * p) as usize];
    let mean = t.iter().sum::<Duration>() / t.len().max(1) as u32;
    eprintln!(
        "{label}: {} actors, {} ticks; AI tick mean {mean:.2?} p50 {:.2?} p99 {:.2?} max {:.2?}; \
         {} paths in {:.2?} ({:.1?} per path, max {:.2?} in one tick), {} failed, {} actor-ticks deferred; \
         collision steps {:.2?} per tick",
        driver.ai.actors().len(),
        t.len(),
        pct(0.5),
        pct(0.99),
        pct(1.0),
        r.paths,
        r.path_time,
        r.path_time / r.paths.max(1) as u32,
        r.max_path_tick,
        r.path_failures,
        r.deferred,
        r.physics / t.len().max(1) as u32,
    );
    for (k, n) in &r.uses {
        let who = r.users.get(k).map_or(0, |u| u.len());
        eprintln!("  furniture {k}: {who} actors, {n} actor-ticks");
    }
    for a in driver.ai.actors() {
        let name = bases
            .get(&a.reference)
            .map_or_else(String::new, |b| edid(world, *b));
        let packages: Vec<String> = r
            .history
            .get(&a.reference)
            .map(|h| h.iter().map(|(t, p)| format!("{t:05.2}h {p}")).collect())
            .unwrap_or_default();
        let s = &a.stats;
        eprintln!(
            "  {name} {:?}: {:?} {:?} -> {:.0?} (from {:.0?}), walked {:.0}, {} paths ({} failed), \
             {} rescues, lowest {:.1} under the navmesh; capsule {}\n    {}",
            a.reference,
            a.activity(),
            a.package().map(|p| p.procedure.name().to_owned()),
            a.feet(),
            a.editor_feet,
            s.walked,
            s.paths,
            s.path_failures,
            s.rescues,
            -s.lowest_below_nav.min(0.0),
            a.has_capsule(),
            packages.join(" | "),
        );
    }
}

fn check(driver: &AiDriver, r: &Report) {
    let actors = driver.ai.actors();
    let running = actors.iter().filter(|a| a.package().is_some()).count();
    assert!(
        running * 10 >= actors.len() * 7,
        "{running} of {} run a package",
        actors.len()
    );
    for a in actors {
        assert!(
            a.stats.lowest_below_nav > -RESCUE_DEPTH,
            "{:?} fell {} under the navmesh",
            a.reference,
            a.stats.lowest_below_nav
        );
        assert_eq!(a.stats.rescues, 0, "{:?}", a.reference);
    }
    let mut t = r.cpu_ticks.clone();
    t.sort_unstable();
    let p99 = t[(t.len() - 1) * 99 / 100];
    eprintln!(
        "AI tick p99 {p99:?} of CPU; path work in one tick at most {}",
        r.max_path_nodes
    );
    assert!(p99 < Duration::from_millis(8), "AI tick p99 {p99:?}");
    // Pathfinding in one tick: its work, not its time (printed above), is
    // what the config bounds.
    let limit = AiConfig::default().path_nodes_per_tick;
    assert!(
        r.max_path_nodes <= limit,
        "path work in one tick {} over {limit}",
        r.max_path_nodes
    );
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn bannered_mare_npcs_follow_their_packages() {
    let Some(data) = data_dir() else { return };
    let setup =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("load");
    let world = Arc::clone(&setup.world);
    let cell = setup.interior.cell;
    let scene = world.interior_cell(cell).expect("cell");
    let t = Instant::now();
    let mut c = CellAi::read(&world, cell, &scene.actors, setup.physics.player());
    // No runtime: the placed dead do not run.
    c.actors.retain(|a| !a.starts_dead);
    sky_game::live::AiAssets::from_vfs(Arc::clone(&setup.vfs)).fill(&world, &scene, &mut c);
    let seats: usize = c.furniture.iter().map(|f| f.markers.len()).sum();
    eprintln!("{} furniture, {seats} markers", c.furniture.len());
    assert!(
        c.furniture.len() >= 10 && seats >= 20,
        "the Mare's chairs and beds"
    );
    eprintln!(
        "read {} navmeshes ({} triangles) and {} actors' packages in {:.2?}",
        c.navmeshes.len(),
        c.navmeshes.iter().map(|m| m.triangles.len()).sum::<usize>(),
        c.actors.len(),
        t.elapsed()
    );
    assert!(!c.navmeshes.is_empty());
    let bases: BTreeMap<_, _> = scene.actors.iter().map(|a| (a.reference, a.base)).collect();
    let mut driver = AiDriver::new(AiConfig::default());
    driver.add_cell(c);

    let mut collision = CollisionWorld::with_layers(
        vfs_source(Arc::clone(&setup.vfs)),
        THREADS,
        collision_layers(&world).unwrap_or_default(),
    );
    PhysicsSink {
        scene: &mut RecordingScene::default(),
        world: Some(&mut collision),
    }
    .add_instances(setup.instances.clone());
    assert!(
        collision.settle(Duration::from_secs(60)),
        "collision never settled"
    );
    let mut runtime = start_runtime(&world, &setup.vfs);
    let player = setup.spawn.position;
    // 08:00 to midnight at time scale 240 (a game hour is 15 real seconds).
    let r = simulate(
        &world,
        &mut driver,
        Some(&mut runtime),
        Some(&mut collision),
        player,
        8.0,
        16.0,
        240.0,
    );
    print_report("Bannered Mare", &world, &driver, &r, &bases);
    // Nobody here is anyone's enemy (#100).
    assert_eq!(driver.combat.fighting(), 0);
    check(&driver, &r);
    let hulda = driver
        .ai
        .actors()
        .iter()
        .find(|a| {
            bases
                .get(&a.reference)
                .is_some_and(|b| edid(&world, *b) == "Hulda")
        })
        .expect("Hulda");
    assert_eq!(
        hulda.package().map(|p| p.edid.as_str()),
        Some("WhiterunInnkeeperPackage")
    );
    // A capsule exactly when she holds no furniture pose (the body leaves
    // the collision world while seated).
    assert_ne!(hulda.has_capsule(), hulda.pose().is_some());
    // Issue #78: people sit at the Mare's chairs and benches by day.
    let sat = r.users.get("Sit").map_or(0, |u| u.len());
    assert!(sat >= 2, "{sat} actors sat");
}

/// The furniture the interiors of Whiterun offer and the NPCs that go to
/// it (#147): the markers whose entry point lies on the navmesh when
/// entered from the first side the model allows (as before) and from the
/// nearest walkable side, and the actors with a sleep, sit, eat or idle
/// marker package that held a furniture pose in a day, simulated both
/// ways.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn whiterun_interiors_reach_their_furniture_from_a_side_they_can_walk_to() {
    let Some(data) = data_dir() else { return };
    let setup =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("load");
    let world = Arc::clone(&setup.world);
    let capsule = PhysicsData::read(&world).player();
    let assets = sky_game::live::AiAssets::from_vfs(Arc::clone(&setup.vfs));
    let mut runtime = start_runtime(&world, &setup.vfs);
    let mut names: Vec<&str> = world
        .interior_edids()
        .filter(|n| n.starts_with("Whiterun") && !n.contains("Test"))
        .filter(|n| {
            std::env::var("ONLY_CELL")
                .ok()
                .is_none_or(|c| n.contains(&c))
        })
        .collect();
    names.sort_unstable();
    // (markers, default entry walkable, some side walkable)
    let (mut markers, mut first_ok, mut any_ok) = (0, 0, 0);
    // (actors with a furniture package, those that held a pose) before/after.
    let mut actors = [(0, 0), (0, 0)];
    let mut multi = 0;
    for name in names {
        let Some(id) = world.interior_id(name) else {
            continue;
        };
        let Ok(scene) = world.interior_cell(id) else {
            continue;
        };
        let read = || {
            let mut c = CellAi::read(&world, id, &scene.actors, capsule);
            c.actors.retain(|a| !a.starts_dead);
            assets.fill(&world, &scene, &mut c);
            c
        };
        let probe = read();
        if probe.navmeshes.is_empty() || probe.furniture.is_empty() {
            continue;
        }
        let mut nav = sky_ai::navmesh::NavWorld::new();
        for m in &probe.navmeshes {
            nav.add(Arc::clone(m));
        }
        let walkable = |e: Vec3| {
            nav.locate(e + Vec3::Z * 64.0).is_some_and(|(_, q)| {
                q.truncate().distance(e.truncate()) < 48.0 && (q.z - e.z).abs() <= 48.0
            })
        };
        let (mut m_all, mut m_first, mut m_any) = (0, 0, 0);
        for f in &probe.furniture {
            for m in f.markers.iter().filter(|m| m.kind != MarkerUse::Stand) {
                m_all += 1;
                m_first += usize::from(walkable(m.entry));
                m_any += usize::from(m.entries().any(|s| walkable(m.entry_for(s))));
                multi += usize::from(m.sides.count_ones() > 1);
            }
        }
        markers += m_all;
        first_ok += m_first;
        any_ok += m_any;
        let mut line =
            format!("{name}: {m_all} markers, {m_first} -> {m_any} with a walkable entry");
        if probe.actors.is_empty() {
            eprintln!("{line}");
            continue;
        }
        let mut driver_last = None;
        let mut last_report = None;
        // Those in a fight go where it takes them, whatever the sides
        // (Athis and Njada in Jorrvaskr): they count in neither half.
        let mut fought = std::collections::BTreeSet::new();
        let mut halves = Vec::new();
        for (k, first_side_only) in [(0, true), (1, false)] {
            let mut c = read();
            if first_side_only {
                for f in &mut c.furniture {
                    for m in &mut f.markers {
                        m.sides = m.side.bit();
                    }
                }
            }
            let at = c
                .actors
                .iter()
                .map(|a| a.spec.feet)
                .fold(Vec3::ZERO, |s, f| s + f)
                / c.actors.len() as f32;
            let mut driver = AiDriver::new(AiConfig::default());
            driver.add_cell(c);
            let r = simulate(
                &world,
                &mut driver,
                Some(&mut runtime),
                None,
                at,
                // A whole day from midnight: a sleeper starts where it
                // is placed and may have a floor to climb to its bed.
                0.0,
                24.0,
                240.0,
            );
            for b in driver.combat.take_blows() {
                fought.extend([b.attacker, b.target]);
            }
            halves.push((k, r.wanted.clone(), r.reached.clone()));
            line += &format!(
                "; {} actors, {}/{} reached furniture {}",
                driver.ai.actors().len(),
                r.wanted.intersection(&r.reached).count(),
                r.wanted.len(),
                if first_side_only { "before" } else { "after" }
            );
            driver_last = Some(driver);
            last_report = Some(r);
        }
        for (k, wanted, reached) in halves {
            actors[k].0 += wanted.difference(&fought).count();
            actors[k].1 += wanted
                .intersection(&reached)
                .filter(|a| !fought.contains(a))
                .count();
        }
        if !fought.is_empty() {
            line += &format!("; not counted, they fought: {fought:?}");
        }
        eprintln!("{line}");
        for a in driver_last.iter().flat_map(|d| d.ai.actors()) {
            if last_report.as_ref().is_some_and(|r| {
                r.wanted.contains(&a.reference) && !r.reached.contains(&a.reference)
            }) {
                let r = last_report.as_ref().expect("report");
                let base = scene
                    .actors
                    .iter()
                    .find(|x| x.reference == a.reference)
                    .map_or_else(String::new, |x| edid(&world, x.base));
                eprintln!(
                    "    never reached: {base} {:?} {:?} {:?} at {:.0?} (from {:.0?}); {} paths, {} failed; {}",
                    a.reference,
                    a.activity(),
                    a.procedure_kind(),
                    a.feet(),
                    a.editor_feet,
                    a.stats.paths,
                    a.stats.path_failures,
                    r.history
                        .get(&a.reference)
                        .map(|h| h
                            .iter()
                            .map(|(t, p)| format!("{t:05.2}h {p}"))
                            .collect::<Vec<_>>()
                            .join(" | "))
                        .unwrap_or_default()
                );
                for p in a.packages.iter().filter(|p| {
                    matches!(
                        p.procedure,
                        sky_ai::ProcedureKind::Sleep
                            | sky_ai::ProcedureKind::Sit
                            | sky_ai::ProcedureKind::Eat
                            | sky_ai::ProcedureKind::UseIdleMarker
                    )
                }) {
                    eprintln!(
                        "      package {:?} {:?} location {:?} target {:?} allow {:?}",
                        p.edid, p.procedure, p.location, p.target, p.allow
                    );
                }
                let d = driver_last.as_ref().expect("driver");
                let near =
                    d.ai.furniture
                        .free(a.reference, a.feet(), 600.0, a.feet(), None, |_, _| true);
                for (dist, seat) in near.iter().take(6) {
                    let m = d.ai.furniture.marker(*seat).expect("marker");
                    eprintln!(
                        "      {dist:.0} {:?} {:?} at {:.0?} sides {:#b} entry {:.0?}",
                        seat.furniture, m.kind, m.at, m.sides, m.entry
                    );
                }
            }
        }
    }
    eprintln!(
        "Whiterun interiors: {markers} markers; entry walkable from the default side {first_ok}, \
         from the best side {any_ok} ({multi} markers allow more than one side)"
    );
    eprintln!(
        "actors reaching their furniture: before {}/{}, after {}/{}",
        actors[0].1, actors[0].0, actors[1].1, actors[1].0
    );
    assert!(markers >= 50, "{markers} markers");
    assert!(any_ok >= first_ok, "a side that is not walkable was chosen");
    assert!(
        actors[1].1 >= actors[0].1,
        "fewer actors reach their furniture"
    );
}

/// The Bannered Mare's door out to Whiterun: where it lets out.
fn mare_door_outside(world: &World<'_>, setup: &sky_game::setup::CellSetup) -> Vec3 {
    let ws = world.worldspace_id("WhiterunWorld").expect("WhiterunWorld");
    let link = setup
        .refs
        .iter()
        .filter_map(|r| r.teleport)
        .find(|l| {
            matches!(
                doors::destination(world, l.door, l.position),
                Some(Destination::Exterior { world, .. }) if world == ws
            )
        })
        .expect("a door to Whiterun");
    Vec3::from(link.position)
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn whiterun_npcs_follow_their_packages() {
    let Some(data) = data_dir() else { return };
    let setup =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("load");
    let world = Arc::clone(&setup.world);
    let ws = world.worldspace_id("WhiterunWorld").expect("WhiterunWorld");
    let at = mare_door_outside(&world, &setup);
    let (gx, gy) = sky_world::grid_of(at.x, at.y);
    let capsule = PhysicsData::read(&world).player();
    let mut runtime = start_runtime(&world, &setup.vfs);
    let mut driver = AiDriver::new(AiConfig::default());
    let mut bases = BTreeMap::new();
    let t = Instant::now();
    let (mut cells, mut tris, mut disabled) = (0, 0, 0);
    for y in gy - 3..=gy + 3 {
        for x in gx - 3..=gx + 3 {
            let (Some(id), Ok(Some(ext))) = (world.exterior_id(ws, x, y), world.exterior(ws, x, y))
            else {
                continue;
            };
            bases.extend(ext.scene.actors.iter().map(|a| (a.reference, a.base)));
            let mut c = CellAi::read(&world, id, &ext.scene.actors, capsule);
            // No runtime: the placed dead do not run.
            c.actors.retain(|a| !a.starts_dead);
            let before = c.actors.len();
            c.retain(|r| !runtime.is_disabled(r));
            disabled += before - c.actors.len();
            tris += c.navmeshes.iter().map(|m| m.triangles.len()).sum::<usize>();
            cells += 1;
            driver.add_cell(c);
        }
    }
    eprintln!(
        "{cells} cells around {:?} (door at {at:.0?}): {} navmeshes ({tris} triangles), \
         {} enabled actors ({disabled} disabled left out), read in {:.2?}",
        (gx, gy),
        driver.nav.len(),
        driver.ai.actors().len(),
        t.elapsed()
    );
    {
        // Every NAVM of the worldspace in range is loaded (checked against
        // a scan of all NAVMs, by the grid cell their NVNM names).
        let (mut n, mut tr, mut loaded) = (0, 0, 0);
        for id in world.ids_with_signature(*b"NAVM") {
            let g = world.with_record(id, |info, body| {
                let v = <sky_records::Navm as sky_records::RecordView>::decode(body, false).ok()?;
                let g = v.geometry?;
                let w = world
                    .load_order()
                    .resolve(info.plugin, g.cell.worldspace.raw())
                    .ok()?;
                Some((w, g.cell.grid, g.triangle_count()))
            });
            if let Some(Ok(Some((w, Some((x, y)), t)))) = g
                && w == ws
                && (gx - 3..=gx + 3).contains(&i32::from(x))
                && (gy - 3..=gy + 3).contains(&i32::from(y))
            {
                n += 1;
                tr += t;
                loaded += usize::from(driver.nav.contains(id));
            }
        }
        eprintln!("{n} NAVMs of the worldspace in range ({tr} triangles), {loaded} loaded");
        assert_eq!(loaded, n);
    }
    assert!(driver.ai.actors().len() >= 10);
    // 06:00 to 18:00 at time scale 240, navmesh only.
    let r = simulate(
        &world,
        &mut driver,
        Some(&mut runtime),
        None,
        at,
        6.0,
        12.0,
        240.0,
    );
    print_report("Whiterun", &world, &driver, &r, &bases);
    check(&driver, &r);
    // Most townsfolk start in their houses and need doors (not done yet),
    // and several guards stand where there is no navmesh (they stay put);
    // the rest walk their packages.
    let placed_on_nav = |a: &sky_ai::AiActor| {
        driver
            .nav
            .locate(a.editor_feet + Vec3::Z * 32.0)
            .is_some_and(|(_, p)| {
                p.truncate().distance(a.editor_feet.truncate()) < 1.0
                    && (p.z - a.editor_feet.z).abs() <= STAND_TOLERANCE
            })
    };
    // Over a navmesh in plan view, at any height (a lookup from well
    // above finds the floor under it).
    let over_nav = |a: &sky_ai::AiActor| {
        driver
            .nav
            .locate(a.editor_feet + Vec3::Z * 2000.0)
            .is_some_and(|(_, p)| p.truncate().distance(a.editor_feet.truncate()) < 1.0)
    };
    let (on, off): (Vec<_>, Vec<_>) = driver.ai.actors().iter().partition(|a| placed_on_nav(a));
    eprintln!(
        "{} of {} actors placed on the navmesh",
        on.len(),
        driver.ai.actors().len()
    );
    let over = driver.ai.actors().iter().filter(|a| over_nav(a)).count();
    eprintln!("{over} over a navmesh in plan view");
    assert!(on.len() >= ON_NAV, "{} on the navmesh", on.len());
    assert!(over >= OVER_NAV, "{over} over a navmesh");
    // Those placed away from the navmesh stay where the editor put them,
    // never dropping to a navmesh below.
    for a in &off {
        assert!(
            a.feet().distance(a.editor_feet) < 1.0,
            "{:?} moved from {:?} to {:?}",
            a.reference,
            a.editor_feet,
            a.feet()
        );
    }
    let walkers = driver
        .ai
        .actors()
        .iter()
        .filter(|a| a.stats.walked > 500.0)
        .count();
    assert!(walkers >= 1, "{walkers} actors walked");
}

/// `MQ101` gives the two cart horses their packages through its aliases:
/// at stage 15 each takes the first stretch of its patrol. The horses are
/// placed initially disabled, which the live AI does not follow yet
/// (issue #288), so they are run here as the script leaves them.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_cart_horses_choose_their_patrol_at_stage_15() {
    /// `MQ101`'s aliases of the two cart horses.
    const HORSES: [u32; 2] = [93, 94];
    let Some(data) = data_dir() else { return };
    let setup =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("load");
    let world = Arc::clone(&setup.world);
    let mut runtime = start_runtime(&world, &setup.vfs);
    let mq101 = world
        .ids_with_signature(*b"QUST")
        .into_iter()
        .find(|&q| edid(&world, q) == "MQ101")
        .expect("MQ101");
    assert!(runtime.start_quest(mq101));
    assert!(runtime.set_stage(mq101, 15));
    let horses = HORSES.map(|a| runtime.alias_ref(mq101, a).expect("a horse"));
    let tamriel = world.worldspace_id("Tamriel").expect("Tamriel");
    let capsule = PhysicsData::read(&world).player();
    let mut driver = AiDriver::new(AiConfig::default());
    let mut at = Vec3::ZERO;
    for y in -25..=-22 {
        for x in 3..=6 {
            let Ok(Some(mut ext)) = world.exterior(tamriel, x, y) else {
                continue;
            };
            let id = world.exterior_id(tamriel, x, y).expect("cell");
            ext.scene.actors.retain(|a| horses.contains(&a.reference));
            for a in &mut ext.scene.actors {
                a.flags.initially_disabled = false;
                at = Vec3::from(a.transform.position);
            }
            driver.add_cell(CellAi::read(&world, id, &ext.scene.actors, capsule));
        }
    }
    for (i, &horse) in horses.iter().enumerate() {
        let given = runtime
            .alias_packages(horse)
            .into_iter()
            .filter_map(|g| Some((g.quest, sky_game::ai::load_package(&world, g.package)?)))
            .collect();
        assert!(driver.ai.actor(horse).is_some(), "horse {} not read", i + 1);
        driver.set_alias_packages(horse, given);
    }
    let start = horses.map(|h| driver.ai.actor(h).expect("horse").feet());
    simulate(
        &world,
        &mut driver,
        Some(&mut runtime),
        None,
        at,
        9.0,
        0.5,
        60.0,
    );
    for (i, &horse) in horses.iter().enumerate() {
        let a = driver.ai.actor(horse).expect("horse");
        let package = a.package().map(|p| p.edid.clone());
        eprintln!(
            "horse {}: {package:?}, {:.0} units from {:.0?}",
            i + 1,
            a.feet().distance(start[i]),
            start[i]
        );
        assert_eq!(package, Some(format!("MQ101CartHorse{}Patrol1", i + 1)));
    }
}

/// The `XESP` parent of a placed reference.
fn enable_parent(world: &World<'_>, id: GlobalFormId) -> Option<GlobalFormId> {
    use sky_records::RecordView;
    world
        .with_record(id, |info, body| {
            let p = match &info.signature.0 {
                b"REFR" => sky_records::Refr::decode(body, false).ok()?.0,
                b"ACHR" => sky_records::Achr::decode(body, false).ok()?.0,
                _ => return None,
            };
            let e = p.enable_parent?;
            world.load_order().resolve(info.plugin, e.parent.raw()).ok()
        })
        .and_then(Result::ok)
        .flatten()
}

/// Issue #81: the 43 actors behind Dragonsreach in WhiterunWorld (6,0)
/// are Whiterun's two civil war garrisons, staged off the walkable city
/// (their packages send them to posts at the gate, in the market and
/// inside Dragonsreach). At a new game Whiterun is held by the Empire:
/// the Imperial garrison's enable markers start enabled and the
/// Stormcloak one's start disabled (0x800), and the runtime follows them.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn whiterun_garrison_follows_the_civil_war_enable_markers() {
    let Some(data) = data_dir() else { return };
    let setup =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("load");
    let world = Arc::clone(&setup.world);
    let ws = world.worldspace_id("WhiterunWorld").expect("WhiterunWorld");
    let ext = world.exterior(ws, 6, 0).expect("read").expect("cell (6,0)");
    let runtime = start_runtime(&world, &setup.vfs);
    let mut by_marker: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut others = Vec::new();
    for a in &ext.scene.actors {
        let Some(parent) = enable_parent(&world, a.reference) else {
            others.push((edid(&world, a.reference), edid(&world, a.base)));
            continue;
        };
        let e = by_marker.entry(edid(&world, parent)).or_default();
        if runtime.is_disabled(a.reference) {
            e.1 += 1;
        } else {
            e.0 += 1;
        }
        // Never deeper: each marker is the root of its chain.
        assert_eq!(enable_parent(&world, parent), None);
    }
    eprintln!("(enabled, disabled) by enable parent: {by_marker:?}; no parent: {others:?}");
    let count = |m: &str| by_marker.get(m).copied().unwrap_or_default();
    assert_eq!(ext.scene.actors.len(), 43);
    assert_eq!(count("CWGarrisonEnableMarkerImperialWhiterun"), (23, 0));
    assert_eq!(
        count("CWGarrisonEnableMarkerImperialWhiterunExterior"),
        (6, 0)
    );
    assert_eq!(count("CWGarrisonEnableMarkerSonsWhiterun"), (0, 8));
    assert_eq!(count("CWGarrisonEnableMarkerSonsWhiterunExterior"), (0, 4));
    // The Imperial field commander (persistent, no parent) and a
    // skeleton corpse: (reference, base) editor ids.
    others.sort();
    let names: Vec<(&str, &str)> = others
        .iter()
        .map(|(r, b)| (r.as_str(), b.as_str()))
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert_eq!(names[0].0, "CWFieldCOImperialWhiterunCapital", "{names:?}");
    assert_eq!(names[1].1, "TreasCorpseSkeletonRigid", "{names:?}");
}

const SIZE: (u32, u32) = (1280, 720);

fn out_dir() -> PathBuf {
    let d = std::env::var_os("SKY_RENDER_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("sky-render-out"));
    std::fs::create_dir_all(&d).expect("create output dir");
    d
}

fn save_png(path: &Path, px: &[u8]) {
    let file = std::fs::File::create(path).expect("png file");
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), SIZE.0, SIZE.1);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().expect("png header");
    w.write_image_data(px).expect("png data");
}

/// Whether the heaviest pose of the actor's graph is a forward walk (its
/// weight summed over the samples of that animation at that time: one clip
/// under several bone weights comes as several samples).
fn walking(
    driver: &AiDriver,
    vfs: &Vfs,
    seen: &mut HashMap<String, bool>,
    r: GlobalFormId,
) -> bool {
    let Some(a) = driver.animator(r) else {
        return false;
    };
    // The body build's clips are additive: deltas over the pose that take
    // no share of it.
    let normal: Vec<_> = a
        .clips()
        .iter()
        .filter(|c| {
            let Some(path) = a.project().animation_path(c.animation) else {
                return false;
            };
            !*seen.entry(path).or_insert_with_key(|p| {
                let file = vfs.read(p).ok();
                file.and_then(|b| AnimationContainer::parse(&b).ok())
                    .is_some_and(|c| c.bindings.first().is_some_and(|b| b.blend_hint != 0))
            })
        })
        .collect();
    let Some(c) = normal.first() else {
        return false;
    };
    let weight: f32 = normal
        .iter()
        .filter(|o| o.animation == c.animation && (o.time - c.time).abs() < 1e-4)
        .map(|o| o.weight)
        .sum::<f32>()
        / normal.iter().map(|o| o.weight).sum::<f32>();
    weight > 0.6
        && a.project()
            .animation_path(c.animation)
            .is_some_and(|p| p.ends_with("mt_walkforward.hkx"))
}

#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn renders_an_npc_mid_walk() {
    use sky_render::{FlyCamera, Gpu, Offscreen, Renderer, Scene, ShadingSpace};
    let Some(data) = data_dir() else { return };
    let setup =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("load");
    let world = Arc::clone(&setup.world);
    let cell = setup.interior.cell;
    let scene_records = world.interior_cell(cell).expect("cell");
    let mut driver = AiDriver::new(AiConfig::default());
    let mut c = CellAi::read(&world, cell, &scene_records.actors, setup.physics.player());
    // No runtime: the placed dead do not run.
    c.actors.retain(|a| !a.starts_dead);
    sky_game::live::AiAssets::from_vfs(Arc::clone(&setup.vfs)).fill(&world, &scene_records, &mut c);
    driver.add_cell(c);
    let gpu = pollster::block_on(Gpu::new(wgpu::Instance::default(), None)).expect("gpu");
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
    let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1, renderer.color_format());
    let mut scene = Scene::new(setup.vfs.clone(), 4);
    scene.add_instances(setup.instances.clone());
    assert!(scene.wait_idle(&mut renderer, Duration::from_secs(120)));
    // Navmesh only, normal time scale from 10:00, until someone walks
    // steadily (no scripts: unconditional packages).
    let ready = |_: Vec3| true;
    let player = setup.spawn.position;
    let mut hour = 10.0f64;
    let tick = |driver: &mut AiDriver, hour: &mut f64| {
        *hour += f64::from(DT) * 20.0 / 3600.0;
        driver.tick(AiFrame {
            world: &world,
            runtime: None,
            collision: None,
            player,
            dt: DT,
            time: GameTime::from_days_since_start(*hour / 24.0),
            ground_ready: &ready,
            ways: None,
        });
    };
    // A man (legs not under a skirt) walking a long way, else anyone.
    let male = |r: GlobalFormId| {
        scene_records
            .actors
            .iter()
            .any(|a| a.reference == r && !a.appearance.female)
    };
    let mut walker = None;
    let mut anyone = None;
    let mut additive = HashMap::new();
    for _ in 0..60 * 600 {
        tick(&mut driver, &mut hour);
        walker = driver
            .ai
            .actors()
            .iter()
            .filter(|a| {
                a.speed() > 50.0
                    && walking(&driver, &setup.vfs, &mut additive, a.reference)
                    && a.path().is_some_and(|p| p.length(a.feet()) > 400.0)
            })
            .map(|a| a.reference)
            .fold(
                None,
                |m: Option<GlobalFormId>, r| if m.is_some_and(male) { m } else { Some(r) },
            );
        if walker.is_some_and(male) {
            break;
        }
        anyone = anyone.or(walker);
    }
    let walker = walker
        .filter(|r| male(*r))
        .or(anyone)
        .expect("nobody walked in ten minutes");
    let dir = out_dir();
    for frame in 0..4 {
        // A fifth of a second between frames.
        for _ in 0..12 {
            tick(&mut driver, &mut hour);
        }
        for (key, m, pose) in driver.motions() {
            scene.set_actor_motion(key, m, pose);
        }
        // The clips the graphs play load on first use.
        scene.update(&mut renderer, 0);
        assert!(scene.wait_idle(&mut renderer, Duration::from_secs(60)));
        scene.update(&mut renderer, 0);
        let a = driver.ai.actor(walker).expect("walker");
        let anim = driver.animator(walker).expect("walker graph");
        let clips: Vec<String> = anim
            .clips()
            .iter()
            .map(|c| {
                let path = anim
                    .project()
                    .animation_path(c.animation)
                    .unwrap_or_default();
                let name = path.rsplit('/').next().unwrap_or_default().to_owned();
                format!("{name} t {:.2} w {:.2}", c.time, c.weight)
            })
            .collect();
        // From either side, 150 units off, at chest height.
        let facing = Vec3::new(a.yaw().cos(), a.yaw().sin(), 0.0);
        for (label, side) in [
            ("l", Vec3::new(-facing.y, facing.x, 0.0)),
            ("r", Vec3::new(facing.y, -facing.x, 0.0)),
        ] {
            let camera = FlyCamera {
                position: a.feet() + side * 170.0 + Vec3::Z * 90.0,
                yaw: (-side.y).atan2(-side.x),
                pitch: -0.25,
                ..FlyCamera::default()
            };
            let plan = scene.frame_plan(camera.position);
            renderer.render(
                &target.view,
                SIZE,
                &camera,
                &setup.lighting,
                &plan,
                wgpu::Color::BLACK,
            );
            let px = target.read_rgba8(&gpu.device, &gpu.queue).expect("read");
            let path = dir.join(format!("mare-walk-{frame}{label}.png"));
            save_png(&path, &px);
            eprintln!(
                "{} {walker:?} at {:.0?} speed {:.0} clips {clips:?}: {}",
                bases_name(&world, &scene_records, walker),
                a.feet(),
                a.speed(),
                path.display()
            );
        }
    }
    assert!(scene.stats().actors_animated >= 5);
    // Cost of posing the animated actors (graph clips blended), per actor.
    let (mut us, mut posed) = (0u64, 0usize);
    for i in 0..100 {
        tick(&mut driver, &mut hour);
        for (key, m, pose) in driver.motions() {
            scene.set_actor_motion(key, m, pose);
        }
        scene.set_animation_time(f64::from(i) / 60.0);
        scene.update(&mut renderer, 0);
        us += scene.stats().pose_us;
        posed += scene.stats().actors_posed;
    }
    eprintln!(
        "posing: {:.1} us per actor ({posed} actor poses)",
        us as f64 / posed.max(1) as f64
    );
}

/// Issue #78: people at the Mare's furniture are drawn in its pose (the
/// sit loop on a chair or bench, a sleep loop in bed): one picture each
/// from in front, to look at.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn renders_npcs_on_furniture() {
    let Some((shots, animated)) = render_furniture_users("WhiterunBanneredMare") else {
        return;
    };
    assert!(
        shots.iter().any(|s| s.1 == MarkerUse::Sit),
        "nobody sat: {shots:?}"
    );
    assert!(animated >= 5);
}

/// Issue #105: a bar stool's marker stands 15 above a chair's, and its
/// user sits that much higher (checked in [`render_furniture_users`]),
/// on the stool rather than sunk into it. Frabbi takes one at the
/// Silver-Blood Inn's bar in the afternoon.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn renders_npcs_on_bar_stools() {
    let Some((shots, _)) = render_furniture_users("MarkarthSilverBloodInn") else {
        return;
    };
    assert!(
        shots.iter().any(|s| s.2.contains("woodenbarstool")),
        "nobody sat on a bar stool: {shots:?}"
    );
}

/// Runs the AI of interior `cell` from 10:00 for twelve hours and from
/// 23:00 for six, shooting each actor that holds a sit or sleep pose for
/// eight seconds (once per actor and use, and once per furniture model;
/// to `<cell>-<use><n>-<model>.png` and a level side view). Returns the
/// shots (actor, use, furniture model) and how many actors animated.
#[allow(clippy::type_complexity)]
fn render_furniture_users(cell: &str) -> Option<(Vec<(GlobalFormId, MarkerUse, String)>, usize)> {
    use sky_render::{FlyCamera, Gpu, Offscreen, Renderer, Scene, ShadingSpace};
    let data = data_dir()?;
    let cell_name = cell;
    let setup = sky_game::setup::load_cell(&data, None, None, cell).expect("load");
    let world = Arc::clone(&setup.world);
    let cell = setup.interior.cell;
    let scene_records = world.interior_cell(cell).expect("cell");
    let mut c = CellAi::read(&world, cell, &scene_records.actors, setup.physics.player());
    // No runtime: the placed dead do not run.
    c.actors.retain(|a| !a.starts_dead);
    sky_game::live::AiAssets::from_vfs(Arc::clone(&setup.vfs)).fill(&world, &scene_records, &mut c);
    let fresh = || {
        let mut d = AiDriver::new(AiConfig::default());
        d.add_cell(c.clone());
        d
    };
    assert!(c.actors.iter().any(|a| a.project.is_some()));
    let gpu = pollster::block_on(Gpu::new(wgpu::Instance::default(), None)).expect("gpu");
    let mut renderer = Renderer::new(&gpu, Offscreen::FORMAT, ShadingSpace::Gamma);
    let target = Offscreen::new(&gpu.device, SIZE.0, SIZE.1, renderer.color_format());
    let mut scene = Scene::new(setup.vfs.clone(), 4);
    scene.add_instances(setup.instances.clone());
    assert!(scene.wait_idle(&mut renderer, Duration::from_secs(120)));
    let ready = |_: Vec3| true;
    let player = setup.spawn.position;
    let tick = |driver: &mut AiDriver, hour: &mut f64| {
        *hour += f64::from(DT) * 240.0 / 3600.0;
        driver.tick(AiFrame {
            world: &world,
            runtime: None,
            collision: None,
            player,
            dt: DT,
            time: GameTime::from_days_since_start(*hour / 24.0),
            ground_ready: &ready,
            ways: None,
        });
    };
    let dir = out_dir();
    let mut shot = |driver: &AiDriver, who: GlobalFormId, label: &str| {
        for (key, m, pose) in driver.motions() {
            scene.set_actor_motion(key, m, pose);
        }
        // The clips the graphs play load on first use.
        scene.update(&mut renderer, 0);
        assert!(scene.wait_idle(&mut renderer, Duration::from_secs(60)));
        scene.update(&mut renderer, 0);
        let a = driver.ai.actor(who).expect("actor");
        let facing = Vec3::new(a.yaw().cos(), a.yaw().sin(), 0.0);
        let lying = a.pose().is_some_and(|p| p.0 == MarkerUse::Sleep);
        let side = Vec3::new(-facing.y, facing.x, 0.0);
        let first = if lying {
            // From above, the marker's heading pointing up the picture:
            // the head lies toward the top or the bottom.
            FlyCamera {
                position: a.feet() - facing * 30.0 + Vec3::Z * 150.0,
                yaw: a.yaw(),
                pitch: -1.35,
                ..FlyCamera::default()
            }
        } else {
            // In front and a little to the side, looking down at it.
            let off = (facing + side * 0.6).normalize();
            FlyCamera {
                position: a.feet() + off * 150.0 + Vec3::Z * 140.0,
                yaw: (-off.y).atan2(-off.x),
                pitch: -0.55,
                ..FlyCamera::default()
            }
        };
        // Level from the side, to see the body on its seat or mattress
        // (issue #105).
        let level = FlyCamera {
            position: a.feet() + side * 160.0 + Vec3::Z * 50.0,
            yaw: (-side.y).atan2(-side.x),
            pitch: 0.0,
            ..FlyCamera::default()
        };
        // Brighter than the inn at night, to see the pose.
        let mut lighting = setup.lighting.clone();
        lighting.ambient_cube = None;
        lighting.ambient = lighting.ambient.max(Vec3::splat(0.75));
        let path = dir.join(format!("{cell_name}-{label}.png"));
        for (camera, path) in [
            (first, path.clone()),
            (level, dir.join(format!("{cell_name}-{label}-side.png"))),
        ] {
            let plan = scene.frame_plan(camera.position);
            renderer.render(
                &target.view,
                SIZE,
                &camera,
                &lighting,
                &plan,
                wgpu::Color::BLACK,
            );
            let px = target.read_rgba8(&gpu.device, &gpu.queue).expect("read");
            save_png(&path, &px);
        }
        eprintln!(
            "{} {who:?} {:?} at {:.0?} states {:?}: {}",
            bases_name(&world, &scene_records, who),
            a.pose(),
            a.feet(),
            driver
                .animator(who)
                .map(|g| g.states().last().cloned())
                .unwrap_or_default(),
            path.display()
        );
    };
    // From 10:00 for twelve hours, then from 23:00 for six (all starting
    // where the editor put them): each actor that holds a sit or sleep
    // pose for eight seconds is shot once.
    let mut shots: Vec<(GlobalFormId, MarkerUse, String)> = Vec::new();
    for (from, hours) in [(10.0f64, 12), (23.0, 6)] {
        let mut driver = fresh();
        let mut hour = from;
        let mut held: BTreeMap<GlobalFormId, usize> = BTreeMap::new();
        // Ticks each actor has moved with no walk or run playing
        // (standing, sitting or lying down), and where its feet were.
        let mut gliding: BTreeMap<GlobalFormId, usize> = BTreeMap::new();
        let mut feet: BTreeMap<GlobalFormId, Vec3> = BTreeMap::new();
        for _ in 0..60 * 15 * hours {
            tick(&mut driver, &mut hour);
            for a in driver.ai.actors() {
                let moved = feet
                    .insert(a.reference, a.feet())
                    .map_or(0.0, |f| f.distance(a.feet()) / DT);
                let striding = driver.animator(a.reference).is_none_or(|g| {
                    g.clips().iter().any(|c| {
                        g.project().animation_path(c.animation).is_some_and(|p| {
                            p.rsplit('/').next().is_some_and(|name| {
                                ["walk", "run", "sprint", "jog"]
                                    .iter()
                                    .any(|w| name.contains(w))
                            })
                        })
                    })
                });
                let n = gliding.entry(a.reference).or_default();
                *n = if !striding && moved > 40.0 { *n + 1 } else { 0 };
                assert!(
                    *n < 60,
                    "{} {:?} glides at {moved:.0} units/s playing {:?}: {:?}",
                    bases_name(&world, &scene_records, a.reference),
                    a.reference,
                    driver.animator(a.reference).map(|g| g
                        .clips()
                        .iter()
                        .filter_map(|c| g.project().animation_path(c.animation))
                        .collect::<Vec<_>>()),
                    driver.animator(a.reference).map(|g| g.states())
                );
            }
            let posed: Vec<(GlobalFormId, MarkerUse, GlobalFormId)> = driver
                .ai
                .actors()
                .iter()
                .filter_map(|a| Some((a.reference, a.pose()?.0, a.using()?.furniture)))
                .filter(|(_, k, _)| matches!(k, MarkerUse::Sit | MarkerUse::Sleep))
                .collect();
            held.retain(|r, _| posed.iter().any(|p| p.0 == *r));
            for (r, kind, furniture) in posed {
                let n = held.entry(r).or_default();
                *n += 1;
                let Some(f) = scene_records
                    .instances
                    .iter()
                    .find(|i| i.reference == furniture)
                else {
                    continue;
                };
                let model = f.model.to_ascii_lowercase();
                // Long enough for the enter clips to play out; once per
                // actor and use, and once per furniture model.
                if *n == 60 * 8
                    && (!shots.iter().any(|s| s.0 == r && s.1 == kind)
                        || !shots.iter().any(|s| s.2 == model))
                {
                    let stem = model.rsplit(['\\', '/']).next().unwrap_or(&model);
                    let stem = stem.trim_end_matches(".nif");
                    let label = format!("{kind:?}{}-{stem}", shots.len()).to_lowercase();
                    shot(&driver, r, &label);
                    // Issue #105: the root rises by what the marker stands
                    // above the standard seat (a bar stool's 49.4 against a
                    // chair's 34), so the body sits on the stool.
                    let rise =
                        driver.ai.actor(r).expect("actor").feet().z - f.transform.position[2];
                    eprintln!("  {stem}: root {rise:.1} above the reference");
                    if model.contains("woodenbarstool") {
                        let want = 49.39 * f.transform.scale - 34.0;
                        assert!((rise - want).abs() < 0.5, "{stem}: {rise} not {want}");
                    }
                    shots.push((r, kind, model));
                }
            }
        }
    }
    Some((shots, scene.stats().actors_animated))
}

fn bases_name(world: &World<'_>, scene: &sky_world::CellScene, r: GlobalFormId) -> String {
    scene
        .actors
        .iter()
        .find(|a| a.reference == r)
        .map_or_else(String::new, |a| edid(world, a.base))
}

/// The horse `XHOR` gives the placed actor `reference`.
fn horse_of(world: &World<'_>, reference: GlobalFormId) -> Option<GlobalFormId> {
    world
        .with_record(reference, |info, body| {
            use sky_records::RecordView as _;
            let p = sky_records::Achr::decode(body, false).ok()?.0;
            let horse = p.horse?;
            world.load_order().resolve(info.plugin, horse.raw()).ok()
        })?
        .ok()
        .flatten()
}

/// The ride from stage 15 to 41 with nothing set by hand: the lead
/// riders (`MQ101Horse`'s, placed with `XHOR`) are put on their horses
/// by their packages, the horses walk the riders' patrols, whose triggers
/// set 20 and 22, and the cart horses take the rest (issue #288).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_lead_riders_and_the_cart_horses_take_the_ride_from_stage_15_to_41() {
    const HORSES: [u32; 2] = [93, 94];
    let Some(data) = data_dir() else { return };
    let setup =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("load");
    let world = Arc::clone(&setup.world);
    let mut runtime = start_runtime(&world, &setup.vfs);
    let mq101 = world
        .ids_with_signature(*b"QUST")
        .into_iter()
        .find(|&q| edid(&world, q) == "MQ101")
        .expect("MQ101");
    assert!(runtime.start_quest(mq101));
    // Stage 0's fragment sets 10: let it, before the ride's stage.
    runtime.run_ops(10_000_000);
    assert!(runtime.set_stage(mq101, 15));
    let horses = HORSES.map(|a| runtime.alias_ref(mq101, a).expect("a horse"));
    let tamriel = world.worldspace_id("Tamriel").expect("Tamriel");
    let capsule = PhysicsData::read(&world).player();
    let mut driver = AiDriver::new(AiConfig::default());
    // The graphs and the clips, for the saddle and what the two play.
    let assets = sky_game::live::AiAssets::from_vfs(Arc::clone(&setup.vfs));
    driver.set_pelvis_heights(Some(sky_game::pelvis::PelvisHeights::from_vfs(Arc::clone(
        &setup.vfs,
    ))));
    // Who the data puts on a horse (`XHOR`), and the horses.
    // Elenwen's horse stands elsewhere.
    let riders: Vec<(GlobalFormId, GlobalFormId)> = (world.ids_with_signature(*b"ACHR"))
        .into_iter()
        .filter_map(|r| Some((r, horse_of(&world, r)?)))
        .filter(|(_, h)| [0x0006_54E1, 0x000A_9DE7].contains(&h.local_id()))
        .collect();
    assert_eq!(riders.len(), 2, "{riders:?}");
    let mut actors = Vec::new();
    // The trigger volumes alone: the horses walk on the navmesh.
    let layers = collision_layers(&world).unwrap_or_default();
    let mut volumes = CollisionWorld::with_layers(vfs_source(Arc::clone(&setup.vfs)), 2, layers);
    let mut triggers = Vec::new();
    for (x, y) in (1..=7).flat_map(|x| (-26..=-17).map(move |y| (x, y))) {
        let Ok(Some(mut ext)) = world.exterior(tamriel, x, y) else {
            continue;
        };
        for i in ext.scene.instances.iter().filter(|i| i.is_primitive()) {
            let at = sky_game::adapt::model_matrix(&i.transform);
            volumes.add_reference(i.reference.0, &i.model, at);
            runtime.reference_loaded(i.reference);
            triggers.push(i.reference);
        }
        let id = world.exterior_id(tamriel, x, y).expect("cell");
        ext.scene.actors.iter_mut().for_each(|a| {
            a.flags.initially_disabled = false;
        });
        actors.push((id, ext.scene));
    }
    let run: Vec<GlobalFormId> = (horses.iter().copied())
        .chain(riders.iter().flat_map(|&(r, h)| [r, h]))
        .collect();
    // Some are persistent references, in no cell's own list.
    let listed: Vec<GlobalFormId> = (actors.iter())
        .flat_map(|(_, s)| s.actors.iter().map(|a| a.reference))
        .collect();
    for &r in run.iter().filter(|r| !listed.contains(r)) {
        let mut a = world.placed_actor(r).expect("a placed actor");
        a.flags.initially_disabled = false;
        actors[0].1.actors.push(a);
    }
    for (id, mut scene) in actors {
        scene.actors.retain(|a| run.contains(&a.reference));
        let mut c = CellAi::read(&world, id, &scene.actors, capsule);
        assets.fill(&world, &scene, &mut c);
        driver.add_cell(c);
    }
    assert!(volumes.settle(Duration::from_secs(60)));
    volumes.step();

    const GAITS: [&str; 4] = [
        "walkforward.hkx",
        "trotforward.hkx",
        "runforward.hkx",
        "sprintforward.hkx",
    ];
    let mut done = Vec::new();
    let mut mounted = std::collections::BTreeSet::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut paired = BTreeMap::new();
    // Twenty minutes of play at most.
    for k in 0..20 * 60 * 30_usize {
        let player = driver.ai.actor(horses[0]).expect("horse").feet();
        if k % 30 == 0 {
            for &actor in &run {
                let given = runtime
                    .alias_packages(actor)
                    .into_iter()
                    .filter_map(|g| Some((g.quest, sky_game::ai::load_package(&world, g.package)?)))
                    .collect();
                driver.set_alias_packages(actor, given);
            }
            for &t in &triggers {
                volumes.set_collision_enabled(t.0, !runtime.is_disabled(t));
            }
        }
        driver.tick(AiFrame {
            world: &world,
            runtime: Some(&mut runtime),
            collision: None,
            player,
            dt: 1.0 / 30.0,
            time: GameTime::from_days_since_start(0.375 + k as f64 / 30.0 * 20.0 / 86400.0),
            ground_ready: &|_| true,
            ways: None,
        });
        sky_game::ai::sense_actors(&driver.ai, &mut volumes, |_| false);
        for e in volumes.take_trigger_events() {
            let who = Some(GlobalFormId(e.occupant));
            runtime.send_trigger(GlobalFormId(e.trigger), e.entered, who);
        }
        runtime.tick_triggers(1.0 / 30.0);
        runtime.run_ops(100_000);
        let now = runtime.quest(mq101).expect("MQ101").stages_done;
        if now != done {
            done = now;
            eprintln!("{:>6.1} s: stages {done:?}", k as f32 / 30.0);
        }
        if done.contains(&39) && done.contains(&41) {
            break;
        }
        for &(rider, horse) in &riders {
            let r = driver.ai.actor(rider).expect("rider");
            let h = driver.ai.actor(horse).expect("horse");
            if r.mount().is_none() {
                continue;
            }
            assert_eq!(r.mount(), Some(horse));
            assert!(h.is_ridden());
            assert_eq!((r.feet(), r.yaw()), (h.feet(), h.yaw()));
            // In the saddle, above its horse, both at the same gait.
            let (seat, _) = driver.saddle(horse).expect("a saddle");
            let up = seat.z - h.feet().z;
            assert!((90.0..180.0).contains(&up), "{up}");
            let gaits = |a: GlobalFormId| -> Vec<String> {
                let g = driver.animator(a).expect("a graph");
                let paths = (g.clips().iter())
                    .filter(|c| c.weight > 0.4)
                    .filter_map(|c| g.project().animation_path(c.animation));
                paths
                    .filter_map(|p| Some(p.rsplit_once('/')?.1.to_owned()))
                    .filter(|n| GAITS.contains(&n.as_str()))
                    .collect()
            };
            let (a, b) = (gaits(rider), gaits(horse));
            if let (Some(a), Some(b)) = (a.first(), b.first()) {
                *paired.entry(a == b).or_insert(0_usize) += 1;
                seen.insert(a.clone());
            }
            mounted.insert(rider);
        }
    }
    eprintln!("gaits {seen:?}, steps the pair matched or not: {paired:?}");
    assert_eq!(mounted.len(), 2, "{mounted:?}");
    assert!(seen.contains("walkforward.hkx"), "{seen:?}");
    // But for the steps of a change of gait.
    let (same, other) = (paired[&true], paired.get(&false).copied().unwrap_or(0));
    assert!(other * 10 < same, "{paired:?}");
    for stage in [20u16, 22, 30, 32, 37, 39, 40, 41] {
        assert!(done.contains(&stage), "stage {stage} missing: {done:?}");
    }
}

/// The packages a form list names.
fn list_of(world: &World<'_>, id: u32) -> Vec<GlobalFormId> {
    let id = GlobalFormId(id.into());
    let forms = world.with_record(id, |info, body| {
        let list = <sky_records::Flst as sky_records::RecordView>::decode(body, false).ok()?;
        let order = world.load_order();
        let resolve = |f: &sky_records::FormRef| order.resolve(info.plugin, f.raw()).ok();
        Some(list.forms.iter().filter_map(resolve).collect())
    });
    forms.and_then(Result::ok).flatten().expect("a form list")
}

/// The stack of the placed actor `reference`.
fn stack_of(world: &World<'_>, reference: GlobalFormId) -> Vec<GlobalFormId> {
    let base = world.placed_actor(reference).expect("placed").base;
    world.actor_packages(base, reference).expect("packages")
}

/// The AI of the exterior cells around each of `refs`, the disabled left
/// out.
fn read_around(world: &World<'_>, runtime: &mut Runtime, refs: &[GlobalFormId]) -> AiDriver {
    let capsule = PhysicsData::read(world).player();
    let mut driver = AiDriver::new(AiConfig::default());
    let tamriel = world.worldspace_id("Tamriel").expect("Tamriel");
    let mut cells = std::collections::BTreeSet::new();
    for &r in refs {
        let [x, y, _] = world.placed_actor(r).expect("placed").transform.position;
        let (gx, gy) = sky_world::grid_of(x, y);
        for y in gy - 1..=gy + 1 {
            cells.extend((gx - 1..=gx + 1).map(|x| (x, y)));
        }
    }
    for (x, y) in cells {
        let (Some(id), Ok(Some(ext))) = (
            world.exterior_id(tamriel, x, y),
            world.exterior(tamriel, x, y),
        ) else {
            continue;
        };
        let mut c = CellAi::read(world, id, &ext.scene.actors, capsule);
        c.actors.retain(|a| !a.starts_dead);
        c.retain(|r| !runtime.is_disabled(r));
        driver.add_cell(c);
    }
    driver
}

/// Actors without a package of their own run their default lists: a wolf,
/// a deer, a giant and a bandit get theirs over the default object's, and
/// a living deer and the giant leave their spot within a minute, taking no
/// furniture or marker.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn actors_without_packages_run_their_default_lists() {
    const WOLF: GlobalFormId = GlobalFormId(0x0002_3C67);
    const DEER: GlobalFormId = GlobalFormId(0x0001_6429);
    const GIANT: GlobalFormId = GlobalFormId(0x0003_3F9F);
    /// A living deer; `DEER` is placed dead.
    const GRAZER: GlobalFormId = GlobalFormId(0x0009_E18C);
    const BANDIT: GlobalFormId = GlobalFormId(0x000E_5F7B);
    let Some(data) = data_dir() else { return };
    let setup =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("load");
    let world = Arc::clone(&setup.world);
    let master = list_of(&world, 0x0002_1E81);
    assert_eq!(
        world.default_object(*b"PLST"),
        Some(GlobalFormId(0x0002_1E81))
    );
    for (actor, list) in [
        (WOLF, 0x0009_5F47),
        (DEER, 0x0010_D483),
        (GIANT, 0x0002_1E81),
        (BANDIT, 0x0002_1E81),
    ] {
        let mut expected = list_of(&world, list);
        let under: Vec<_> = master.iter().filter(|p| !expected.contains(p)).collect();
        expected.extend(under.into_iter().copied().collect::<Vec<_>>());
        assert_eq!(stack_of(&world, actor), expected, "{actor:?}");
    }
    // One made at play (a summoned creature) gets no list.
    let wolf = world.placed_actor(WOLF).expect("placed").base;
    let made = world.actor_packages(wolf, GlobalFormId(0xFF00_0001));
    assert_eq!(made.expect("packages"), []);
    let mut runtime = start_runtime(&world, &setup.vfs);
    for actors in [[GRAZER], [GIANT]] {
        let mut driver = read_around(&world, &mut runtime, &actors);
        let at = driver.ai.actor(actors[0]).expect("read").feet();
        // A minute of play, the player well away.
        let r = simulate(
            &world,
            &mut driver,
            Some(&mut runtime),
            None,
            at + Vec3::new(3000.0, 0.0, 0.0),
            12.0,
            20.0 / 60.0,
            20.0,
        );
        for id in actors {
            let a = driver.ai.actor(id).expect("read");
            let package = a.package().map(|p| p.edid.clone());
            let walked = a.stats.walked;
            eprintln!("{id:?}: {package:?}, walked {walked:.0}");
            assert!(package.is_some(), "{id:?}");
            assert!(walked > 100.0, "{id:?} walked {walked}");
            assert!(
                !r.users.values().any(|u| u.contains(&id)),
                "{id:?} took one"
            );
        }
    }
}

/// Ambushers wait: one with its own packages runs its sleep package, one
/// without any is given no default list.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn ambushers_stay_where_they_were_put() {
    /// A draugr of Dead Men's Respite without a package of its own.
    const BARE: GlobalFormId = GlobalFormId(0x0006_283F);
    let Some(data) = data_dir() else { return };
    let setup = sky_game::setup::load_cell(&data, None, None, "DeadMensRespite01").expect("load");
    let world = Arc::clone(&setup.world);
    assert!(stack_of(&world, BARE).is_empty());
    let mut runtime = start_runtime(&world, &setup.vfs);
    let capsule = PhysicsData::read(&world).player();
    let cell = world.reference_cell(BARE).expect("cell");
    let scene = world.interior_cell(cell).expect("the cell");
    let mut c = CellAi::read(&world, cell, &scene.actors, capsule);
    c.actors.retain(|a| !a.starts_dead);
    c.retain(|r| !runtime.is_disabled(r));
    let mut driver = AiDriver::new(AiConfig::default());
    driver.add_cell(c);
    let at = driver.ai.actor(BARE).expect("read").feet();
    simulate(
        &world,
        &mut driver,
        Some(&mut runtime),
        None,
        at + Vec3::new(3000.0, 0.0, 0.0),
        12.0,
        20.0 / 60.0,
        20.0,
    );
    let mut sleepers = 0;
    for a in driver.ai.actors() {
        let package = a.package().map(|p| p.edid.clone());
        eprintln!(
            "{:?}: {package:?}, walked {:.0}",
            a.reference, a.stats.walked
        );
        sleepers += usize::from(package.as_deref() == Some("ambushSleepPackage"));
        assert!(a.reference != BARE || a.stats.walked < 1.0);
    }
    assert!(sleepers > 0, "no sleeper in the cell");
}

/// The AI of the interior cell that holds `reference`, with its inner
/// doors; only the actors `keep` passes, the dead left out.
fn read_interior(
    world: &World<'_>,
    runtime: &mut Runtime,
    reference: GlobalFormId,
    keep: impl Fn(GlobalFormId) -> bool,
) -> AiDriver {
    let capsule = PhysicsData::read(world).player();
    let cell = world.reference_cell(reference).expect("cell");
    let scene = world.interior_cell(cell).expect("the cell");
    let mut c = CellAi::read(world, cell, &scene.actors, capsule);
    c.inner_doors = sky_game::door_use::inner_doors(world, &scene);
    c.actors.retain(|a| !a.starts_dead);
    c.retain(|r| !runtime.is_disabled(r) && keep(r));
    let mut driver = AiDriver::new(AiConfig::default());
    driver.add_cell(c);
    driver
}

/// A minute of play around `reference` with the player `off` units from
/// it: how far it walked.
fn walked_in_a_minute(cell: &str, reference: u32, off: f32) -> Option<f32> {
    let id = GlobalFormId(reference.into());
    let data = data_dir()?;
    let setup = sky_game::setup::load_cell(&data, None, None, cell).expect("load");
    let world = Arc::clone(&setup.world);
    let mut runtime = start_runtime(&world, &setup.vfs);
    let mut driver = read_interior(&world, &mut runtime, id, |r| r == id);
    let at = driver.ai.actor(id).expect("read").feet();
    simulate(
        &world,
        &mut driver,
        Some(&mut runtime),
        None,
        at + Vec3::new(off, 0.0, 0.0),
        12.0,
        20.0 / 60.0,
        20.0,
    );
    let walked = driver.ai.actor(id).expect("read").stats.walked;
    eprintln!("{cell} {reference:08X}, player {off} off: walked {walked:.0}");
    Some(walked)
}

/// Far from the player an actor walks without collision: one that only its
/// default list sets walking waits there instead, so no shut cage lets it
/// out.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn caged_actors_stay_in_their_cages_with_the_player_far() {
    for (cell, reference) in [
        ("CragslaneCavern01", 0x000D_824F),
        ("CragslaneCavern01", 0x000D_8250),
        ("Harmugstahl01", 0x0007_0001),
    ] {
        let Some(walked) = walked_in_a_minute(cell, reference, 9000.0) else {
            return;
        };
        assert!(walked < 1.0, "{reference:08X} walked {walked}");
    }
}

/// Ambushers whose scripts do not say so: no package of their own, linked
/// to the furniture they hide in, some woken by an activate parent.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn hidden_actors_wait_until_they_are_woken() {
    for (cell, reference) in [
        ("SightlessPit02", 0x0002_8595),
        ("SightlessPit02", 0x0002_BCE2),
        ("SightlessPit02", 0x0002_C124),
        ("Alftand02", 0x000A_A006),
        ("Forelhost03", 0x0007_E4B9),
    ] {
        for off in [3500.0, 9000.0] {
            let Some(walked) = walked_in_a_minute(cell, reference, off) else {
                return;
            };
            // Standing, it may still be set onto the navmesh under it.
            assert!(walked < 16.0, "{reference:08X} walked {walked}");
        }
    }
}

/// Races with "Can't Open Doors" (skeevers, spiders, chaurus) leave the
/// inner doors shut.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn creatures_that_cannot_open_doors_open_none() {
    const GATES: [u32; 2] = [0x0010_35D7, 0x0010_64B3];
    let Some(data) = data_dir() else { return };
    let setup = sky_game::setup::load_cell(&data, None, None, "Irkngthand02").expect("load");
    let world = Arc::clone(&setup.world);
    let mut runtime = start_runtime(&world, &setup.vfs);
    let gate = GlobalFormId(GATES[0].into());
    let cannot = |r: GlobalFormId| {
        let actor = world.placed_actor(r);
        actor.is_some_and(|a| !sky_game::door_use::race_opens_doors(&world, a.appearance.race))
    };
    let mut driver = read_interior(&world, &mut runtime, gate, cannot);
    let creatures: Vec<_> = driver.ai.actors().iter().map(|a| a.reference).collect();
    assert!(!creatures.is_empty(), "no creature");
    let at = driver.ai.actor(creatures[0]).expect("read").feet();
    // Four minutes of play, a second at a time.
    for second in 0..240 {
        simulate(
            &world,
            &mut driver,
            Some(&mut runtime),
            None,
            at + Vec3::new(1500.0, 0.0, 0.0),
            12.0 + f64::from(second) * 20.0 / 3600.0,
            20.0 / 3600.0,
            20.0,
        );
        for door in GATES {
            let id = GlobalFormId(door.into());
            assert!(
                !driver.door_opened(id),
                "{door:08X} opened after {second} s"
            );
        }
    }
}
