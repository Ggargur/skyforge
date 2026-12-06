//! Navmeshes loaded for pathfinding, and paths over them.
//!
//! A [`NavMeshData`] is one `NAVM` copied out of its record (built on a
//! worker, see [`NavMeshData::from_geometry`]); a [`NavWorld`] holds the
//! loaded ones, joins them through their edge links and answers:
//!
//! - [`NavWorld::locate`]: the triangle under a point (the one whose plane
//!   is nearest the point among those containing it in plan view, else the
//!   nearest triangle within [`LOCATE_REACH`]);
//! - [`NavWorld::find_path`]: A* over triangles, then string pulling
//!   ([`funnel`]) through the edges crossed, the turning points then
//!   moved [`CORNER_CLEARANCE`] off the corners they wrap;
//! - [`NavWorld::random_point`]: a point on the navmesh near a centre.
//!
//! # A*
//!
//! A node is a triangle entered through an edge; it stands at that edge's
//! midpoint (the start triangle at the start point). The cost of a step
//! is the distance between the two points, the heuristic the straight
//! distance to the goal, so the search is admissible on the midpoint
//! graph. The search gives up after [`PathLimits::max_nodes`] expansions,
//! which bounds its cost per request.
//!
//! Unverified (no public source describes the original's search): the
//! midpoint metric, no extra cost for water or non-preferred triangles,
//! and the expansion limit.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::sync::Arc;

use glam::{Vec2, Vec3};
use sky_loadorder::GlobalFormId;
use sky_records::FormRef;
use sky_records::navmesh::NavMeshGeometry;

use crate::rng::Rng;

/// Grid cell edge (game units) of the triangle lookup.
pub const LOCATE_CELL: f32 = 256.0;
/// How far (game units) [`NavWorld::locate`] looks for the nearest
/// triangle when no triangle lies under the point.
pub const LOCATE_REACH: f32 = 192.0;
/// How far above a triangle's plane (game units) a point may be and
/// still stand on it before a lower triangle is preferred: a capsule's
/// feet hover a little over the floor and the navmesh is only an
/// approximation of the collision.
pub const STAND_TOLERANCE: f32 = 96.0;
/// How far (game units) a path's turning points are kept from the corner
/// they wrap. TODO(unverified): about a capsule radius (22).
pub const CORNER_CLEARANCE: f32 = 24.0;

/// Where a triangle edge leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    /// A boundary.
    None,
    /// Another triangle of the same mesh.
    Local(u32),
    /// A triangle of another navmesh.
    Link { mesh: GlobalFormId, triangle: u32 },
}

/// A triangle of a [`NavMeshData`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NavTri {
    pub vertices: [u32; 3],
    /// Edge `i` joins vertex `i` and vertex `(i + 1) % 3`.
    pub edges: [Edge; 3],
    pub flags: u16,
}

/// One navmesh, owned.
#[derive(Debug, Clone, PartialEq)]
pub struct NavMeshData {
    pub id: GlobalFormId,
    pub vertices: Vec<Vec3>,
    pub triangles: Vec<NavTri>,
}

impl NavMeshData {
    /// Copies the geometry of the `NAVM` `id`; `resolve` turns the raw
    /// FormIDs of its edge links into global ones.
    pub fn from_geometry(
        id: GlobalFormId,
        g: &NavMeshGeometry<'_>,
        resolve: impl Fn(FormRef) -> Option<GlobalFormId>,
    ) -> NavMeshData {
        let vertices: Vec<Vec3> = g.vertices().map(Vec3::from).collect();
        let triangles = g
            .triangles()
            .map(|t| {
                let edge = |i: usize| -> Edge {
                    let e = t.edges[i];
                    if e < 0 {
                        return Edge::None;
                    }
                    if !t.edge_is_link(i) {
                        return Edge::Local(e as u32);
                    }
                    match g.edge_link(e as usize) {
                        Some(l) if l.triangle >= 0 => match resolve(l.navmesh) {
                            Some(mesh) => Edge::Link {
                                mesh,
                                triangle: l.triangle as u32,
                            },
                            None => Edge::None,
                        },
                        _ => Edge::None,
                    }
                };
                NavTri {
                    vertices: t.vertices.map(|v| v.max(0) as u32),
                    edges: [edge(0), edge(1), edge(2)],
                    flags: t.flags,
                }
            })
            .collect();
        NavMeshData {
            id,
            vertices,
            triangles,
        }
    }

    fn corners(&self, t: &NavTri) -> Option<[Vec3; 3]> {
        Some([
            *self.vertices.get(t.vertices[0] as usize)?,
            *self.vertices.get(t.vertices[1] as usize)?,
            *self.vertices.get(t.vertices[2] as usize)?,
        ])
    }
}

/// A triangle of a loaded mesh: the mesh's slot in the [`NavWorld`] and
/// the triangle index.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TriRef {
    pub slot: u32,
    pub tri: u32,
}

/// Limits of one path search.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathLimits {
    /// Triangles expanded before giving up.
    pub max_nodes: usize,
}

impl Default for PathLimits {
    fn default() -> Self {
        PathLimits { max_nodes: 30_000 }
    }
}

/// A path: the corners to walk through, the last one the goal.
#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    pub points: Vec<Vec3>,
    /// Triangles crossed.
    pub triangles: usize,
    /// Triangles expanded by the search.
    pub expanded: usize,
}

impl Path {
    /// Length along the corners from `from`.
    pub fn length(&self, from: Vec3) -> f32 {
        let mut prev = from;
        let mut l = 0.0;
        for p in &self.points {
            l += prev.distance(*p);
            prev = *p;
        }
        l
    }
}

/// Why no path was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathError {
    /// The start is not on a loaded navmesh.
    NoStart,
    /// The goal is not on a loaded navmesh.
    NoGoal,
    /// Every reachable triangle was searched.
    Unreachable { expanded: usize },
    /// [`PathLimits::max_nodes`] reached.
    TooFar { expanded: usize },
}

/// The loaded navmeshes. See the module docs.
#[derive(Debug, Default)]
pub struct NavWorld {
    slots: Vec<Option<Arc<NavMeshData>>>,
    by_id: HashMap<GlobalFormId, u32>,
    grid: HashMap<(i32, i32), Vec<TriRef>>,
    free: Vec<u32>,
}

fn cell_of(p: Vec2) -> (i32, i32) {
    (
        (p.x / LOCATE_CELL).floor() as i32,
        (p.y / LOCATE_CELL).floor() as i32,
    )
}

/// `cross(a, b)` of plan-view vectors: positive when `b` is
/// counter-clockwise of `a`.
fn cross(a: Vec2, b: Vec2) -> f32 {
    a.x * b.y - a.y * b.x
}

/// Barycentric coordinates of `p` in the plan-view triangle `t`, `None`
/// for a degenerate triangle.
fn barycentric(t: &[Vec3; 3], p: Vec2) -> Option<[f32; 3]> {
    let (a, b, c) = (t[0].truncate(), t[1].truncate(), t[2].truncate());
    let d = cross(b - a, c - a);
    if d.abs() < 1e-6 {
        return None;
    }
    let u = cross(b - p, c - p) / d;
    let v = cross(c - p, a - p) / d;
    Some([u, v, 1.0 - u - v])
}

/// The closest point of segment `a`-`b` to `p` in plan view (with the
/// segment's height there).
fn closest_on_segment(a: Vec3, b: Vec3, p: Vec2) -> Vec3 {
    let ab = (b - a).truncate();
    let len2 = ab.length_squared();
    let t = if len2 > 0.0 {
        ((p - a.truncate()).dot(ab) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    a.lerp(b, t)
}

impl NavWorld {
    pub fn new() -> NavWorld {
        NavWorld::default()
    }

    /// Loaded meshes.
    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    pub fn contains(&self, id: GlobalFormId) -> bool {
        self.by_id.contains_key(&id)
    }

    /// Triangles loaded.
    pub fn triangle_count(&self) -> usize {
        self.slots.iter().flatten().map(|m| m.triangles.len()).sum()
    }

    /// Adds (or replaces) a mesh.
    pub fn add(&mut self, mesh: Arc<NavMeshData>) {
        self.remove(mesh.id);
        let slot = match self.free.pop() {
            Some(s) => s,
            None => {
                self.slots.push(None);
                (self.slots.len() - 1) as u32
            }
        };
        for (i, t) in mesh.triangles.iter().enumerate() {
            let Some(c) = mesh.corners(t) else {
                continue;
            };
            let lo = c[0].truncate().min(c[1].truncate()).min(c[2].truncate());
            let hi = c[0].truncate().max(c[1].truncate()).max(c[2].truncate());
            let (x0, y0) = cell_of(lo);
            let (x1, y1) = cell_of(hi);
            for x in x0..=x1 {
                for y in y0..=y1 {
                    self.grid.entry((x, y)).or_default().push(TriRef {
                        slot,
                        tri: i as u32,
                    });
                }
            }
        }
        self.by_id.insert(mesh.id, slot);
        if let Some(s) = self.slots.get_mut(slot as usize) {
            *s = Some(mesh);
        }
    }

    /// Removes a mesh; does nothing when it is not loaded.
    pub fn remove(&mut self, id: GlobalFormId) {
        let Some(slot) = self.by_id.remove(&id) else {
            return;
        };
        if let Some(s) = self.slots.get_mut(slot as usize) {
            *s = None;
        }
        self.grid.retain(|_, v| {
            v.retain(|t| t.slot != slot);
            !v.is_empty()
        });
        self.free.push(slot);
    }

    fn mesh(&self, slot: u32) -> Option<&NavMeshData> {
        self.slots.get(slot as usize)?.as_deref()
    }

    fn tri(&self, t: TriRef) -> Option<(&NavMeshData, &NavTri)> {
        let m = self.mesh(t.slot)?;
        Some((m, m.triangles.get(t.tri as usize)?))
    }

    /// The three corners of a triangle.
    pub fn corners(&self, t: TriRef) -> Option<[Vec3; 3]> {
        let (m, tri) = self.tri(t)?;
        m.corners(tri)
    }

    /// The navmesh a triangle belongs to.
    pub fn mesh_id(&self, t: TriRef) -> Option<GlobalFormId> {
        self.mesh(t.slot).map(|m| m.id)
    }

    /// The flags of a triangle.
    pub fn flags(&self, t: TriRef) -> Option<u16> {
        self.tri(t).map(|(_, tri)| tri.flags)
    }

    /// The triangle across edge `i` of `t`, when loaded.
    pub fn neighbour(&self, t: TriRef, i: usize) -> Option<TriRef> {
        let (_, tri) = self.tri(t)?;
        let n = match *tri.edges.get(i)? {
            Edge::None => return None,
            Edge::Local(n) => TriRef {
                slot: t.slot,
                tri: n,
            },
            Edge::Link { mesh, triangle } => TriRef {
                slot: *self.by_id.get(&mesh)?,
                tri: triangle,
            },
        };
        self.tri(n).map(|_| n)
    }

    /// The edge `(a, b)` of `t` that leads to `next`.
    fn portal(&self, t: TriRef, next: TriRef) -> Option<(Vec3, Vec3)> {
        let c = self.corners(t)?;
        (0..3)
            .find(|&i| self.neighbour(t, i) == Some(next))
            .map(|i| (c[i], c[(i + 1) % 3]))
    }

    /// The height of triangle `t`'s plane at `p` (plan view).
    pub fn height_on(&self, t: TriRef, p: Vec2) -> Option<f32> {
        let c = self.corners(t)?;
        let b = barycentric(&c, p)?;
        Some(c[0].z * b[0] + c[1].z * b[1] + c[2].z * b[2])
    }

    /// The triangle under `p` and the point on it (see the module docs).
    pub fn locate(&self, p: Vec3) -> Option<(TriRef, Vec3)> {
        let q = p.truncate();
        let mut best: Option<(f32, TriRef, Vec3)> = None;
        let consider = |best: &mut Option<(f32, TriRef, Vec3)>, score: f32, t, at| {
            if best.is_none_or(|(s, _, _)| score < s) {
                *best = Some((score, t, at));
            }
        };
        if let Some(list) = self.grid.get(&cell_of(q)) {
            for &t in list {
                let Some(c) = self.corners(t) else { continue };
                let Some(b) = barycentric(&c, q) else {
                    continue;
                };
                if b.iter().any(|&w| w < -1e-4) {
                    continue;
                }
                let z = c[0].z * b[0] + c[1].z * b[1] + c[2].z * b[2];
                // Prefer the floor under the feet over one overhead.
                let above = p.z - z;
                let score = if above >= -STAND_TOLERANCE {
                    above.abs()
                } else {
                    1e6 + above.abs()
                };
                consider(&mut best, score, t, Vec3::new(q.x, q.y, z));
            }
        }
        if let Some((s, t, at)) = best
            && s < 1e6
        {
            return Some((t, at));
        }
        // Nothing under the point: the nearest edge point around it.
        let r = (LOCATE_REACH / LOCATE_CELL).ceil() as i32;
        let (cx, cy) = cell_of(q);
        let mut near: Option<(f32, TriRef, Vec3)> = best;
        for x in cx - r..=cx + r {
            for y in cy - r..=cy + r {
                let Some(list) = self.grid.get(&(x, y)) else {
                    continue;
                };
                for &t in list {
                    let Some(c) = self.corners(t) else { continue };
                    for i in 0..3 {
                        let at = closest_on_segment(c[i], c[(i + 1) % 3], q);
                        let d = at.distance(p);
                        if d <= LOCATE_REACH {
                            consider(&mut near, d, t, at);
                        }
                    }
                }
            }
        }
        near.map(|(_, t, at)| (t, at))
    }

    /// A shortest path from `from` to `to` (see the module docs).
    pub fn find_path(&self, from: Vec3, to: Vec3, limits: PathLimits) -> Result<Path, PathError> {
        let (start, from) = self.locate(from).ok_or(PathError::NoStart)?;
        let (goal, to) = self.locate(to).ok_or(PathError::NoGoal)?;
        let tris = self.search(start, from, goal, to, limits)?;
        let expanded = tris.1;
        let tris = tris.0;
        let mut portals = Vec::with_capacity(tris.len() + 1);
        portals.push((from, from));
        for w in tris.windows(2) {
            let (a, b) = self
                .portal(w[0], w[1])
                .ok_or(PathError::Unreachable { expanded })?;
            let c = self
                .corners(w[0])
                .ok_or(PathError::Unreachable { expanded })?;
            let centre = (c[0] + c[1] + c[2]) / 3.0;
            // Seen from inside the triangle, the left end is the one
            // counter-clockwise of the other.
            // A start lying on the edge is already past it.
            let on = |p: Vec3| {
                closest_on_segment(a, b, p.truncate())
                    .truncate()
                    .distance(p.truncate())
                    < 1e-3
            };
            if portals.len() == 1 && on(from) {
                continue;
            }
            if cross((a - centre).truncate(), (b - centre).truncate()) > 0.0 {
                portals.push((b, a));
            } else {
                portals.push((a, b));
            }
        }
        portals.push((to, to));
        let mut points = funnel(&portals);
        self.clear_corners(&mut points);
        Ok(Path {
            points,
            triangles: tris.len(),
            expanded,
        })
    }

    /// Moves each turning point of a pulled string [`CORNER_CLEARANCE`]
    /// away from the corner it wraps (along the outside of the turn), when
    /// the moved point is still on the navmesh at the same height, so
    /// walkers do not graze walls and leave the navmesh.
    fn clear_corners(&self, points: &mut [Vec3]) {
        for i in 1..points.len().saturating_sub(1) {
            let (a, c, b) = (points[i - 1], points[i], points[i + 1]);
            let d1 = (c - a).truncate().normalize_or_zero();
            let d2 = (b - c).truncate().normalize_or_zero();
            // Nearly straight on: nothing to wrap.
            if (d1 - d2).length() < 0.05 {
                continue;
            }
            let out = (d1 - d2).normalize_or_zero();
            let moved = c + (out * CORNER_CLEARANCE).extend(0.0);
            if let Some((t, p)) = self.locate(moved + Vec3::Z * 32.0)
                && p.truncate().distance(moved.truncate()) < 1.0
                && let Some(z) = self.height_on(t, moved.truncate())
                && (z - c.z).abs() <= STAND_TOLERANCE
            {
                points[i] = Vec3::new(moved.x, moved.y, z);
            }
        }
    }

    /// A* over triangles: the triangles from `start` to `goal` and the
    /// number expanded.
    fn search(
        &self,
        start: TriRef,
        from: Vec3,
        goal: TriRef,
        to: Vec3,
        limits: PathLimits,
    ) -> Result<(Vec<TriRef>, usize), PathError> {
        if start == goal {
            return Ok((vec![start], 1));
        }
        // Per triangle: best cost, its point, the triangle it came from.
        let mut best: HashMap<TriRef, (f32, Vec3, Option<TriRef>)> = HashMap::new();
        let mut open: BinaryHeap<Reverse<(u32, TriRef)>> = BinaryHeap::new();
        best.insert(start, (0.0, from, None));
        open.push(Reverse((from.distance(to).to_bits(), start)));
        let mut expanded = 0usize;
        let mut closed: std::collections::HashSet<TriRef> = std::collections::HashSet::new();
        while let Some(Reverse((_, t))) = open.pop() {
            if t == goal {
                let mut out = vec![t];
                let mut at = t;
                while let Some(&(_, _, Some(prev))) = best.get(&at) {
                    out.push(prev);
                    at = prev;
                }
                out.reverse();
                return Ok((out, expanded));
            }
            if !closed.insert(t) {
                continue;
            }
            expanded += 1;
            if expanded > limits.max_nodes {
                return Err(PathError::TooFar { expanded });
            }
            let Some(&(g, p, _)) = best.get(&t) else {
                continue;
            };
            let Some(c) = self.corners(t) else { continue };
            for i in 0..3 {
                let Some(n) = self.neighbour(t, i) else {
                    continue;
                };
                let mid = if n == goal {
                    to
                } else {
                    entry_point(c[i], c[(i + 1) % 3], p, to)
                };
                let ng = g + p.distance(mid);
                if best.get(&n).is_some_and(|&(bg, _, _)| bg <= ng) {
                    continue;
                }
                best.insert(n, (ng, mid, Some(t)));
                let f = ng + mid.distance(to);
                open.push(Reverse((f.to_bits(), n)));
            }
        }
        Err(PathError::Unreachable { expanded })
    }

    /// A point on the navmesh within `radius` (plan view) of `centre`,
    /// `None` when no triangle is near. Not checked for reachability.
    pub fn random_point(&self, centre: Vec3, radius: f32, rng: &mut Rng) -> Option<Vec3> {
        let q = centre.truncate();
        let r = radius.max(1.0);
        let (x0, y0) = cell_of(q - Vec2::splat(r));
        let (x1, y1) = cell_of(q + Vec2::splat(r));
        let mut candidates: Vec<TriRef> = Vec::new();
        for x in x0..=x1 {
            for y in y0..=y1 {
                if let Some(list) = self.grid.get(&(x, y)) {
                    candidates.extend(list.iter().copied());
                }
            }
        }
        candidates.sort_unstable();
        candidates.dedup();
        // Keep the triangles near the centre's floor and within reach.
        candidates.retain(|&t| {
            self.corners(t).is_some_and(|c| {
                let lo = c.iter().map(|v| v.z).fold(f32::MAX, f32::min);
                let hi = c.iter().map(|v| v.z).fold(f32::MIN, f32::max);
                let mid = ((c[0] + c[1] + c[2]) / 3.0).truncate();
                centre.z + 256.0 >= lo && centre.z - 256.0 <= hi && mid.distance(q) <= r
            })
        });
        if candidates.is_empty() {
            return None;
        }
        for _ in 0..32 {
            let t = candidates[rng.below(candidates.len() as u32) as usize];
            let Some(c) = self.corners(t) else { continue };
            let (mut u, mut v) = (rng.unit(), rng.unit());
            if u + v > 1.0 {
                (u, v) = (1.0 - u, 1.0 - v);
            }
            let p = c[0] + (c[1] - c[0]) * u + (c[2] - c[0]) * v;
            if p.truncate().distance(q) <= r {
                return Some(p);
            }
        }
        None
    }
}

/// Where a search enters edge `a`-`b` coming from `p` toward `goal`: where
/// the straight line crosses the edge, else the end of the edge that makes
/// the shorter detour.
fn entry_point(a: Vec3, b: Vec3, p: Vec3, goal: Vec3) -> Vec3 {
    let (a2, b2, p2, g2) = (a.truncate(), b.truncate(), p.truncate(), goal.truncate());
    let e = b2 - a2;
    let d = g2 - p2;
    let den = cross(d, e);
    if den.abs() > 1e-6 {
        let t = cross(a2 - p2, d) / den;
        if (0.0..=1.0).contains(&t) {
            return a.lerp(b, t);
        }
    }
    let via = |q: Vec3| p.distance(q) + q.distance(goal);
    if via(a) <= via(b) { a } else { b }
}

/// String pulling through `portals` (`(left, right)` pairs, the first and
/// last degenerate at the start and the goal): the corners of the
/// shortest path in plan view, the start left out, the goal last.
pub fn funnel(portals: &[(Vec3, Vec3)]) -> Vec<Vec3> {
    let mut out = Vec::new();
    let Some(&(start, _)) = portals.first() else {
        return out;
    };
    let (mut apex, mut left, mut right) = (start, start, start);
    let (mut left_i, mut right_i) = (0usize, 0usize);
    let mut i = 1;
    let flat = |v: Vec3| v.truncate();
    // Whether `b` (seen from the apex) is still on its side of `a`:
    // clockwise of it for a right point, counter-clockwise for a left
    // one. Opposite directions (a funnel opened to 180°, the start on an
    // edge) count as inside.
    let opposite = |a: Vec2, b: Vec2| cross(a, b).abs() < 1e-3 && a.dot(b) < 0.0;
    let cw = |a: Vec2, b: Vec2| cross(a, b) < 0.0 || opposite(a, b);
    let ccw = |a: Vec2, b: Vec2| cross(a, b) > 0.0 || opposite(a, b);
    while i < portals.len() {
        let (pl, pr) = portals[i];
        // Tighten the right side.
        if cross(flat(right - apex), flat(pr - apex)) >= 0.0 {
            if apex == right || cw(flat(left - apex), flat(pr - apex)) {
                right = pr;
                right_i = i;
            } else {
                // The right side crossed the left: the left is a corner.
                apex = left;
                let apex_i = left_i;
                out.push(apex);
                (left, right) = (apex, apex);
                (left_i, right_i) = (apex_i, apex_i);
                i = apex_i + 1;
                continue;
            }
        }
        // Tighten the left side.
        if cross(flat(left - apex), flat(pl - apex)) <= 0.0 {
            if apex == left || ccw(flat(right - apex), flat(pl - apex)) {
                left = pl;
                left_i = i;
            } else {
                apex = right;
                let apex_i = right_i;
                out.push(apex);
                (left, right) = (apex, apex);
                (left_i, right_i) = (apex_i, apex_i);
                i = apex_i + 1;
                continue;
            }
        }
        i += 1;
    }
    if let Some(&(goal, _)) = portals.last()
        && out.last() != Some(&goal)
    {
        out.push(goal);
    }
    // Drop corners the path goes straight through.
    let mut kept: Vec<Vec3> = Vec::with_capacity(out.len());
    let mut prev = start;
    for (k, &p) in out.iter().enumerate() {
        if let Some(&next) = out.get(k + 1) {
            let (a, b) = (flat(p - prev), flat(next - p));
            if cross(a, b).abs() <= 1e-4 * a.length() * b.length() && a.dot(b) > 0.0 {
                continue;
            }
        }
        kept.push(p);
        prev = p;
    }
    kept
}
