//! Synthetic navmeshes: A*, the funnel, links between meshes, floors.

use std::collections::HashMap;
use std::sync::Arc;

use glam::Vec3;
use sky_ai::navmesh::{Edge, NavMeshData, NavTri, NavWorld, PathError, PathLimits, funnel};
use sky_loadorder::GlobalFormId;

fn gid(n: u32) -> GlobalFormId {
    GlobalFormId::new(0, n)
}

/// Fills the local edges of `tris` from shared vertex pairs.
fn connect(tris: &mut [NavTri]) {
    let mut by_edge: HashMap<(u32, u32), (usize, usize)> = HashMap::new();
    for (ti, t) in tris.iter().enumerate() {
        for e in 0..3 {
            let (a, b) = (t.vertices[e], t.vertices[(e + 1) % 3]);
            by_edge.insert((a.min(b), a.max(b)), (ti, e));
        }
    }
    let snapshot: Vec<NavTri> = tris.to_vec();
    for (ti, t) in tris.iter_mut().enumerate() {
        for e in 0..3 {
            let (a, b) = (snapshot[ti].vertices[e], snapshot[ti].vertices[(e + 1) % 3]);
            let key = (a.min(b), a.max(b));
            // The other triangle with this edge.
            let other = snapshot.iter().enumerate().find(|(oi, o)| {
                *oi != ti
                    && (0..3).any(|k| {
                        let (c, d) = (o.vertices[k], o.vertices[(k + 1) % 3]);
                        (c.min(d), c.max(d)) == key
                    })
            });
            t.edges[e] = other.map_or(Edge::None, |(oi, _)| Edge::Local(oi as u32));
        }
    }
    let _ = by_edge;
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
        id: gid(id),
        vertices,
        triangles,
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
