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
//!   moved [`CORNER_CLEARANCE`] off the corners they wrap. A drop-down edge
//!   is crossed one way only, from the upper triangle: the path goes to
//!   the middle of the upper edge and on to the middle of the lower one (a
//!   [`Path::landings`] point);
//! - [`NavWorld::random_point`]: a point on the navmesh near a centre.
//!
//! # Seams
//!
//! Two navmeshes of one interior are also joined where their outer edges
//! lie along each other without an edge link: same line, same height, a
//! triangle on each side. The Creation Kit links only edges whose ends
//! match ("Category:Navmesh", "Finalizing Navmesh"), so a stair whose
//! foot is cut finer than the floor it meets has none (Warmaidens'). The
//! five masters have 61 interiors with such pieces (test cells aside).
//! TODO(unverified): how the original walks between them.
//!
//! # A*
//!
//! A node is a triangle entered through an edge; it stands at that edge's
//! midpoint (the start triangle at the start point). The cost of a step
//! is the distance between the two points, the heuristic the straight
//! distance to the goal, so the search is admissible on the midpoint
//! graph. The search gives up after [`PathLimits::max_nodes`] expansions,
//! which bounds its cost per request. [`NavWorld::begin_path`] and
//! [`NavWorld::continue_path`] run it a slice of expansions at a time, so
//! a caller can spread a long search over frames; [`NavWorld::find_path`]
//! runs it in one go. String pulling costs about one step per triangle
//! crossed, so a slice whose search ends too late to also pull within its
//! budget leaves the pull to the next slice ([`PathSearch::work`] counts
//! both).
//!
//! A step onto a triangle marked preferred (the roads) costs
//! [`PREFERRED_COST`] of its length, so a walk keeps to the road where that
//! is not much longer (CK wiki "Category:Navmesh", Preferred Pathing: such
//! triangles have a lower cost). With such a mesh loaded the distance left
//! is estimated at that cost too, so the search finds the road; with none
//! (most interiors) it is as it would be without the rule.
//!
//! Unverified (no public source describes the original's search): the
//! midpoint metric, how much less a preferred triangle costs, no extra
//! cost for water, and the expansion limit.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::sync::{Arc, OnceLock};

use glam::{Vec2, Vec3};
use sky_loadorder::GlobalFormId;
use sky_records::FormRef;
use sky_records::navmesh::{NavMeshGeometry, TRI_PREFERRED};

use crate::infomap::InfoMap;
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
/// Most lookup cells one triangle may cover (a 32 × 32 block, 8192 units
/// across, more than a whole exterior cell); a triangle past this (broken
/// or hostile data) is not indexed, so loading stays linear in the
/// triangle count.
pub const MAX_TRIANGLE_CELLS: i64 = 1024;
/// Widest radius (game units) [`NavWorld::random_point`] scans.
pub const MAX_SEARCH_RADIUS: f32 = 8192.0;
/// Edge link kind of an ordinary walkable link between navmeshes. The
/// kinds are named by xEdit's `wbNavmeshEdgeLinkEnum` ("Portal", "Ledge
/// Up", "Ledge Down").
pub const LINK_WALK: u32 = 0;
/// The lower side of a drop-down edge: the linked triangle is above. No
/// path climbs it.
pub const LINK_LEDGE_UP: u32 = 1;
/// The upper side of a drop-down edge: an actor may jump down to the linked
/// triangle (Creation Kit wiki, "Category:Navmesh", "Dropdowns").
pub const LINK_LEDGE_DOWN: u32 = 2;

/// How far (game units) two outer edges may lie apart in plan view and
/// still be a seam. TODO(unverified): the port's own, as are the next two.
const SEAM_OFF: f32 = 2.0;
/// How far apart in height a seam's two sides may be.
const SEAM_STEP: f32 = 8.0;
/// The shortest stretch two edges must share: wider than an actor's radius.
const SEAM_MIN: f32 = 32.0;
/// Most triangles looked up and pairs of edges compared as one mesh is
/// added, and most seams of one triangle: hostile data gets fewer seams, not
/// a long frame.
const MAX_SEAM_TESTS: usize = 1 << 21;
const MAX_SEAMS: usize = 8;

/// A way out of a triangle along part of its edge `a`-`b`.
#[derive(Debug, Clone, Copy)]
struct Seam {
    to: TriRef,
    a: Vec3,
    b: Vec3,
}

/// The stretch of edge `a`-`b` (of a triangle whose third corner is `a3`)
/// that edge `c`-`d` (third corner `c3`) lies along from the other side.
fn seam([a, b, a3]: [Vec3; 3], [c, d, c3]: [Vec3; 3]) -> Option<(Vec3, Vec3)> {
    let ab = (b - a).truncate();
    let length = ab.length();
    let u = ab.try_normalize()?;
    let side = |p: Vec3| cross(u, (p - a).truncate());
    if side(c).abs() > SEAM_OFF || side(d).abs() > SEAM_OFF || side(a3) * side(c3) >= 0.0 {
        return None;
    }
    let along = |p: Vec3| u.dot((p - a).truncate());
    let (tc, td) = (along(c), along(d));
    let (lo, hi) = (tc.min(td).max(0.0), tc.max(td).min(length));
    if hi - lo < SEAM_MIN {
        return None;
    }
    let level = |t: f32| {
        let on_cd = c.z + (d.z - c.z) * (t - tc) / (td - tc);
        (a.z + (b.z - a.z) * t / length - on_cd).abs() <= SEAM_STEP
    };
    (level(lo) && level(hi)).then(|| (a.lerp(b, lo / length), a.lerp(b, hi / length)))
}

/// Why a navmesh was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavMeshError {
    /// A vertex with a NaN or infinite coordinate.
    NonFinite { vertex: usize },
}

impl std::fmt::Display for NavMeshError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            NavMeshError::NonFinite { vertex } => write!(f, "vertex {vertex} is not finite"),
        }
    }
}

impl std::error::Error for NavMeshError {}

/// Where a triangle edge leads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    /// A boundary.
    None,
    /// Another triangle of the same mesh.
    Local(u32),
    /// A triangle of another navmesh.
    Link { mesh: GlobalFormId, triangle: u32 },
    /// Down a ledge to a triangle of another navmesh.
    Drop { mesh: GlobalFormId, triangle: u32 },
    /// The foot of a ledge: the triangle above, which no path goes to.
    Climb { mesh: GlobalFormId, triangle: u32 },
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
    /// Door triangles (`NVNM` door list): the triangle in front of each
    /// (load) door and the door reference.
    pub doors: Vec<(u32, GlobalFormId)>,
    /// The interior cell it is in, `None` outside: meshes of one interior
    /// are joined along seams (see the module docs).
    pub room: Option<GlobalFormId>,
}

impl NavMeshData {
    /// Copies the geometry of the `NAVM` `id`; `resolve` turns the raw
    /// FormIDs of its edge links into global ones. Links of kinds other
    /// than the three named above become boundaries. A mesh with a non-finite
    /// vertex is refused.
    pub fn from_geometry(
        id: GlobalFormId,
        g: &NavMeshGeometry<'_>,
        resolve: impl Fn(FormRef) -> Option<GlobalFormId>,
    ) -> Result<NavMeshData, NavMeshError> {
        let vertices: Vec<Vec3> = g.vertices().map(Vec3::from).collect();
        if let Some(vertex) = vertices.iter().position(|v| !v.is_finite()) {
            return Err(NavMeshError::NonFinite { vertex });
        }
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
                        Some(l) if l.triangle >= 0 => {
                            let Some(mesh) = resolve(l.navmesh) else {
                                return Edge::None;
                            };
                            let triangle = l.triangle as u32;
                            match l.kind {
                                LINK_WALK => Edge::Link { mesh, triangle },
                                LINK_LEDGE_DOWN => Edge::Drop { mesh, triangle },
                                LINK_LEDGE_UP => Edge::Climb { mesh, triangle },
                                _ => Edge::None,
                            }
                        }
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
        let doors = g
            .door_triangles()
            .filter(|d| d.triangle >= 0)
            .filter_map(|d| Some((d.triangle as u32, resolve(d.door)?)))
            .collect();
        Ok(NavMeshData {
            id,
            room: g.cell.cell.and_then(&resolve),
            vertices,
            triangles,
            doors,
        })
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

/// What a preferred triangle costs, of its length. TODO(unverified): no
/// public source gives the figure.
pub const PREFERRED_COST: f32 = 0.5;

/// A way short of a goal must end this much nearer it than it starts, plan
/// view. TODO(unverified): the port's own.
const NEARER: f32 = 64.0;

/// A path: the corners to walk through, the last one the goal (of a path
/// [`Path::short`] of it, the nearest the mesh leads).
#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    pub points: Vec<Vec3>,
    /// Triangles crossed.
    pub triangles: usize,
    /// Triangles expanded by the search.
    pub expanded: usize,
    /// The indices into `points` of where a jump down a ledge lands, the
    /// point before each being where it is jumped from. In rising order.
    pub landings: Vec<usize>,
    /// It ends short of a goal off the loaded mesh
    /// ([`NavWorld::begin_path_toward`]): at its end, ask again.
    pub short: bool,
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

/// The triangles from the search's start to `t`, which it reached.
fn way_back(s: &PathSearch, t: TriRef) -> Vec<TriRef> {
    let mut out = vec![t];
    let mut at = t;
    while let Some(&(_, _, Some(prev))) = s.best.get(&at) {
        out.push(prev);
        at = prev;
    }
    out.reverse();
    out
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

/// A path search in progress: begun by [`NavWorld::begin_path`] and run
/// a slice at a time by [`NavWorld::continue_path`], so a far or hopeless
/// goal costs a bounded amount per frame.
#[derive(Debug, Clone)]
pub struct PathSearch {
    from: Vec3,
    to: Vec3,
    start: TriRef,
    /// None for a search toward a goal off the mesh.
    goal: Option<TriRef>,
    /// Then the way there by the info map ([`InfoMap::route`]), if it
    /// knows one, and the best triangle reached: how far along that way,
    /// how near its next place (with no way, the goal).
    route: HashMap<GlobalFormId, (u32, Vec3)>,
    furthest: Option<(u32, f32, TriRef)>,
    /// Per triangle: best cost, its point, the triangle it came from.
    best: HashMap<TriRef, (f32, Vec3, Option<TriRef>)>,
    open: BinaryHeap<Reverse<(u32, TriRef)>>,
    closed: std::collections::HashSet<TriRef>,
    expanded: usize,
    /// Triangles crossed by the path pulled (0 until then).
    pulled: usize,
    /// The triangles found by a finished search, waiting to be pulled.
    found: Option<Vec<TriRef>>,
    generation: u64,
    middle: bool,
    /// What a unit of the distance left is reckoned to cost: the least a
    /// unit of path can, [`PREFERRED_COST`] where roads are loaded.
    per_unit: f32,
}

impl PathSearch {
    /// Whether it goes toward a goal off the mesh
    /// ([`NavWorld::begin_path_toward`]).
    pub(crate) fn is_toward(&self) -> bool {
        self.goal.is_none()
    }

    /// Triangles expanded so far.
    pub fn expanded(&self) -> usize {
        self.expanded
    }

    /// Work done so far: triangles expanded plus triangles string-pulled.
    pub fn work(&self) -> usize {
        self.expanded + self.pulled
    }

    /// Makes the path go through the middle of each edge crossed rather
    /// than pull it tight round the corners: for a walker that got stuck
    /// on what stands at a corner beyond the navmesh.
    pub fn keep_to_the_middle(&mut self) {
        self.middle = true;
    }

    /// The located goal point.
    pub fn goal(&self) -> Vec3 {
        self.to
    }
}

/// The loaded navmeshes. See the module docs.
#[derive(Debug, Default)]
pub struct NavWorld {
    slots: Vec<Option<Arc<NavMeshData>>>,
    by_id: HashMap<GlobalFormId, u32>,
    grid: HashMap<(i32, i32), Vec<TriRef>>,
    /// The lookup cells each slot's triangles are in, so unloading a mesh
    /// costs as much as the mesh.
    slot_cells: Vec<Vec<(i32, i32)>>,
    free: Vec<u32>,
    /// Bumped by every add and remove: a [`PathSearch`] begun on another
    /// generation starts over.
    generation: u64,
    /// Door reference → its door triangles (slot, triangle).
    doors: HashMap<GlobalFormId, Vec<TriRef>>,
    /// The ways out of a triangle across a seam.
    seams: HashMap<TriRef, Vec<Seam>>,
    /// More meshes of the cells around are still being read: a way not
    /// found now may be there in a moment.
    pub reading: bool,
    /// Loaded meshes with a preferred triangle.
    roads: usize,
    /// What leads where beyond the loaded meshes, once it is read.
    info: Arc<OnceLock<InfoMap>>,
}

/// Whether `mesh` has a triangle marked preferred.
fn has_road(mesh: &NavMeshData) -> bool {
    mesh.triangles.iter().any(|t| t.flags & TRI_PREFERRED != 0)
}

fn cell_of(p: Vec2) -> (i32, i32) {
    (
        (p.x / LOCATE_CELL).floor() as i32,
        (p.y / LOCATE_CELL).floor() as i32,
    )
}

/// The lookup cells a triangle's plan-view bounds cover, `None` when the
/// triangle is not finite, degenerate, or covers more than
/// [`MAX_TRIANGLE_CELLS`].
fn triangle_cells(c: &[Vec3; 3]) -> Option<((i32, i32), (i32, i32))> {
    if !c.iter().all(|v| v.is_finite()) || barycentric(c, c[0].truncate()).is_none() {
        return None;
    }
    let lo = c[0].truncate().min(c[1].truncate()).min(c[2].truncate()) / LOCATE_CELL;
    let hi = c[0].truncate().max(c[1].truncate()).max(c[2].truncate()) / LOCATE_CELL;
    let (lo, hi) = (lo.floor(), hi.floor());
    let span =
        (f64::from(hi.x) - f64::from(lo.x) + 1.0) * (f64::from(hi.y) - f64::from(lo.y) + 1.0);
    let limit = i32::MAX as f32;
    if span > MAX_TRIANGLE_CELLS as f64
        || lo.abs().max_element() >= limit
        || hi.abs().max_element() >= limit
    {
        return None;
    }
    Some(((lo.x as i32, lo.y as i32), (hi.x as i32, hi.y as i32)))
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

    /// Adds (or replaces) a mesh. Triangles that are not finite,
    /// degenerate, or cover more than [`MAX_TRIANGLE_CELLS`] lookup cells
    /// are left out of the lookup (paths may still cross them), so the
    /// cost is linear in the triangle count.
    pub fn add(&mut self, mesh: Arc<NavMeshData>) {
        self.remove(mesh.id);
        self.generation += 1;
        self.roads += usize::from(has_road(&mesh));
        let slot = match self.free.pop() {
            Some(s) => s,
            None => {
                self.slots.push(None);
                self.slot_cells.push(Vec::new());
                (self.slots.len() - 1) as u32
            }
        };
        let mut cells = std::collections::HashSet::new();
        for (i, t) in mesh.triangles.iter().enumerate() {
            let Some(((x0, y0), (x1, y1))) = mesh.corners(t).as_ref().and_then(triangle_cells)
            else {
                continue;
            };
            for x in x0..=x1 {
                for y in y0..=y1 {
                    cells.insert((x, y));
                    self.grid.entry((x, y)).or_default().push(TriRef {
                        slot,
                        tri: i as u32,
                    });
                }
            }
        }
        if let Some(c) = self.slot_cells.get_mut(slot as usize) {
            *c = cells.into_iter().collect();
        }
        self.by_id.insert(mesh.id, slot);
        for &(tri, door) in &mesh.doors {
            if (tri as usize) < mesh.triangles.len() {
                self.doors
                    .entry(door)
                    .or_default()
                    .push(TriRef { slot, tri });
            }
        }
        if let Some(s) = self.slots.get_mut(slot as usize) {
            *s = Some(mesh);
        }
        self.join_seams(slot);
    }

    /// Joins the mesh in `slot` to the others of its interior.
    fn join_seams(&mut self, slot: u32) {
        let Some(mesh) = self.slots.get(slot as usize).and_then(Clone::clone) else {
            return;
        };
        let Some(room) = mesh.room else { return };
        // A triangle's edge `i` with its third corner.
        let edge = |c: [Vec3; 3], i: usize| [c[i], c[(i + 1) % 3], c[(i + 2) % 3]];
        let mut tests = 0;
        let mut found = Vec::new();
        'mesh: for (tri, t) in mesh.triangles.iter().enumerate() {
            let Some(c) = mesh.corners(t) else { continue };
            let here = TriRef {
                slot,
                tri: tri as u32,
            };
            for i in (0..3).filter(|&i| t.edges[i] == Edge::None) {
                let (a, b) = (c[i], c[(i + 1) % 3]);
                let Some(((x0, y0), (x1, y1))) = triangle_cells(&c) else {
                    continue;
                };
                let mut near: Vec<TriRef> = Vec::new();
                for x in x0..=x1 {
                    for y in y0..=y1 {
                        let Some(list) = self.grid.get(&(x, y)) else {
                            continue;
                        };
                        tests += list.len();
                        if tests > MAX_SEAM_TESTS {
                            break 'mesh;
                        }
                        near.extend(list.iter().filter(|n| n.slot != slot));
                    }
                }
                near.sort_unstable();
                near.dedup();
                for there in near {
                    let Some((other, o)) = self.tri(there) else {
                        continue;
                    };
                    let Some(d) = other.corners(o).filter(|_| other.room == Some(room)) else {
                        continue;
                    };
                    for j in (0..3).filter(|&j| o.edges[j] == Edge::None) {
                        tests += 1;
                        if tests > MAX_SEAM_TESTS {
                            break 'mesh;
                        }
                        let Some((p, q)) = seam(edge(c, i), edge(d, j)) else {
                            continue;
                        };
                        // The same stretch, on the other triangle's edge.
                        let back = seam(edge(d, j), [a, b, c[(i + 2) % 3]]);
                        let Some((r, s)) = back else { continue };
                        found.push((
                            here,
                            Seam {
                                to: there,
                                a: p,
                                b: q,
                            },
                        ));
                        found.push((
                            there,
                            Seam {
                                to: here,
                                a: r,
                                b: s,
                            },
                        ));
                    }
                }
            }
        }
        for (from, seam) in found {
            let list = self.seams.entry(from).or_default();
            if list.len() < MAX_SEAMS {
                list.push(seam);
            }
        }
    }

    /// The ways out of `t`: the triangle beyond and the stretch crossed.
    fn exits(&self, t: TriRef) -> impl Iterator<Item = (TriRef, Vec3, Vec3)> + '_ {
        let c = self.corners(t);
        let edges = (0..3).filter_map(move |i| {
            let c = c?;
            Some((self.neighbour(t, i)?, c[i], c[(i + 1) % 3]))
        });
        let seams = self.seams.get(&t).into_iter().flatten();
        edges.chain(seams.map(|s| (s.to, s.a, s.b)))
    }

    /// Removes a mesh; does nothing when it is not loaded. Costs as much
    /// as the mesh's lookup cells.
    pub fn remove(&mut self, id: GlobalFormId) {
        let Some(slot) = self.by_id.remove(&id) else {
            return;
        };
        self.generation += 1;
        self.seams.retain(|t, list| {
            list.retain(|s| s.to.slot != slot);
            t.slot != slot && !list.is_empty()
        });
        if let Some(Some(mesh)) = self.slots.get_mut(slot as usize).map(Option::take) {
            self.roads -= usize::from(has_road(&mesh));
            for (_, door) in &mesh.doors {
                if let Some(v) = self.doors.get_mut(door) {
                    v.retain(|t| t.slot != slot);
                    if v.is_empty() {
                        self.doors.remove(door);
                    }
                }
            }
        }
        let cells = self
            .slot_cells
            .get_mut(slot as usize)
            .map(std::mem::take)
            .unwrap_or_default();
        for key in cells {
            if let Some(v) = self.grid.get_mut(&key) {
                v.retain(|t| t.slot != slot);
                if v.is_empty() {
                    self.grid.remove(&key);
                }
            }
        }
        self.free.push(slot);
    }

    /// The point in front of door `door` on the loaded navmeshes: the
    /// centre of its door triangle (`NVNM` door list) nearest `near`.
    /// None when no loaded mesh lists the door.
    pub fn door_point(&self, door: GlobalFormId, near: Vec3) -> Option<Vec3> {
        self.doors
            .get(&door)?
            .iter()
            .filter_map(|&t| self.corners(t))
            .map(|c| (c[0] + c[1] + c[2]) / 3.0)
            .min_by(|a, b| {
                a.distance_squared(near)
                    .total_cmp(&b.distance_squared(near))
            })
    }

    /// Lookup cells indexed (for tests and stats).
    pub fn lookup_cells(&self) -> usize {
        self.grid.len()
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

    /// The info map a walk beyond the loaded meshes is planned over, filled
    /// when it has been read.
    pub fn set_info(&mut self, info: Arc<OnceLock<InfoMap>>) {
        self.info = info;
    }

    /// The flags of a triangle.
    pub fn flags(&self, t: TriRef) -> Option<u16> {
        self.tri(t).map(|(_, tri)| tri.flags)
    }

    /// The triangle across edge `i` of `t`, when loaded.
    pub fn neighbour(&self, t: TriRef, i: usize) -> Option<TriRef> {
        let (_, tri) = self.tri(t)?;
        let n = match *tri.edges.get(i)? {
            Edge::None | Edge::Climb { .. } => return None,
            Edge::Local(n) => TriRef {
                slot: t.slot,
                tri: n,
            },
            Edge::Link { mesh, triangle } | Edge::Drop { mesh, triangle } => TriRef {
                slot: *self.by_id.get(&mesh)?,
                tri: triangle,
            },
        };
        self.tri(n).map(|_| n)
    }

    /// The stretch `(a, b)` of an edge of `t` that leads to `next`.
    fn portal(&self, t: TriRef, next: TriRef) -> Option<(Vec3, Vec3)> {
        self.exits(t)
            .find(|&(n, ..)| n == next)
            .map(|(_, a, b)| (a, b))
    }

    /// Whether going from `t` to `next` is a jump down a ledge.
    fn drops(&self, t: TriRef, next: TriRef) -> bool {
        self.tri(t).is_some_and(|(_, tri)| {
            (0..3).any(|i| {
                matches!(tri.edges[i], Edge::Drop { .. }) && self.neighbour(t, i) == Some(next)
            })
        })
    }

    /// Where a jump from `from` (on a ledge above) down into `t` lands: the
    /// middle of the edge of `t` that links back up to `above`, or else of
    /// the edge nearest `from` in plan view.
    fn landing(&self, t: TriRef, above: TriRef, from: Vec3) -> Option<Vec3> {
        let (_, tri) = self.tri(t)?;
        let c = self.corners(t)?;
        let middle = |i: usize| c[i].midpoint(c[(i + 1) % 3]);
        let back = (0..3).find(|&i| match tri.edges[i] {
            Edge::Climb { mesh, triangle } => {
                self.by_id.get(&mesh) == Some(&above.slot) && triangle == above.tri
            }
            _ => false,
        });
        let nearest = || {
            let off = |&i: &usize| middle(i).truncate().distance_squared(from.truncate());
            (0..3).min_by(|a, b| off(a).total_cmp(&off(b)))
        };
        back.or_else(nearest).map(middle)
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
        for x in cx.saturating_sub(r)..=cx.saturating_add(r) {
            for y in cy.saturating_sub(r)..=cy.saturating_add(r) {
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

    /// A shortest path from `from` to `to` (see the module docs), in one
    /// go: [`NavWorld::begin_path`] and [`NavWorld::continue_path`] with
    /// the whole [`PathLimits::max_nodes`].
    pub fn find_path(&self, from: Vec3, to: Vec3, limits: PathLimits) -> Result<Path, PathError> {
        let mut s = self.begin_path(from, to)?;
        match self.continue_path(&mut s, limits, usize::MAX) {
            Some(r) => r,
            None => Err(PathError::TooFar {
                expanded: s.expanded,
            }),
        }
    }

    /// Starts a search from `from` to `to` that [`NavWorld::continue_path`]
    /// runs a slice at a time.
    pub fn begin_path(&self, from: Vec3, to: Vec3) -> Result<PathSearch, PathError> {
        let (start, from) = self.locate(from).ok_or(PathError::NoStart)?;
        let (goal, to) = self.locate(to).ok_or(PathError::NoGoal)?;
        Ok(self.seek(start, from, Some(goal), to))
    }

    /// [`NavWorld::begin_path`] for a goal off the loaded navmesh (in a cell
    /// not read, far along the road): the whole of the mesh reached is
    /// searched, and the way is to the point reached furthest along the info
    /// map's way there ([`NavWorld::set_info`]; with none, nearest to `to`),
    /// marked [`Path::short`]. [`PathError::NoGoal`] when the walk there
    /// would gain nothing.
    pub fn begin_path_toward(&self, from: Vec3, to: Vec3) -> Result<PathSearch, PathError> {
        let (start, from) = self.locate(from).ok_or(PathError::NoStart)?;
        if !to.is_finite() {
            return Err(PathError::NoGoal);
        }
        let mut s = self.seek(start, from, None, to);
        let way = self.mesh_id(start).zip(self.info.get());
        s.route = way
            .and_then(|(mesh, info)| info.route(mesh, to))
            .unwrap_or_default();
        Ok(s)
    }

    fn seek(&self, start: TriRef, from: Vec3, goal: Option<TriRef>, to: Vec3) -> PathSearch {
        let mut best = HashMap::new();
        best.insert(start, (0.0, from, None));
        let mut open = BinaryHeap::new();
        let per_unit = if self.roads > 0 { PREFERRED_COST } else { 1.0 };
        open.push(Reverse(((from.distance(to) * per_unit).to_bits(), start)));
        PathSearch {
            from,
            to,
            start,
            goal,
            route: HashMap::new(),
            furthest: None,
            best,
            open,
            closed: std::collections::HashSet::new(),
            expanded: 0,
            pulled: 0,
            found: None,
            generation: self.generation,
            middle: false,
            per_unit,
        }
    }

    /// Runs `s` for at most `budget` more steps of work (expansions, then
    /// string pulling): `None` while it is still going, else the path or
    /// why there is none. A search that ends with too little of `budget`
    /// left to pull its path pulls it on the next call (a pull is not
    /// split, so that call may spend more than `budget` on a path longer
    /// than it). A search begun before a mesh was added or removed starts
    /// over (from its located start and goal).
    pub fn continue_path(
        &self,
        s: &mut PathSearch,
        limits: PathLimits,
        budget: usize,
    ) -> Option<Result<Path, PathError>> {
        if s.generation != self.generation {
            let again = match s.goal {
                Some(_) => self.begin_path(s.from, s.to),
                None => self.begin_path_toward(s.from, s.to),
            };
            match again {
                Ok(fresh) => {
                    let middle = s.middle;
                    *s = fresh;
                    s.middle = middle;
                }
                Err(e) => return Some(Err(e)),
            }
        }
        let tris = match s.found.take() {
            Some(t) => t,
            None => {
                let before = s.expanded;
                let tris = match self.search(s, limits, budget)? {
                    Ok(t) => t,
                    Err(e) => return Some(Err(e)),
                };
                let used = s.expanded - before;
                if used > 0 && used.saturating_add(tris.len()) > budget {
                    s.found = Some(tris);
                    return None;
                }
                tris
            }
        };
        s.pulled = tris.len();
        // A short way ends in the triangle found nearest the goal.
        let end = match s.goal {
            Some(_) => Some(s.to),
            None => tris.last().and_then(|&t| self.centre(t)),
        };
        let Some(end) = end else {
            return Some(Err(PathError::Unreachable {
                expanded: s.expanded,
            }));
        };
        let path = self.pull(s.from, end, &tris, s.expanded, s.middle);
        Some(path.map(|p| Path {
            short: s.goal.is_none(),
            ..p
        }))
    }

    /// The path through the triangles `tris` found by a search.
    fn pull(
        &self,
        from: Vec3,
        to: Vec3,
        tris: &[TriRef],
        expanded: usize,
        middle: bool,
    ) -> Result<Path, PathError> {
        let mut points = Vec::new();
        let mut landings = Vec::new();
        let mut portals = Vec::with_capacity(tris.len() + 1);
        portals.push((from, from));
        for w in tris.windows(2) {
            let (a, b) = self
                .portal(w[0], w[1])
                .ok_or(PathError::Unreachable { expanded })?;
            // A ledge ends one stretch at its top and begins the next at
            // its foot.
            if self.drops(w[0], w[1]) {
                let top = a.midpoint(b);
                let foot = self
                    .landing(w[1], w[0], top)
                    .ok_or(PathError::Unreachable { expanded })?;
                portals.push((top, top));
                points.extend(self.string(&portals, middle));
                // Kept also when the stretch ends where it began.
                if points.last() != Some(&top) {
                    points.push(top);
                }
                landings.push(points.len());
                points.push(foot);
                portals.clear();
                portals.push((foot, foot));
                continue;
            }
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
            if portals.len() == 1 && on(portals[0].0) {
                continue;
            }
            if cross((a - centre).truncate(), (b - centre).truncate()) > 0.0 {
                portals.push((b, a));
            } else {
                portals.push((a, b));
            }
        }
        portals.push((to, to));
        points.extend(self.string(&portals, middle));
        Ok(Path {
            points,
            triangles: tris.len(),
            expanded,
            landings,
            short: false,
        })
    }

    /// The points of one stretch of a path through `portals`, past its
    /// first, which is where the walker comes from.
    fn string(&self, portals: &[(Vec3, Vec3)], middle: bool) -> Vec<Vec3> {
        if middle {
            let mids = portals[1..].iter().map(|&(l, r)| l.midpoint(r));
            return mids.collect();
        }
        let mut points = funnel(portals);
        self.clear_corners(&mut points);
        points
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

    /// A* over triangles for at most `budget` expansions: `None` while
    /// unfinished, else the triangles from the start to the goal.
    fn search(
        &self,
        s: &mut PathSearch,
        limits: PathLimits,
        budget: usize,
    ) -> Option<Result<Vec<TriRef>, PathError>> {
        if Some(s.start) == s.goal {
            s.expanded = s.expanded.max(1);
            return Some(Ok(vec![s.start]));
        }
        let (goal, to) = (s.goal, s.to);
        let mut slice = 0usize;
        loop {
            let Some(Reverse((_, t))) = s.open.pop() else {
                return Some(self.nearest_found(s).ok_or(match goal {
                    Some(_) => PathError::Unreachable {
                        expanded: s.expanded,
                    },
                    None => PathError::NoGoal,
                }));
            };
            if Some(t) == goal {
                return Some(Ok(way_back(s, t)));
            }
            if !s.closed.insert(t) {
                continue;
            }
            s.expanded += 1;
            if s.expanded > limits.max_nodes {
                return Some(self.nearest_found(s).ok_or(PathError::TooFar {
                    expanded: s.expanded,
                }));
            }
            if goal.is_none()
                && let Some(at) = self.centre(t)
            {
                let step = match self.mesh_id(t).and_then(|m| s.route.get(&m)) {
                    Some(&(rank, next)) => Some((rank, next)),
                    None => s.route.is_empty().then_some((0, to)),
                };
                if let Some((rank, next)) = step {
                    let off = at.truncate().distance(next.truncate());
                    let better = |(r, o, _): (u32, f32, TriRef)| (rank, -off) > (r, -o);
                    if s.furthest.is_none_or(better) {
                        s.furthest = Some((rank, off, t));
                    }
                }
            }
            let Some(&(g, p, _)) = s.best.get(&t) else {
                continue;
            };
            for (n, a, b) in self.exits(t) {
                let mid = if Some(n) == goal {
                    to
                } else {
                    entry_point(a, b, p, to)
                };
                let preferred = self.flags(n).is_some_and(|f| f & TRI_PREFERRED != 0);
                let cost = if preferred { PREFERRED_COST } else { 1.0 };
                let ng = g + p.distance(mid) * cost;
                if s.best.get(&n).is_some_and(|&(bg, _, _)| bg <= ng) {
                    continue;
                }
                s.best.insert(n, (ng, mid, Some(t)));
                let f = ng + mid.distance(to) * s.per_unit;
                s.open.push(Reverse((f.to_bits(), n)));
            }
            slice += 1;
            if slice >= budget {
                return None;
            }
        }
    }

    fn centre(&self, t: TriRef) -> Option<Vec3> {
        self.corners(t).map(|c| (c[0] + c[1] + c[2]) / 3.0)
    }

    /// Of a search toward a goal off the mesh: the way to where it came
    /// nearest, if that is nearer than where it began.
    fn nearest_found(&self, s: &PathSearch) -> Option<Vec<TriRef>> {
        let (rank, off, t) = s.furthest?;
        let next = self.mesh_id(s.start).and_then(|m| s.route.get(&m));
        let next = next.map_or(s.to, |&(_, next)| next);
        // Worth the walk: it gets nearer, or on to a navmesh further along.
        let nearer = off < s.from.truncate().distance(next.truncate()) - NEARER;
        let on = rank > 0
            && self
                .centre(t)
                .is_some_and(|c| c.truncate().distance(s.from.truncate()) > NEARER);
        (nearer && rank == 0 || on).then(|| way_back(s, t))
    }

    /// A point on the navmesh within `radius` (plan view) of `centre`,
    /// `None` when no triangle is near. Not checked for reachability.
    pub fn random_point(&self, centre: Vec3, radius: f32, rng: &mut Rng) -> Option<Vec3> {
        let q = centre.truncate();
        if !centre.is_finite() {
            return None;
        }
        let r = radius.clamp(1.0, MAX_SEARCH_RADIUS);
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
