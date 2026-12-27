//! The inner doors of the opening, Riverwood and Whiterun with their
//! leaves following: an actor's capsule comes through every one of them,
//! from both sides, walking its navmesh path while the door swings, and the
//! player finds a way through every one once it is open.
//! Never runs in CI:
//!
//! ```text
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it moving_doors_real:: -- --ignored --nocapture
//! ```

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glam::{Mat4, Vec2, Vec3};
use sky_ai::navmesh::PathLimits;
use sky_esp::Subrecords;
use sky_game::adapt::{is_visible, model_matrix};
use sky_game::ai::{AiDriver, CellAi};
use sky_game::door_use::inner_doors;
use sky_game::physics::{PhysicsSink, collision_layers, vfs_source};
use sky_game::sink::{RecordingScene, SceneSink};
use sky_loadorder::GlobalFormId;
use sky_nif::Nif;
use sky_physics::{CollisionWorld, MoveInput, PLAYER, Player, PlayerConfig, STEP};
use sky_records::field::decode_bounds;
use sky_render::effect_model::EffectGraph;
use sky_world::World;

const CELLS: [&str; 25] = [
    "HelgenKeep01",
    "HelgenTorolfsMill",
    "HelgenTheLostMansReprieve",
    "RiverwoodSleepingGiantInn",
    "WhiterunBanneredMare",
    "WhiterunBreezehome",
    "WhiterunJorrvaskr",
    "WhiterunJorrvaskrBasement",
    "WhiterunDragonsreach",
    "WhiterunDragonsreachBasement",
    "WhiterunDragonsreachJarlsQuarters",
    "WhiterunDrunkenHuntsman",
    "WhiterunWarmaidens",
    "WhiterunBelethorsGeneralGoods",
    "WhiterunArcadiasCauldron",
    "WhiterunHouseBattleBorn",
    "WhiterunHouseGrayMane",
    "WhiterunCarlottaValentiasHouse",
    "WhiterunSeverioPelagiasHouse",
    "WhiterunUthgerdTheUnbrokensHouse",
    "WhiterunGuardHouse",
    "WhiterunHalloftheDead",
    "WhiterunHalloftheDeadCatacombs",
    "WhiterunJail02",
    "WhiterunStables",
];

/// The model axis across which the door `base` is thinner (`OBND`).
fn thinner(world: &World<'_>, base: GlobalFormId) -> Vec3 {
    let bounds = world.with_record(base, |_, body| {
        Subrecords::new(body.data())
            .filter_map(Result::ok)
            .find(|s| &s.signature.0 == b"OBND")
            .and_then(|s| decode_bounds(s.data).ok())
    });
    let b = bounds
        .and_then(Result::ok)
        .flatten()
        .expect("the door's bounds");
    if b.max[0] - b.min[0] < b.max[1] - b.min[1] {
        Vec3::X
    } else {
        Vec3::Y
    }
}

/// A door's `Open` pose `seconds` in, as the scene draws it.
fn pose(graph: &EffectGraph, seconds: f64) -> Vec<(u32, Mat4)> {
    let Some(open) = graph.sequence("Open") else {
        return Vec::new();
    };
    let rest = graph.pose(None, 0.0, Mat4::IDENTITY, Vec3::ZERO);
    let now = graph.pose(Some(open), seconds, Mat4::IDENTITY, Vec3::ZERO);
    (graph.nodes.iter().zip(now.world.iter().zip(&rest.world)))
        .map(|(n, (p, r))| (n.block, *p * r.inverse()))
        .filter(|(_, d)| !d.abs_diff_eq(Mat4::IDENTITY, 1e-4))
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
enum Door {
    /// None of its collision, as before the leaves followed.
    Gone,
    /// Swinging open as the walk goes.
    Swings,
    /// Open already.
    Open,
}

/// Walks the character `who` along `path`: whether it gets to its end.
fn walks(
    w: &mut CollisionWorld,
    who: u64,
    key: u64,
    graph: &EffectGraph,
    path: &[Vec3],
    door: Door,
) -> bool {
    match door {
        Door::Gone => w.set_collision_enabled(key, false),
        _ => {
            w.set_collision_enabled(key, true);
            let start = if door == Door::Open { 1e9 } else { 0.0 };
            w.set_node_poses(key, &pose(graph, start));
            w.set_door(key, true, true);
        }
    }
    let (from, to) = (path[0], path[path.len() - 1]);
    w.set_actor(who, from, 22.0, 128.0);
    let mut p = Player::new(PlayerConfig::default(), from + Vec3::Z * 4.0).with_capsule(who);
    let mut next = 1;
    let mut there = false;
    for k in 0..600 {
        if door == Door::Swings {
            w.set_node_poses(key, &pose(graph, f64::from(k as f32 * STEP)));
        }
        w.step();
        let corner = path[next].truncate();
        let ahead = corner - p.feet().truncate();
        if ahead.length() < 24.0 && next + 1 < path.len() {
            next += 1;
        }
        let wish = ahead.try_normalize().unwrap_or(Vec2::ZERO) * 0.5;
        let input = MoveInput {
            wish,
            facing: wish,
            ..MoveInput::default()
        };
        p.step(w, &input, STEP);
        if p.feet().truncate().distance(to.truncate()) < 32.0 {
            there = true;
            break;
        }
    }
    w.remove_actor(who);
    w.set_collision_enabled(key, true);
    w.set_node_poses(key, &[]);
    w.set_door(key, false, true);
    there
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn actors_come_through_every_inner_door_with_its_leaves_solid() {
    let Some(data) = std::env::var_os("SKYRIM_DATA").map(PathBuf::from) else {
        return;
    };
    let mut through = 0;
    let mut stopped = Vec::new();
    let mut shut_out = Vec::new();
    for name in CELLS {
        let Ok(setup) = sky_game::setup::load_cell(&data, None, None, name) else {
            println!("{name}: no such cell");
            continue;
        };
        let world = Arc::clone(&setup.world);
        let scene = world.interior_cell(setup.interior.cell).expect("cell");
        let doors = inner_doors(&world, &scene);
        if doors.is_empty() {
            continue;
        }
        let ai = CellAi::read(
            &world,
            setup.interior.cell,
            &scene.actors,
            setup.physics.player(),
        );
        let mut driver = AiDriver::new(Default::default());
        driver.add_cell(ai);
        let mut w = CollisionWorld::with_layers(
            vfs_source(Arc::clone(&setup.vfs)),
            4,
            collision_layers(&world).unwrap_or_default(),
        );
        let refs = (scene.instances.iter())
            .filter(|i| is_visible(&i.flags) && !i.is_marker() && !i.is_primitive())
            .map(|i| {
                let xf = model_matrix(&i.transform);
                let shown = sky_render::Instance::new(i.model.to_string(), xf);
                (i.reference.0, shown)
            })
            .collect();
        PhysicsSink {
            scene: &mut RecordingScene::default(),
            world: Some(&mut w),
        }
        .add_references(refs);
        assert!(w.settle(Duration::from_secs(60)));
        for d in doors {
            let i = (scene.instances.iter())
                .find(|i| i.reference == d.reference)
                .expect("the door");
            let model = i.model.to_string();
            // Cabinets and cases: nobody walks through them.
            if ["displaycase", "shackle", "autoload", "cabinet"]
                .iter()
                .any(|n| model.to_lowercase().contains(n))
            {
                continue;
            }
            let bytes = setup
                .vfs
                .read(&sky_world::normalize_model_path(&model))
                .expect("the model");
            let nif = Nif::parse(&bytes).expect("a model");
            let Some(graph) = EffectGraph::from_nif(&nif) else {
                println!("{name} {:08x} {model}: no sequences", d.reference.0);
                continue;
            };
            // Across the door, on the navmesh of both sides.
            let xf = model_matrix(&i.transform);
            // Through the doorway: along the thinner side of the door.
            let axis = thinner(&world, i.base);
            let found = [96.0, 72.0, 56.0].into_iter().find_map(|reach| {
                let n = xf.transform_vector3(axis).normalize() * reach;
                // A door's origin may be a little under the floor.
                let floor = |p: Vec3| Vec3::new(p.x, p.y, i.transform.position[2] + 24.0);
                let (a, b) = (floor(d.middle + n), floor(d.middle - n));
                let found = driver.nav.find_path(a, b, PathLimits::default()).ok()?;
                // The path's corners, from where it starts.
                let path: Vec<Vec3> = std::iter::once(a).chain(found.points).collect();
                let long: f32 = path.windows(2).map(|p| p[0].distance(p[1])).sum();
                let ends = path.last()?.truncate().distance(b.truncate()) < 48.0;
                (ends && long < reach * 2.0 + 128.0).then_some(path)
            });
            let Some(path) = found else {
                println!("{name} {:08x} {model}: no short way across", d.reference.0);
                continue;
            };
            let mut back = path.clone();
            back.reverse();
            for (way, path) in [("there", &path), ("back", &back)] {
                let key = d.reference.0;
                if !walks(&mut w, 1, key, &graph, path, Door::Gone) {
                    println!("{name} {key:08x} {model} {way}: not even with the door gone");
                    continue;
                }
                let swinging = walks(&mut w, 1, key, &graph, path, Door::Swings);
                let open = walks(&mut w, 1, key, &graph, path, Door::Open);
                // The player steers: straight across, or a little aside.
                let across = path[path.len() - 1] - path[0];
                let side = Vec3::new(-across.y, across.x, 0.0).normalize_or_zero();
                let mut steer = |door| {
                    [0.0, -10.0, 10.0, -20.0, 20.0, -30.0, 30.0, -40.0, 40.0]
                        .iter()
                        .any(|&off| {
                            let line = [path[0] + side * off, path[path.len() - 1] + side * off];
                            walks(&mut w, PLAYER, key, &graph, &line, door)
                        })
                };
                if steer(Door::Gone) && !steer(Door::Open) {
                    shut_out.push(format!("{name} {key:08x} {model} {way}"));
                }
                if swinging && open {
                    through += 1;
                } else {
                    stopped.push(format!(
                        "{name} {key:08x} {model} {way}: swinging {swinging}, open {open}"
                    ));
                }
            }
        }
    }
    println!("{through} ways through, {} stopped", stopped.len());
    for s in &stopped {
        println!("  {s}");
    }
    assert!(through > 30, "{through}");
    assert!(stopped.is_empty(), "{stopped:#?}");
    assert!(shut_out.is_empty(), "the player: {shut_out:#?}");
}
