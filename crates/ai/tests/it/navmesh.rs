//! Synthetic navmeshes: A*, the funnel, links between meshes, floors.

use std::collections::HashMap;
use std::sync::Arc;

use glam::Vec3;
use sky_ai::infomap::InfoMap;
use sky_ai::navmesh::{Edge, NavMeshData, NavTri, NavWorld, PathError, PathLimits, funnel};
use sky_loadorder::GlobalFormId;

fn gid(n: u32) -> GlobalFormId {
    GlobalFormId::new(0, n)
}

/// Fills the local edges of `tris` from shared vertex pairs.
fn connect(tris: &mut [NavTri]) {
    let mut by_edge: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    for (ti, t) in tris.iter().enumerate() {
        for e in 0..3 {
            let (a, b) = (t.vertices[e], t.vertices[(e + 1) % 3]);
            by_edge.entry((a.min(b), a.max(b))).or_default().push(ti);
        }
    }
    for (ti, t) in tris.iter_mut().enumerate() {
        for e in 0..3 {
            let (a, b) = (t.vertices[e], t.vertices[(e + 1) % 3]);
            let other = by_edge[&(a.min(b), a.max(b))]
                .iter()
                .copied()
                .find(|&oi| oi != ti);
            t.edges[e] = other.map_or(Edge::None, |oi| Edge::Local(oi as u32));
        }
    }
}

/// A `w` × `h` grid of `size`-unit cells at height `z`, origin at
/// `origin`, without the `blocked` cells.
fn grid(id: u32, origin: Vec3, w: u32, h: u32, size: f32, blocked: &[(u32, u32)]) -> NavMeshData {
    let mut vertices = Vec::new();
    for y in 0..=h {
        for x in 0..=w {
            vertices.push(origin + Vec3::new(x as f32 * size, y as f32 * size, 0.0));
        }
    }
    let v = |x: u32, y: u32| y * (w + 1) + x;
    let mut triangles = Vec::new();
    for y in 0..h {
        for x in 0..w {
            if blocked.contains(&(x, y)) {
                continue;
            }
            for vs in [
                [v(x, y), v(x + 1, y), v(x + 1, y + 1)],
                [v(x, y), v(x + 1, y + 1), v(x, y + 1)],
            ] {
                triangles.push(NavTri {
                    vertices: vs,
                    edges: [Edge::None; 3],
                    flags: 0,
                });
            }
        }
    }
    connect(&mut triangles);
    NavMeshData {
        room: None,
        id: gid(id),
        vertices,
        triangles,
        doors: Vec::new(),
    }
}

fn world(meshes: Vec<NavMeshData>) -> NavWorld {
    let mut w = NavWorld::new();
    for m in meshes {
        w.add(Arc::new(m));
    }
    w
}

/// Every point along the path (from `from`) lies on the navmesh.
fn assert_on_mesh(w: &NavWorld, from: Vec3, points: &[Vec3]) {
    let mut prev = from;
    for &p in points {
        for i in 0..=50 {
            let q = prev.lerp(p, i as f32 / 50.0);
            let (_, at) = w.locate(q).expect("on a navmesh");
            assert!(
                at.truncate().distance(q.truncate()) < 0.5,
                "{q:?} is off the navmesh (nearest {at:?})"
            );
        }
        prev = p;
    }
}

#[test]
fn open_floor_path_is_a_straight_line() {
    let w = world(vec![grid(1, Vec3::ZERO, 10, 10, 100.0, &[])]);
    let from = Vec3::new(50.0, 50.0, 0.0);
    let to = Vec3::new(950.0, 850.0, 0.0);
    let p = w.find_path(from, to, PathLimits::default()).expect("path");
    assert_eq!(p.points, vec![to], "no corners on open ground");
    assert!(p.triangles > 10);
}

#[test]
fn path_bends_round_a_wall_at_its_corner() {
    // A wall across x = 4 from y = 0 to y = 7: go round its top end.
    let wall: Vec<(u32, u32)> = (0..8).map(|y| (4, y)).collect();
    let w = world(vec![grid(1, Vec3::ZERO, 10, 10, 100.0, &wall)]);
    let from = Vec3::new(150.0, 50.0, 0.0);
    let to = Vec3::new(850.0, 50.0, 0.0);
    let p = w.find_path(from, to, PathLimits::default()).expect("path");
    assert_on_mesh(&w, from, &p.points);
    // It turns at the wall's top corners (400,800) and (500,800), kept
    // clear of them by the corner clearance, outside the wall.
    for corner in [Vec3::new(400.0, 800.0, 0.0), Vec3::new(500.0, 800.0, 0.0)] {
        assert!(
            p.points.iter().any(|q| {
                (q.distance(corner) - sky_ai::navmesh::CORNER_CLEARANCE).abs() < 1e-2 && q.y > 800.0
            }),
            "{corner:?} not in {:?}",
            p.points
        );
    }
    // Within a few percent of the taut string round the wall: A* over
    // triangles picks one of many equal-cost staircases, string pulling
    // straightens it within that corridor.
    let taut = from.distance(Vec3::new(400.0, 800.0, 0.0))
        + 100.0
        + Vec3::new(500.0, 800.0, 0.0).distance(to);
    assert!(
        p.length(from) <= taut * 1.05,
        "{} vs {taut}",
        p.length(from)
    );
}

#[test]
fn path_through_a_zigzag_corridor_stays_on_the_mesh() {
    // Walls with alternating gaps: a zigzag.
    let mut blocked = Vec::new();
    for y in 0..9 {
        blocked.push((2, y)); // gap at the top
        blocked.push((5, y + 1)); // gap at the bottom
        blocked.push((8, y)); // gap at the top
    }
    let w = world(vec![grid(1, Vec3::ZERO, 11, 10, 64.0, &blocked)]);
    let from = Vec3::new(32.0, 32.0, 0.0);
    let to = Vec3::new(10.5 * 64.0, 32.0, 0.0);
    let p = w.find_path(from, to, PathLimits::default()).expect("path");
    assert_on_mesh(&w, from, &p.points);
    assert!(p.points.len() >= 5, "{:?}", p.points);
    // String pulling only ever shortens the corridor's centre line.
    let straight = from.distance(to);
    assert!(p.length(from) > straight * 2.0);
}

#[test]
fn meshes_join_through_edge_links() {
    let mut a = grid(1, Vec3::ZERO, 4, 4, 100.0, &[]);
    let mut b = grid(2, Vec3::new(400.0, 0.0, 0.0), 4, 4, 100.0, &[]);
    // Triangles on a's east edge (x = 4) link to b's west edge (x = 0):
    // in a grid, cell (x, y)'s first triangle owns its east edge (vertex
    // 1 → 2), cell (0, y)'s second triangle its west edge (2 → 0).
    for y in 0..4u32 {
        let east = (y * 4 + 3) * 2;
        let west = (y * 4) * 2 + 1;
        a.triangles[east as usize].edges[1] = Edge::Link {
            mesh: gid(2),
            triangle: west,
        };
        b.triangles[west as usize].edges[2] = Edge::Link {
            mesh: gid(1),
            triangle: east,
        };
    }
    let mut w = world(vec![a, b]);
    let from = Vec3::new(50.0, 250.0, 0.0);
    let to = Vec3::new(750.0, 150.0, 0.0);
    let p = w
        .find_path(from, to, PathLimits::default())
        .expect("path across meshes");
    assert_eq!(p.points, vec![to]);
    assert_on_mesh(&w, from, &p.points);
    w.remove(gid(2));
    assert_eq!(w.len(), 1);
    assert_eq!(
        w.find_path(from, to, PathLimits::default()).unwrap_err(),
        PathError::NoGoal
    );
}

#[test]
fn floors_are_told_apart_by_height() {
    let w = world(vec![
        grid(1, Vec3::ZERO, 4, 4, 100.0, &[]),
        grid(2, Vec3::new(0.0, 0.0, 300.0), 4, 4, 100.0, &[]),
    ]);
    let (t, at) = w.locate(Vec3::new(50.0, 50.0, 10.0)).expect("ground floor");
    assert_eq!(w.mesh_id(t), Some(gid(1)));
    assert!(at.z.abs() < 1e-3);
    let (t, _) = w.locate(Vec3::new(50.0, 50.0, 320.0)).expect("upper floor");
    assert_eq!(w.mesh_id(t), Some(gid(2)));
    // Standing a little above a floor still finds it.
    let (t, _) = w.locate(Vec3::new(50.0, 50.0, 60.0)).expect("hovering");
    assert_eq!(w.mesh_id(t), Some(gid(1)));
    let err = w
        .find_path(
            Vec3::new(50.0, 50.0, 0.0),
            Vec3::new(350.0, 350.0, 300.0),
            PathLimits::default(),
        )
        .unwrap_err();
    assert!(matches!(err, PathError::Unreachable { .. }), "{err:?}");
}

#[test]
fn searches_are_bounded() {
    let w = world(vec![grid(1, Vec3::ZERO, 40, 40, 50.0, &[])]);
    let err = w
        .find_path(
            Vec3::new(10.0, 10.0, 0.0),
            Vec3::new(1990.0, 1990.0, 0.0),
            PathLimits { max_nodes: 20 },
        )
        .unwrap_err();
    assert!(matches!(err, PathError::TooFar { expanded: 21 }), "{err:?}");
    assert_eq!(
        w.find_path(
            Vec3::new(-900.0, 0.0, 0.0),
            Vec3::ZERO,
            PathLimits::default()
        )
        .unwrap_err(),
        PathError::NoStart
    );
}

#[test]
fn locate_off_the_edge_snaps_to_the_nearest_border() {
    let w = world(vec![grid(1, Vec3::ZERO, 2, 2, 100.0, &[])]);
    let (_, at) = w.locate(Vec3::new(-50.0, 100.0, 0.0)).expect("near");
    assert!(at.distance(Vec3::new(0.0, 100.0, 0.0)) < 1e-3);
    assert!(w.locate(Vec3::new(-500.0, 100.0, 0.0)).is_none());
}

#[test]
fn random_points_are_on_the_mesh_within_the_radius() {
    let w = world(vec![grid(1, Vec3::ZERO, 20, 20, 100.0, &[(10, 10)])]);
    let mut rng = sky_ai::Rng::new(9);
    let centre = Vec3::new(1000.0, 1000.0, 0.0);
    for _ in 0..200 {
        let p = w.random_point(centre, 300.0, &mut rng).expect("a point");
        assert!(p.truncate().distance(centre.truncate()) <= 300.0);
        let (_, at) = w.locate(p).expect("on the mesh");
        assert!(at.distance(p) < 1e-2);
    }
    assert!(
        w.random_point(Vec3::new(9000.0, 0.0, 0.0), 100.0, &mut rng)
            .is_none()
    );
}

#[test]
fn funnel_keeps_the_corner_of_a_turn() {
    // A corridor going east then north: portals (left, right).
    let v = |x: f32, y: f32| Vec3::new(x, y, 0.0);
    let start = v(0.0, 0.0);
    let goal = v(100.0, 100.0);
    let portals = [
        (start, start),
        (v(50.0, 10.0), v(50.0, -10.0)),
        (v(90.0, 10.0), v(110.0, -10.0)),
        (v(90.0, 50.0), v(110.0, 50.0)),
        (goal, goal),
    ];
    let pts = funnel(&portals);
    assert_eq!(pts.len(), 2, "{pts:?}");
    assert!(
        pts[0].distance(v(90.0, 10.0)) < 1e-4,
        "the inner corner: {pts:?}"
    );
    assert_eq!(pts[1], goal);
    assert_eq!(funnel(&[(start, start), (goal, goal)]), vec![goal]);
    assert!(funnel(&[]).is_empty());
}

/// A mesh of the given vertices with one triangle per index triple.
fn raw_mesh(id: u32, vertices: Vec<Vec3>, tris: &[[u32; 3]]) -> NavMeshData {
    NavMeshData {
        room: None,
        id: gid(id),
        vertices,
        triangles: tris
            .iter()
            .map(|&vertices| NavTri {
                vertices,
                edges: [Edge::None; 3],
                flags: 0,
            })
            .collect(),
        doors: Vec::new(),
    }
}

#[test]
fn hostile_triangles_stay_out_of_the_lookup_and_load_fast() {
    let mut w = NavWorld::new();
    let started = cpu_time::ThreadTime::now();
    // Huge, far, degenerate and non-finite triangles, and one sane one.
    w.add(Arc::new(raw_mesh(
        1,
        vec![
            Vec3::new(-1e7, -1e7, 0.0),
            Vec3::new(1e7, -1e7, 0.0),
            Vec3::new(0.0, 1e7, 0.0),
            Vec3::new(3e38, 3e38, 0.0),
            Vec3::new(3e38, -3e38, 0.0),
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(100.0, 0.0, 0.0),
            Vec3::new(200.0, 0.0, 0.0),
            Vec3::new(f32::NAN, 0.0, 0.0),
            Vec3::new(0.0, 100.0, 0.0),
        ],
        &[[0, 1, 2], [3, 4, 5], [5, 6, 7], [5, 6, 8], [5, 6, 9]],
    )));
    assert!(started.elapsed() < std::time::Duration::from_millis(200));
    // Only the sane triangle is indexed: one lookup cell.
    assert_eq!(w.lookup_cells(), 1);
    assert!(w.locate(Vec3::new(20.0, 20.0, 0.0)).is_some());
    // Nothing near a far point, nor an unbounded search around it.
    let mut rng = sky_ai::Rng::new(1);
    assert!(
        w.random_point(Vec3::new(1e6, 1e6, 0.0), f32::INFINITY, &mut rng)
            .is_none()
    );
    assert!(
        w.random_point(Vec3::new(f32::NAN, 0.0, 0.0), 100.0, &mut rng)
            .is_none()
    );
}

#[test]
fn navmesh_records_with_non_finite_vertices_are_rejected() {
    use sky_records::FormRef;
    use sky_records::navmesh::{NavMeshGeometry, NavTriangle, encode_nvnm};
    let tri = NavTriangle {
        vertices: [0, 1, 2],
        edges: [-1, -1, -1],
        flags: 0,
        cover: 0,
    };
    for bad in [f32::NAN, f32::INFINITY] {
        let bytes = encode_nvnm(
            1,
            &[[0.0; 3], [bad, 0.0, 0.0], [0.0, 1.0, 0.0]],
            &[tri],
            &[],
        );
        let g = NavMeshGeometry::decode(&bytes).expect("decodes");
        let err = NavMeshData::from_geometry(gid(1), &g, |_: FormRef| None).unwrap_err();
        assert_eq!(err, sky_ai::navmesh::NavMeshError::NonFinite { vertex: 1 });
    }
}

#[test]
fn edge_links_are_read_by_their_kinds() {
    use sky_records::FormRef;
    use sky_records::navmesh::{
        EdgeLink, NavMeshGeometry, NavTriangle, TRI_EDGE_LINK, encode_nvnm,
    };
    // Edge 0 links with kind 0, edge 1 with kind 1, edge 2 with kind 2:
    // a portal, the foot of a ledge and its top.
    let tri = NavTriangle {
        vertices: [0, 1, 2],
        edges: [0, 1, 2],
        flags: TRI_EDGE_LINK | (TRI_EDGE_LINK << 1) | (TRI_EDGE_LINK << 2),
        cover: 0,
    };
    let links: Vec<EdgeLink> = (0..3)
        .map(|kind| EdgeLink {
            kind,
            navmesh: FormRef(0x20),
            triangle: 3,
        })
        .collect();
    let bytes = encode_nvnm(
        1,
        &[[0.0; 3], [100.0, 0.0, 0.0], [0.0, 100.0, 0.0]],
        &[tri],
        &links,
    );
    let g = NavMeshGeometry::decode(&bytes).expect("decodes");
    let m = NavMeshData::from_geometry(gid(1), &g, |r: FormRef| Some(gid(r.0))).expect("mesh");
    assert_eq!(
        m.triangles[0].edges,
        [
            Edge::Link {
                mesh: gid(0x20),
                triangle: 3
            },
            Edge::Climb {
                mesh: gid(0x20),
                triangle: 3
            },
            Edge::Drop {
                mesh: gid(0x20),
                triangle: 3
            }
        ]
    );
}

#[test]
fn removing_a_mesh_touches_only_its_own_lookup_cells() {
    let mut w = NavWorld::new();
    w.add(Arc::new(grid(1, Vec3::ZERO, 4, 4, 256.0, &[])));
    let one = w.lookup_cells();
    w.add(Arc::new(grid(
        2,
        Vec3::new(1e5, 1e5, 0.0),
        4,
        4,
        256.0,
        &[],
    )));
    assert!(w.lookup_cells() > one);
    w.remove(gid(2));
    assert_eq!(w.lookup_cells(), one);
    // Re-adding reuses the freed slot.
    w.add(Arc::new(grid(
        2,
        Vec3::new(1e5, 1e5, 0.0),
        4,
        4,
        256.0,
        &[],
    )));
    w.remove(gid(1));
    w.remove(gid(2));
    assert_eq!(w.lookup_cells(), 0);
    assert!(w.is_empty());
}

#[test]
fn a_hopeless_search_over_45k_triangles_runs_in_bounded_slices() {
    // 150 × 150 cells, two triangles each: 45 000 triangles, and an
    // island the goal is on that nothing links to.
    let big = grid(1, Vec3::ZERO, 150, 150, 64.0, &[]);
    assert_eq!(big.triangles.len(), 45_000);
    let w = world(vec![
        big,
        grid(2, Vec3::new(20_000.0, 0.0, 0.0), 2, 2, 64.0, &[]),
    ]);
    let from = Vec3::new(10.0, 10.0, 0.0);
    let to = Vec3::new(20_050.0, 50.0, 0.0);
    let limits = PathLimits { max_nodes: 100_000 };
    let budget = 4096;
    let mut s = w.begin_path(from, to).expect("both ends on a mesh");
    let mut slices = 0;
    let result = loop {
        let before = s.expanded();
        let r = w.continue_path(&mut s, limits, budget);
        assert!(
            s.expanded() - before <= budget,
            "a slice ran over its budget"
        );
        slices += 1;
        if let Some(r) = r {
            break r;
        }
    };
    assert_eq!(
        result.unwrap_err(),
        PathError::Unreachable { expanded: 45_000 }
    );
    assert!(slices >= 45_000 / budget, "{slices} slices");
    // One go with the default limits stops at its node cap.
    assert!(matches!(
        w.find_path(from, to, PathLimits::default()).unwrap_err(),
        PathError::TooFar { .. }
    ));
}

#[test]
fn string_pulling_after_a_long_search_waits_for_the_next_slice() {
    // A 100-cell corridor: the search and the pull each touch about 200
    // triangles, more together than one slice may.
    let w = world(vec![grid(1, Vec3::ZERO, 100, 1, 64.0, &[])]);
    let from = Vec3::new(10.0, 32.0, 0.0);
    let to = Vec3::new(6390.0, 32.0, 0.0);
    // In one go nothing waits.
    let whole = w.find_path(from, to, PathLimits::default()).expect("path");
    assert_eq!(whole.points, vec![to]);
    assert!(whole.triangles >= 200, "{} triangles", whole.triangles);
    for budget in [50, 210, 300, 399, 1000, 100_000] {
        let mut s = w.begin_path(from, to).expect("both ends on the mesh");
        let mut slices = Vec::new();
        let path = loop {
            let before = s.work();
            let r = w.continue_path(&mut s, PathLimits::default(), budget);
            slices.push(s.work() - before);
            if let Some(r) = r {
                break r.expect("path");
            }
        };
        assert_eq!(path, whole, "budget {budget}");
        let total = s.expanded() + path.triangles;
        assert_eq!(s.work(), total, "budget {budget}");
        let (pull, search) = slices.split_last().expect("a slice");
        // The search keeps to the budget; the pull is not split, so it
        // may overrun it, but only in a slice of its own.
        assert!(
            search.iter().all(|&n| n <= budget),
            "budget {budget}: {slices:?}"
        );
        if total <= budget {
            assert_eq!(slices, vec![total], "budget {budget}");
        } else if path.triangles <= budget {
            assert!(*pull <= budget, "budget {budget}: {slices:?}");
            assert!(slices.len() >= 2, "budget {budget}: {slices:?}");
        } else {
            assert_eq!(*pull, path.triangles, "budget {budget}: {slices:?}");
        }
    }
}

#[test]
fn a_search_begun_before_the_world_changed_starts_over() {
    let mut w = world(vec![grid(1, Vec3::ZERO, 10, 10, 100.0, &[])]);
    let from = Vec3::new(50.0, 50.0, 0.0);
    let to = Vec3::new(950.0, 950.0, 0.0);
    let mut s = w.begin_path(from, to).expect("search");
    assert!(w.continue_path(&mut s, PathLimits::default(), 3).is_none());
    w.add(Arc::new(grid(
        2,
        Vec3::new(5000.0, 0.0, 0.0),
        2,
        2,
        100.0,
        &[],
    )));
    let p = loop {
        if let Some(r) = w.continue_path(&mut s, PathLimits::default(), 3) {
            break r.expect("path");
        }
    };
    assert_eq!(p.points, vec![to]);
}

/// A blocked walker's search keeps to the middle of the triangles it
/// crosses instead of hugging the corners.
#[test]
fn a_path_kept_to_the_middle_stays_off_the_corners() {
    // An L-shaped corridor one cell wide.
    let blocked = [(0, 1), (1, 1), (0, 2), (1, 2)];
    let w = world(vec![grid(1, Vec3::ZERO, 3, 3, 100.0, &blocked)]);
    let (from, to) = (Vec3::new(10.0, 50.0, 0.0), Vec3::new(250.0, 290.0, 0.0));
    let tight = w.find_path(from, to, PathLimits::default()).unwrap();
    let mut search = w.begin_path(from, to).unwrap();
    search.keep_to_the_middle();
    let middle = w
        .continue_path(&mut search, PathLimits::default(), usize::MAX)
        .expect("finished")
        .unwrap();
    let inner = Vec3::new(200.0, 100.0, 0.0);
    let nearest = |p: &[Vec3]| p.iter().map(|q| q.distance(inner)).fold(f32::MAX, f32::min);
    assert!(nearest(&tight.points) < 40.0, "{:?}", tight.points);
    assert!(nearest(&middle.points) > 49.0, "{:?}", middle.points);
    assert_eq!(middle.points.last(), tight.points.last());
    assert_on_mesh(&w, from, &middle.points);
}

/// Two floors, the west one `height` above the other and `gap` short of
/// it, with a ledge between them that leads down only.
pub(crate) fn ledge_world(height: f32, gap: f32) -> NavWorld {
    let mut top = grid(1, Vec3::new(0.0, 0.0, height), 4, 4, 100.0, &[]);
    let mut foot = grid(2, Vec3::new(400.0 + gap, 0.0, 0.0), 4, 4, 100.0, &[]);
    for y in 0..4u32 {
        let east = (y * 4 + 3) * 2;
        let west = (y * 4) * 2 + 1;
        top.triangles[east as usize].edges[1] = Edge::Drop {
            mesh: gid(2),
            triangle: west,
        };
        foot.triangles[west as usize].edges[2] = Edge::Climb {
            mesh: gid(1),
            triangle: east,
        };
    }
    world(vec![top, foot])
}

#[test]
fn a_ledge_is_jumped_down_and_not_climbed() {
    let w = ledge_world(200.0, 60.0);
    let up = Vec3::new(50.0, 150.0, 200.0);
    let down = Vec3::new(800.0, 150.0, 0.0);
    let p = w
        .find_path(up, down, PathLimits::default())
        .expect("down the ledge");
    let [landing] = p.landings[..] else {
        panic!("one landing: {p:?}");
    };
    let (top, foot) = (p.points[landing - 1], p.points[landing]);
    assert_eq!((top.x, top.z), (400.0, 200.0), "{p:?}");
    assert_eq!((foot.x, foot.z), (460.0, 0.0), "{p:?}");
    assert_eq!(p.points.last(), Some(&down));
    assert!(matches!(
        w.find_path(down, up, PathLimits::default()),
        Err(PathError::Unreachable { .. })
    ));
}

/// A goal in a cell not loaded: the way goes as far toward it as the loaded
/// navmesh leads, and is marked short of it.
#[test]
fn a_far_goal_off_the_loaded_mesh_is_walked_toward() {
    let w = world(vec![grid(1, Vec3::ZERO, 10, 2, 100.0, &[])]);
    let from = Vec3::new(50.0, 100.0, 0.0);
    let far = Vec3::new(9000.0, 100.0, 0.0);
    assert!(matches!(w.begin_path(from, far), Err(PathError::NoGoal)));
    let mut s = w.begin_path_toward(from, far).expect("on the mesh");
    let path = loop {
        if let Some(r) = w.continue_path(&mut s, PathLimits::default(), 3) {
            break r.expect("a way toward it");
        }
    };
    let end = *path.points.last().expect("points");
    assert!(path.short, "{path:?}");
    assert!(end.x > 900.0 && end.x <= 1000.0, "{end}");
    // Already there: nothing is nearer, so there is no way.
    let mut s = w.begin_path_toward(end, far).expect("on the mesh");
    let r = w.continue_path(&mut s, PathLimits::default(), usize::MAX);
    assert!(matches!(r, Some(Err(PathError::NoGoal))), "{r:?}");
    // A limit ends the search with the best found so far.
    let mut s = w.begin_path_toward(from, far).expect("on the mesh");
    let limits = PathLimits { max_nodes: 12 };
    let path = w.continue_path(&mut s, limits, usize::MAX);
    let path = path.expect("ended").expect("a part of the way");
    assert!(path.short && path.points.last().expect("points").x > from.x + 64.0);
    // A goal nowhere at all is still refused.
    let nowhere = Vec3::new(f32::NAN, 0.0, 0.0);
    assert!(w.begin_path_toward(from, nowhere).is_err());
}

/// Preferred triangles (the roads) are taken over a shorter way off them,
/// but not over one much shorter.
#[test]
fn a_walk_keeps_to_the_preferred_triangles() {
    // Two rows apart by a row with its two end cells open: the near one
    // straight, the far one a road.
    let blocked: Vec<(u32, u32)> = (1..9).map(|x| (x, 1)).collect();
    let mut mesh = grid(1, Vec3::ZERO, 10, 3, 100.0, &blocked);
    let road = |m: &mut NavMeshData| {
        for t in &mut m.triangles {
            let [a, b, c] = t.vertices.map(|v| m.vertices[v as usize]);
            let centre = (a + b + c) / 3.0;
            if centre.y > 100.0 {
                t.flags |= sky_records::navmesh::TRI_PREFERRED;
            }
        }
    };
    let (from, to) = (Vec3::new(50.0, 50.0, 0.0), Vec3::new(950.0, 50.0, 0.0));
    let highest = |mesh: &NavMeshData| {
        let w = world(vec![mesh.clone()]);
        let path = w.find_path(from, to, PathLimits::default()).expect("a way");
        path.points.iter().map(|p| p.y).fold(0.0, f32::max)
    };
    assert!(highest(&mesh) < 100.0);
    road(&mut mesh);
    assert!(highest(&mesh) >= 200.0, "{}", highest(&mesh));
}

/// With the info map, a walk toward a goal beyond the loaded mesh takes
/// the arm that leads there, not the one that ends nearest it.
#[test]
fn a_far_walk_follows_the_info_map() {
    // Two arms from the start: east, toward the goal but a dead end, and
    // north, from which the info map knows the way goes on.
    let meshes = || {
        vec![
            grid(1, Vec3::ZERO, 2, 2, 100.0, &[]),
            grid(2, Vec3::new(200.0, 0.0, 0.0), 8, 2, 100.0, &[]),
            grid(3, Vec3::new(0.0, 200.0, 0.0), 2, 8, 100.0, &[]),
        ]
    };
    let mut ms = meshes();
    let link = |mesh: u32, triangle| Edge::Link {
        mesh: gid(mesh),
        triangle,
    };
    for i in 0..2u32 {
        // East edge of the start's east cells, and the arm's west edge.
        ms[0].triangles[(i as usize * 2 + 1) * 2].edges[1] = link(2, i * 16 + 1);
        ms[1].triangles[i as usize * 16 + 1].edges[2] = link(1, (i * 2 + 1) * 2);
        // North edge of its north cells, and the other arm's south edge.
        ms[0].triangles[(2 + i as usize) * 2 + 1].edges[1] = link(3, i * 2);
        ms[2].triangles[i as usize * 2].edges[0] = link(1, (2 + i) * 2 + 1);
    }
    let mut w = world(ms);
    let from = Vec3::new(50.0, 50.0, 0.0);
    let goal = Vec3::new(9000.0, 1000.0, 0.0);
    let end = |w: &NavWorld| {
        let mut s = w.begin_path_toward(from, goal).expect("on the mesh");
        let r = w.continue_path(&mut s, PathLimits::default(), usize::MAX);
        *r.expect("ended")
            .expect("a way")
            .points
            .last()
            .expect("end")
    };
    assert!(end(&w).x > 900.0);
    let mut info = InfoMap::default();
    let here = gid(1000);
    for (id, at, links) in [
        (1, [100.0, 100.0], vec![2, 3]),
        (2, [600.0, 100.0], vec![1]),
        (3, [100.0, 600.0], vec![1, 4]),
        (4, [8000.0, 1000.0], vec![3]),
    ] {
        let links = links.into_iter().map(|l| (gid(l), false)).collect();
        info.insert(gid(id), here, Vec3::new(at[0], at[1], 0.0), links);
    }
    let cell = Arc::new(std::sync::OnceLock::new());
    cell.set(info).expect("empty");
    w.set_info(cell);
    let north = end(&w);
    assert!(north.y > 900.0 && north.x < 300.0, "{north}");
    // At the end of what is loaded there is no walking back and forth.
    let mut s = w.begin_path_toward(north, goal).expect("on the mesh");
    let r = w.continue_path(&mut s, PathLimits::default(), usize::MAX);
    if let Some(Ok(on)) = r {
        let further = *on.points.last().expect("end");
        assert!(further.y > 900.0, "back to {further}");
    }
}

/// A search toward a far goal begins again when a mesh comes in, and an
/// info map that says anything at all ends it.
#[test]
fn a_far_search_outlives_a_load_and_a_hostile_info_map() {
    let mut w = world(vec![grid(1, Vec3::ZERO, 10, 2, 100.0, &[])]);
    let from = Vec3::new(50.0, 100.0, 0.0);
    let mut info = InfoMap::default();
    let here = gid(1000);
    // Itself, one that is not there, one at no place.
    let links = [1, 7, 2].map(|l| (gid(l), true)).to_vec();
    info.insert(gid(1), here, Vec3::ZERO, links);
    info.insert(gid(2), here, Vec3::splat(f32::NAN), vec![(gid(1), false)]);
    for goal in [Vec3::splat(1e30), Vec3::splat(f32::INFINITY), Vec3::ZERO] {
        let way = info.route(gid(1), goal);
        assert!(way.is_none_or(|w| w.len() == 1), "{goal}");
    }
    let cell = Arc::new(std::sync::OnceLock::new());
    cell.set(info).expect("empty");
    w.set_info(cell);
    let far = Vec3::new(9000.0, 100.0, 0.0);
    let mut s = w.begin_path_toward(from, far).expect("on the mesh");
    assert!(w.continue_path(&mut s, PathLimits::default(), 2).is_none());
    w.add(Arc::new(grid(
        3,
        Vec3::new(0.0, 500.0, 0.0),
        1,
        1,
        100.0,
        &[],
    )));
    let r = w.continue_path(&mut s, PathLimits::default(), usize::MAX);
    let path = r.expect("ended").expect("a way");
    assert!(path.short && path.points.last().expect("end").x > 900.0);
}

/// The way ends at the navmesh nearest the goal among those the start's
/// group leads to, not at a nearer one nothing leads to.
#[test]
fn an_info_map_way_ends_within_the_starts_own_group() {
    let mut info = InfoMap::default();
    let here = gid(1000);
    for (id, x, links) in [
        (1, 0.0, vec![2]),
        (2, 1000.0, vec![1, 3]),
        (3, 2000.0, vec![2]),
        // Nearest the goal, on its own.
        (4, 9000.0, vec![]),
    ] {
        let links = links.into_iter().map(|l| (gid(l), false)).collect();
        info.insert(gid(id), here, Vec3::new(x, 0.0, 0.0), links);
    }
    let goal = Vec3::new(9000.0, 0.0, 0.0);
    let way = info.route(gid(1), goal).expect("a way in its group");
    assert_eq!(way.len(), 3, "{way:?}");
    assert_eq!(way[&gid(3)], (2, goal));
}
