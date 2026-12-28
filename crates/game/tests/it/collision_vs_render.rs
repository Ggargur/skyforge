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
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it collision_vs_render:: -- --ignored --nocapture
//! ```

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use glam::{Mat4, Vec2, Vec3};
use sky_game::adapt;
use sky_game::exterior::{open_worldspace, terrain_input, terrain_key};
use sky_game::physics::{collision_layers, terrain_heights, terrain_hidden, vfs_source};
use sky_physics::layers::layer;
use sky_physics::{CollisionWorld, HAVOK_SCALE, HitSurface, Piece, model_collision};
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
            hidden: false,
        }),
    }
}

/// Height of the *drawn* landscape of `mesh` (whose cell has its south-west
/// corner at `origin`) at world `(x, y)`: the triangle of the mesh's own
/// index buffer that contains the point. `None` where the cell hides the
/// quadrant (it is not drawn).
fn drawn_height(mesh: &TerrainMesh, origin: Vec2, x: f32, y: f32) -> Option<f32> {
    land_height(mesh, origin, x, y)
        .filter(|&(_, hidden)| !hidden)
        .map(|(z, _)| z)
}

/// [`drawn_height`] whether the quadrant is drawn or not, and whether the
/// cell hides it.
fn land_height(mesh: &TerrainMesh, origin: Vec2, x: f32, y: f32) -> Option<(f32, bool)> {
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
            return Some((l1 * a.z + l2 * b.z + l3 * c.z, quad.hidden));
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
    w.add_terrain(1, o, h, [false; 4]);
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
    reference: String,
    model: String,
    xf: Mat4,
}

/// Collision that is invisible on purpose, per model: the model has no
/// drawn shapes (a collision box), or parts on the transparent or
/// invisible-wall layer (city walls carry a barrier above the battlements),
/// whose bounds are kept here (model space, game units).
#[derive(Default)]
struct Design {
    bare: bool,
    barriers: Vec<(Vec3, Vec3)>,
}

/// Bounds of a piece in Havok units.
fn piece_bounds(p: &Piece) -> Option<(Vec3, Vec3)> {
    let points: Vec<Vec3> = match p {
        Piece::Ball { center, radius } => {
            return Some((
                *center - Vec3::splat(*radius),
                *center + Vec3::splat(*radius),
            ));
        }
        Piece::Cuboid {
            center,
            half_extents,
            border,
            ..
        } => {
            let r = half_extents.length() + border;
            return Some((*center - Vec3::splat(r), *center + Vec3::splat(r)));
        }
        Piece::Capsule { a, b, radius } => {
            return Some((
                a.min(*b) - Vec3::splat(*radius),
                a.max(*b) + Vec3::splat(*radius),
            ));
        }
        Piece::Convex { points, .. } => points.clone(),
        Piece::Mesh { vertices, .. } => vertices.clone(),
    };
    let first = *points.first()?;
    Some(
        points
            .iter()
            .fold((first, first), |(lo, hi), p| (lo.min(*p), hi.max(*p))),
    )
}

fn design_of(nif_bytes: &[u8], drawn_shapes: bool) -> Design {
    let mut d = Design {
        bare: !drawn_shapes,
        barriers: Vec::new(),
    };
    let Ok(nif) = sky_nif::Nif::parse(nif_bytes) else {
        return d;
    };
    for part in &model_collision(&nif).parts {
        if !matches!(part.layer, layer::TRANSPARENT | layer::INVISIBLE_WALL) {
            continue;
        }
        for (lo, hi) in part.pieces.iter().filter_map(piece_bounds) {
            d.barriers.push((lo * HAVOK_SCALE, hi * HAVOK_SCALE));
        }
    }
    d
}

impl Design {
    /// Whether `local` (model space, game units) is inside the collision
    /// the model means to be invisible.
    fn covers(&self, local: Vec3) -> bool {
        self.bare
            || self.barriers.iter().any(|(lo, hi)| {
                local.cmpge(*lo - Vec3::splat(SLACK)).all()
                    && local.cmple(*hi + Vec3::splat(SLACK)).all()
            })
    }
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

/// A rectangle of rays, straight down, in one landscape cell (or none).
struct Area {
    grid: (i32, i32),
    origin: Vec2,
    min: Vec2,
    max: Vec2,
}

/// Casts a ray down a grid over each of `areas` and sorts every hit:
/// the drawn landscape at the drawn height, a drawn mesh containing the
/// point, collision invisible by design, or unexplained.
fn analyse(
    cw: &CollisionWorld,
    vfs: &sky_vfs::Vfs,
    drawn: &[Drawn],
    meshes: &HashMap<(i32, i32), TerrainMesh>,
    areas: &[Area],
    step: f32,
) -> ScanReport {
    // Drawn models, once each, with what they mean to hide.
    let mut models: HashMap<String, Option<Model>> = HashMap::new();
    let mut designs: HashMap<String, Design> = HashMap::new();
    for d in drawn {
        if models.contains_key(&d.model) {
            continue;
        }
        if sky_world::is_primitive_model(&d.model) {
            // Invisible by design; keyed by its layer in the report.
            designs.insert(
                d.model.clone(),
                Design {
                    bare: true,
                    barriers: Vec::new(),
                },
            );
            models.insert(d.model.clone(), None);
            continue;
        }
        let bytes = vfs.read(&d.model).ok();
        let model = bytes.as_deref().and_then(|b| Model::from_nif_bytes(b).ok());
        if let Some(b) = bytes.as_deref() {
            let shapes = model.as_ref().is_some_and(|m| !m.shapes.is_empty());
            designs.insert(d.model.clone(), design_of(b, shapes));
        }
        models.insert(d.model.clone(), model);
    }
    let mut report = ScanReport::default();
    for a in areas {
        let mut y = a.min.y + step / 2.0;
        while y < a.max.y {
            let mut x = a.min.x + step / 2.0;
            while x < a.max.x {
                report.rays += 1;
                cast(
                    cw,
                    meshes,
                    drawn,
                    &models,
                    &designs,
                    a,
                    Vec2::new(x, y),
                    &mut report,
                );
                x += step;
            }
            y += step;
        }
    }
    report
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
                    cw.add_terrain(terrain_key((gx, gy)), o, h, terrain_hidden(&mesh));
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
                    reference: format!("{:?}", i.reference),
                    model: i.model.to_string(),
                    xf,
                });
            }
        }
    }
    settle(&mut cw);
    let inner = radius - 1;
    let mut areas = Vec::new();
    for gx in centre.0 - inner..=centre.0 + inner {
        for gy in centre.1 - inner..=centre.1 + inner {
            let origin = Vec2::new(gx as f32, gy as f32) * CELL;
            areas.push(Area {
                grid: (gx, gy),
                origin,
                min: origin,
                max: origin + Vec2::splat(CELL),
            });
        }
    }
    analyse(&cw, &setup.vfs, &drawn, &meshes, &areas, step)
}

/// The same for an interior: rays over the footprint of its instances.
fn scan_interior(cell: &str, step: f32) -> ScanReport {
    let data = data_dir().expect("SKYRIM_DATA");
    let setup = sky_game::setup::load_cell(&data, None, None, cell).expect("load cell");
    let layers = collision_layers(&setup.world).unwrap_or_default();
    let mut cw = CollisionWorld::with_layers(vfs_source(Arc::clone(&setup.vfs)), 4, layers);
    let mut drawn = Vec::new();
    let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
    // Primitive volumes (`XPRM` collision boxes) are not drawn instances:
    // they come from the references.
    let primitives: Vec<sky_render::Instance> = setup
        .refs
        .iter()
        .filter(|r| r.statically_visible())
        .filter_map(|r| r.draw.as_ref())
        .filter(|d| sky_world::is_primitive_model(&d.model))
        .map(|d| sky_render::Instance {
            actor: None,
            model: d.model.clone(),
            transform: adapt::model_matrix(&d.transform),
            emittance: None,
            alternate: None,
            water: None,
            still: false,
        })
        .collect();
    for i in setup
        .instances
        .iter()
        .filter(|i| i.actor.is_none())
        .chain(&primitives)
    {
        cw.add_reference(drawn.len() as u64, &i.model, i.transform);
        let p = i.transform.w_axis.truncate().truncate();
        lo = lo.min(p);
        hi = hi.max(p);
        drawn.push(Drawn {
            reference: format!("#{}", drawn.len()),
            model: i.model.clone(),
            xf: i.transform,
        });
    }
    assert!(!drawn.is_empty(), "{cell} has no instances");
    settle(&mut cw);
    let area = Area {
        grid: (0, 0),
        origin: Vec2::ZERO,
        min: lo - Vec2::splat(256.0),
        max: hi + Vec2::splat(256.0),
    };
    analyse(&cw, &setup.vfs, &drawn, &HashMap::new(), &[area], step)
}

fn settle(cw: &mut CollisionWorld) {
    assert!(
        cw.settle(Duration::from_secs(600)),
        "collision never settled"
    );
    // New bodies reach the broad phase with the next step.
    cw.step();
}

/// How far hidden land must rise over the ground to count as poking
/// through it.
const HIDDEN_ABOVE: f32 = 16.0;

#[derive(Default)]
struct ScanReport {
    /// Rays over land the cell hides that rises more than
    /// [`HIDDEN_ABOVE`] over the topmost collision: (x, y, how far).
    hidden_above: Vec<Vec3>,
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
    designs: &HashMap<String, Design>,
    area: &Area,
    p: Vec2,
    report: &mut ScanReport,
) {
    let Some(hit) = cw.ground_hit_below(Vec3::new(p.x, p.y, 30000.0), 60000.0) else {
        return;
    };
    let point = Vec3::new(p.x, p.y, hit.z);
    if let Some((z, true)) = meshes
        .get(&area.grid)
        .and_then(|m| land_height(m, area.origin, p.x, p.y))
        && z > hit.z + HIDDEN_ABOVE
    {
        report.hidden_above.push(Vec3::new(p.x, p.y, z - hit.z));
    }
    match hit.surface {
        HitSurface::Terrain(_) => {
            report.terrain_hits += 1;
            if let Some(h) = meshes
                .get(&area.grid)
                .and_then(|m| drawn_height(m, area.origin, p.x, p.y))
                && (h - hit.z).abs() > 0.5
            {
                report.terrain_mismatch.push(format!(
                    "cell {:?} ({:.0}, {:.0}): collision {:.1}, drawn {h:.1}",
                    area.grid, p.x, p.y, hit.z
                ));
            }
        }
        HitSurface::Instance { model, key } => {
            // The key is the index of the drawn instance that was hit.
            let Some(d) = drawn.get(key as usize) else {
                report.unexplained.insert(
                    (
                        "no drawn instance has this key".to_owned(),
                        model.to_string(),
                    ),
                    (1, point, String::new()),
                );
                return;
            };
            let drawn_model = models.get(&d.model).and_then(Option::as_ref);
            let in_drawn_bounds = drawn_model
                .filter(|m| !m.shapes.is_empty())
                .and_then(|m| m.world_bounds(&d.xf))
                .is_some_and(|b| contains(&b, point, SLACK));
            if in_drawn_bounds {
                report.explained_by_mesh += 1;
                return;
            }
            // Collision that is invisible on purpose: the point has to be
            // inside the bounds of that collision, not just on the model.
            let local = d.xf.inverse().transform_point3(point);
            if designs.get(&d.model).is_some_and(|s| s.covers(local)) {
                *report.by_design.entry(model.to_string()).or_default() += 1;
                return;
            }
            let e = report
                .unexplained
                .entry((
                    classify(drawn_model, point, &d.xf).to_owned(),
                    model.to_string(),
                ))
                .or_insert((0, point, d.reference.clone()));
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
    if !r.hidden_above.is_empty() {
        let mut by_height = r.hidden_above.clone();
        by_height.sort_by(|a, b| b.z.total_cmp(&a.z));
        println!(
            "  {} rays over hidden land that would stand over the ground, highest: {:?}",
            r.hidden_above.len(),
            &by_height[..by_height.len().min(10)]
        );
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

/// The city: its ground is `wrterrain` meshes over the land, its own or
/// Tamriel's, which collides too where the cell does not hide it. The land
/// the city cells hide would stand over the city's ground in places, up
/// to almost 1000 units behind the Plains District wall west of the
/// smithy (the dark slab of #148).
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn whiterun_city_collides_where_it_draws() {
    if data_dir().is_none() {
        return;
    }
    let r = scan("WhiterunWorld", (5, -2), 2, 128.0);
    print_report("WhiterunWorld core", &r);
    assert!(r.terrain_hits > 100, "the unhidden land collides");
    assert!(
        r.hidden_above.len() > 20,
        "the hidden land would poke through the city's ground"
    );
    assert!(r.terrain_mismatch.is_empty(), "landscape collision differs");
    assert!(r.unexplained.is_empty(), "collision with nothing drawn");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn interiors_collide_where_they_draw() {
    if data_dir().is_none() {
        return;
    }
    for cell in [
        "WhiterunBanneredMare",
        "WhiterunYsoldasHouse",
        "WhiterunWarmaidens",
        // Collision boxes (`XPRM` on solid layers).
        "FortGreenwall01",
    ] {
        let r = scan_interior(cell, 48.0);
        print_report(cell, &r);
        assert!(r.explained_by_mesh > 100, "{cell}: too few hits");
        assert!(
            r.unexplained.is_empty(),
            "{cell}: collision with nothing drawn"
        );
        if cell == "FortGreenwall01" {
            assert!(
                r.by_design.keys().any(|m| m.starts_with("primitive:")),
                "the collision boxes are scanned"
            );
        }
    }
}
