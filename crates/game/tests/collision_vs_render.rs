//! Collision against what is drawn (issue #75: invisible walls). Casts rays
//! straight down over streamed exterior cells and checks that the first
//! collider hit is the drawn landscape at the drawn height, or a drawn mesh
//! that contains the hit point. Every hit that neither explains is listed
//! with its source reference, model and reason.
//!
//! The first test is synthetic (no game data): the landscape collision is
//! built from the same heights and the same diagonal as the drawn mesh.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game --release \
//!     --test collision_vs_render -- --ignored --nocapture
//! ```

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glam::{Mat4, Vec2, Vec3};
use sky_game::adapt;
use sky_game::exterior::{open_worldspace, terrain_input, terrain_key};
use sky_game::physics::{collision_layers, terrain_heights, vfs_source};
use sky_physics::layers::layer;
use sky_physics::{CollisionWorld, HitSurface, model_collision};
use sky_render::terrain::{
    QUAD_GRID, TerrainInput, TerrainLayer, TerrainMesh, TerrainQuadInput, TerrainTexture,
    build_terrain, quad_indices, quadrant_origin,
};
use sky_render::{Aabb, Model};

const CELL: f32 = 4096.0;
const SPACING: f32 = 128.0;
/// How far (game units) a collider may reach past the bounds of the drawn
/// shapes and still count as the same object: Havok's convex radius and
/// hulls that are looser than the mesh, animated parts and nests, tents.
const SLACK: f32 = 64.0;

fn tex() -> TerrainTexture {
    TerrainTexture {
        diffuse: "textures/landscape/dirt02.dds".into(),
        normal: None,
    }
}

fn input(origin: Vec2, heights: Vec<f32>) -> TerrainInput {
    TerrainInput {
        origin,
        heights,
        normals: None,
        colors: None,
        quadrants: std::array::from_fn(|_| TerrainQuadInput {
            base: tex(),
            layers: Vec::<TerrainLayer>::new(),
        }),
    }
}

/// Height of the *drawn* landscape of `mesh` (whose cell has its south-west
/// corner at `origin`) at world `(x, y)`: the triangle of the mesh's own
/// index buffer that contains the point.
fn drawn_height(mesh: &TerrainMesh, origin: Vec2, x: f32, y: f32) -> Option<f32> {
    let col = (((x - origin.x) / SPACING).floor() as i32).clamp(0, 31) as usize;
    let row = (((y - origin.y) / SPACING).floor() as i32).clamp(0, 31) as usize;
    let q = (row / 16) * 2 + col / 16;
    let (r0, c0) = quadrant_origin(q);
    let (qr, qc) = (row - r0, col - c0);
    let quad = mesh.quads.get(q)?;
    let idx = quad_indices();
    let base = (qr * (QUAD_GRID - 1) + qc) * 6;
    for tri in idx.get(base..base + 6)?.chunks(3) {
        let p: Vec<Vec3> = tri
            .iter()
            .map(|&i| Vec3::from(quad.vertices[usize::from(i)].position))
            .collect();
        // Barycentric coordinates in the xy plane.
        let (a, b, c) = (p[0], p[1], p[2]);
        let d = (b.y - c.y) * (a.x - c.x) + (c.x - b.x) * (a.y - c.y);
        if d.abs() < 1e-6 {
            continue;
        }
        let l1 = ((b.y - c.y) * (x - c.x) + (c.x - b.x) * (y - c.y)) / d;
        let l2 = ((c.y - a.y) * (x - c.x) + (a.x - c.x) * (y - c.y)) / d;
        let l3 = 1.0 - l1 - l2;
        let eps = -1e-3;
        if l1 >= eps && l2 >= eps && l3 >= eps {
            return Some(l1 * a.z + l2 * b.z + l3 * c.z);
        }
    }
    None
}

fn world_for_tests() -> CollisionWorld {
    let source: sky_physics::ModelSource = Arc::new(|p: &str| Err(format!("{p}: not found")));
    CollisionWorld::new(source, 2, sky_physics::LayerMask::CHARACTER_DEFAULT)
}

/// A rough landscape: the collision a ray finds and the height of the drawn
/// triangle at the same point agree everywhere, on both diagonals' sides.
#[test]
fn landscape_collision_has_the_drawn_triangulation() {
    // Deterministic pseudo-random heights, rough enough that a wrong
    // diagonal would be off by tens of units on most squares.
    let mut seed = 0x2545_f491_u32;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed % 400) as f32 - 200.0
    };
    let heights: Vec<f32> = (0..33 * 33).map(|_| rnd()).collect();
    let origin = Vec2::new(2.0 * CELL, -CELL);
    let mesh = build_terrain(&input(origin, heights));
    let (o, h) = terrain_heights(&mesh).expect("heights read back from the mesh");
    assert_eq!(o, origin);
    let mut w = world_for_tests();
    w.add_terrain(1, o, h);
    assert!(w.settle(Duration::from_secs(10)));
    let mut checked = 0;
    for ix in 0..64 {
        for iy in 0..64 {
            // Off the grid lines, so both triangles of a square are hit.
            let x = origin.x + 7.0 + ix as f32 * 64.0 + (iy % 5) as f32 * 3.0;
            let y = origin.y + 11.0 + iy as f32 * 64.0 + (ix % 7) as f32 * 2.0;
            let drawn = drawn_height(&mesh, origin, x, y).expect("a drawn triangle");
            let hit = w
                .ground_hit_below(Vec3::new(x, y, 5000.0), 10000.0)
                .expect("collision");
            assert_eq!(hit.surface, HitSurface::Terrain(1));
            assert!(
                (hit.z - drawn).abs() < 0.5,
                "at ({x}, {y}): collision {} drawn {drawn}",
                hit.z
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 64 * 64);
}

// ------------------------------------------------------------ real data

struct Drawn {
    reference: sky_loadorder::GlobalFormId,
    model: String,
    xf: Mat4,
}

/// Why a collider that nothing drawn explains is there.
fn classify(model: Option<&Model>, hit: Vec3, xf: &Mat4) -> &'static str {
    match model {
        None => "model could not be loaded for drawing",
        Some(m) if m.shapes.is_empty() => "collision-only model: no drawn shapes",
        Some(m) => match m.world_bounds(xf) {
            Some(b) if contains(&b, hit, SLACK) => "inside the drawn bounds",
            _ => "outside every drawn shape's bounds",
        },
    }
}

fn contains(b: &Aabb, p: Vec3, pad: f32) -> bool {
    p.cmpge(b.min - Vec3::splat(pad)).all() && p.cmple(b.max + Vec3::splat(pad)).all()
}

fn data_dir() -> Option<PathBuf> {
    let d = std::env::var_os("SKYRIM_DATA").map(PathBuf::from);
    if d.is_none() {
        eprintln!("SKYRIM_DATA not set; skipping");
    }
    d
}

/// Loads the `radius` cells around `centre`, builds the collision of them
/// and casts rays down a grid over the middle cells.
fn scan(worldspace: &str, centre: (i32, i32), radius: i32, step: f32) -> ScanReport {
    let data = data_dir().expect("SKYRIM_DATA");
    let setup = open_worldspace(&data, None, None, worldspace, centre).expect("open worldspace");
    let world = Arc::clone(&setup.world);
    let layers = collision_layers(&world).unwrap_or_default();
    let mut cw = CollisionWorld::with_layers(vfs_source(Arc::clone(&setup.vfs)), 4, layers);

    let mut meshes: HashMap<(i32, i32), TerrainMesh> = HashMap::new();
    let mut drawn: Vec<Drawn> = Vec::new();
    for gx in centre.0 - radius..=centre.0 + radius {
        for gy in centre.1 - radius..=centre.1 + radius {
            let Ok(Some(cell)) = world.exterior(setup.worldspace, gx, gy) else {
                continue;
            };
            if let Some(input) = cell.land.as_ref().and_then(|l| terrain_input(l, (gx, gy))) {
                let mesh = build_terrain(&input);
                if let Some((o, h)) = terrain_heights(&mesh) {
                    cw.add_terrain(terrain_key((gx, gy)), o, h);
                }
                meshes.insert((gx, gy), mesh);
            }
            for i in cell
                .scene
                .instances
                .iter()
                .filter(|i| adapt::is_visible(&i.flags) && !i.is_marker())
            {
                let xf = adapt::model_matrix(&i.transform);
                cw.add_reference(drawn.len() as u64, &i.model, xf);
                drawn.push(Drawn {
                    reference: i.reference,
                    model: i.model.to_string(),
                    xf,
                });
            }
        }
    }
    assert!(
        cw.settle(Duration::from_secs(600)),
        "collision never settled"
    );
    // New bodies reach the broad phase with the next step.
    cw.step();
    // Drawn models, once each.
    let mut models: HashMap<String, Option<Model>> = HashMap::new();
    for d in &drawn {
        models.entry(d.model.clone()).or_insert_with(|| {
            let bytes = setup.vfs.read(&d.model).ok()?;
            Model::from_nif_bytes(&bytes).ok()
        });
    }

    // Models whose collision is invisible on purpose: a part on the
    // transparent or invisible-wall layer (city walls carry a barrier
    // above the battlements), or no drawn shapes at all (collision boxes).
    let mut by_design: HashMap<String, bool> = HashMap::new();
    for (name, m) in &models {
        let barrier = setup
            .vfs
            .read(name)
            .ok()
            .and_then(|b| sky_nif::Nif::parse(&b).ok())
            .is_some_and(|nif| {
                model_collision(&nif)
                    .parts
                    .iter()
                    .any(|p| matches!(p.layer, layer::TRANSPARENT | layer::INVISIBLE_WALL))
            });
        let bare = m.as_ref().is_some_and(|m| m.shapes.is_empty());
        by_design.insert(name.clone(), barrier || bare);
    }

    let mut report = ScanReport::default();
    let inner = radius - 1;
    for gx in centre.0 - inner..=centre.0 + inner {
        for gy in centre.1 - inner..=centre.1 + inner {
            let origin = Vec2::new(gx as f32, gy as f32) * CELL;
            let mut y = origin.y + step / 2.0;
            while y < origin.y + CELL {
                let mut x = origin.x + step / 2.0;
                while x < origin.x + CELL {
                    report.rays += 1;
                    cast(
                        &cw,
                        &meshes,
                        &drawn,
                        &models,
                        &by_design,
                        (gx, gy),
                        origin,
                        Vec2::new(x, y),
                        &mut report,
                    );
                    x += step;
                }
                y += step;
            }
        }
    }
    report
}

#[derive(Default)]
struct ScanReport {
    rays: usize,
    terrain_hits: usize,
    terrain_mismatch: Vec<String>,
    explained_by_mesh: usize,
    /// Hits on collision that is invisible on purpose: model to count.
    by_design: BTreeMap<String, usize>,
    /// Reason and model to (count, an example position, a reference).
    unexplained: BTreeMap<(String, String), (usize, Vec3, String)>,
}

#[allow(clippy::too_many_arguments)]
fn cast(
    cw: &CollisionWorld,
    meshes: &HashMap<(i32, i32), TerrainMesh>,
    drawn: &[Drawn],
    models: &HashMap<String, Option<Model>>,
    by_design: &HashMap<String, bool>,
    grid: (i32, i32),
    origin: Vec2,
    p: Vec2,
    report: &mut ScanReport,
) {
    let Some(hit) = cw.ground_hit_below(Vec3::new(p.x, p.y, 30000.0), 60000.0) else {
        return;
    };
    let point = Vec3::new(p.x, p.y, hit.z);
    match hit.surface {
        HitSurface::Terrain(_) => {
            report.terrain_hits += 1;
            if let Some(h) = meshes
                .get(&grid)
                .and_then(|m| drawn_height(m, origin, p.x, p.y))
                && (h - hit.z).abs() > 0.5
            {
                report.terrain_mismatch.push(format!(
                    "cell {grid:?} ({:.0}, {:.0}): collision {:.1}, drawn {h:.1}",
                    p.x, p.y, hit.z
                ));
            }
        }
        HitSurface::Instance { model, key } => {
            // The instance that was hit is one of the drawn instances of
            // that model whose collision contains the point: take the
            // nearest by bounds, or any.
            let candidates: Vec<&Drawn> = drawn.get(key as usize).into_iter().collect();
            let explained = candidates.iter().any(|d| {
                models
                    .get(&d.model)
                    .and_then(Option::as_ref)
                    .and_then(|m| m.world_bounds(&d.xf))
                    .is_some_and(|b| contains(&b, point, SLACK))
                    && models
                        .get(&d.model)
                        .and_then(Option::as_ref)
                        .is_some_and(|m| !m.shapes.is_empty())
            });
            if explained {
                report.explained_by_mesh += 1;
                return;
            }
            if by_design.get(&*model).copied().unwrap_or(false) {
                *report.by_design.entry(model.to_string()).or_default() += 1;
                return;
            }
            let near = candidates.iter().min_by(|a, b| {
                let da = a.xf.w_axis.truncate().distance(point);
                let db = b.xf.w_axis.truncate().distance(point);
                da.total_cmp(&db)
            });
            let (reason, reference) = match near {
                Some(d) => (
                    classify(models.get(&d.model).and_then(Option::as_ref), point, &d.xf),
                    format!("{:?}", d.reference),
                ),
                None => ("no drawn instance of this model", String::new()),
            };
            let e = report
                .unexplained
                .entry((reason.to_owned(), model.to_string()))
                .or_insert((0, point, reference));
            e.0 += 1;
        }
    }
}

fn print_report(name: &str, r: &ScanReport) {
    println!(
        "== {name}: {} rays; landscape hits {} ({} off the drawn height); mesh hits explained by a drawn mesh {}; hits on intentionally invisible collision {}; unexplained colliders {} kinds",
        r.rays,
        r.terrain_hits,
        r.terrain_mismatch.len(),
        r.explained_by_mesh,
        r.by_design.values().sum::<usize>(),
        r.unexplained.len()
    );
    for m in r.terrain_mismatch.iter().take(10) {
        println!("  TERRAIN {m}");
    }
    for (model, n) in &r.by_design {
        println!("  {n:>4} x {model}: invisible by design (barrier layer or collision-only)");
    }
    for ((reason, model), (n, at, reference)) in &r.unexplained {
        println!("  {n:>4} x {model}: {reason} (e.g. at {at:?}, ref {reference})");
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn tundra_around_whiterun_collides_where_it_draws() {
    if data_dir().is_none() {
        return;
    }
    let r = scan("Tamriel", (3, -3), 2, 128.0);
    print_report("Tamriel around Whiterun", &r);
    assert!(r.terrain_hits > 1000);
    assert!(r.terrain_mismatch.is_empty(), "landscape collision differs");
    assert!(r.unexplained.is_empty(), "collision with nothing drawn");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn riverwood_collides_where_it_draws() {
    if data_dir().is_none() {
        return;
    }
    let r = scan("Tamriel", (5, -11), 2, 128.0);
    print_report("Tamriel around Riverwood", &r);
    assert!(r.terrain_hits > 1000);
    assert!(r.terrain_mismatch.is_empty(), "landscape collision differs");
    assert!(r.unexplained.is_empty(), "collision with nothing drawn");
}
