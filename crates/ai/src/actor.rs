//! The actors the AI runs, and the per-frame tick.
//!
//! Each [`AiActor`] has its packages, the running [`Procedure`], a
//! [`Mover`] for the move under way, a body and a [`GaitBlend`]. Each
//! frame [`Ai::tick`]:
//!
//! 1. re-evaluates the package of actors whose evaluation is due (every
//!    [`AiConfig::evaluate_every`] seconds, staggered, or when asked
//!    through [`Ai::evaluate_package`]), sending
//!    [`AiEvent::End`]/[`AiEvent::Change`]/[`AiEvent::Start`] when it
//!    changes;
//! 2. runs the procedure, finds paths for movers that need one: at most
//!    [`AiConfig::paths_per_tick`] new searches a frame and
//!    [`AiConfig::path_nodes_per_tick`] triangle expansions and
//!    string-pulling steps between all of them; a search that needs more
//!    carries on next frame (its actor standing), and gives up at
//!    [`AiConfig::path_limits`];
//! 3. moves the body.
//!
//! # Bodies and level of detail
//!
//! Actors within [`AiConfig::full_radius`] of the player, over resident
//! collision, move a capsule through the collision world
//! ([`sky_physics::Player`]: the same kinematic character controller as
//! the player, with the actor's movement speeds); they are ticked every
//! frame. The others move kinematically on the navmesh (their feet on
//! the triangle's plane) and are ticked every
//! [`AiConfig::far_every`]th frame with the time accumulated. A capsule
//! whose feet end up more than [`RESCUE_DEPTH`] below the navmesh under it
//! is put back on the navmesh (and counted), so an actor never falls out
//! of the world.
//!
//! The tick stops starting new actors once [`AiConfig::budget`] is spent;
//! the rest keep their time for the next frame, so the frame never waits
//! on the AI.
//!
//! # Unverified
//!
//! The evaluation interval, the radius, the far tick rate, the budget,
//! the event order (end, change, start), capsules not colliding with each
//! other or with the player, and facing-limited movement (an actor moves
//! along where it faces, slowing while it turns: no strafing).

use std::time::{Duration, Instant};

use glam::{Vec2, Vec3};
use sky_loadorder::GlobalFormId;
use sky_physics::{CollisionWorld, MoveInput, Movement, Player, PlayerConfig, STEP};

use crate::locomotion::{ClipBlend, GaitBlend, Mover, Steer, turn_toward};
use crate::navmesh::{NavWorld, Path, PathError, PathLimits, PathSearch, STAND_TOLERANCE};
use crate::package::{Location, Package, Target, select};
use crate::procedure::{Activity, MoveStatus, Order, ProcInput, Procedure};
use crate::rng::Rng;
use crate::time::GameTime;

/// A capsule this far (game units) below the navmesh is put back on it.
pub const RESCUE_DEPTH: f32 = 128.0;

/// A navmesh-only actor stepping at most this far (game units) off the
/// navmesh slides to its nearest point instead of stopping.
pub const SLIDE: f32 = 16.0;

/// Tuning of the AI tick (see the module docs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AiConfig {
    pub full_radius: f32,
    pub far_every: u32,
    pub evaluate_every: f32,
    pub paths_per_tick: usize,
    /// Triangles all path searches together expand or string-pull a
    /// frame; a search that needs more carries on next frame.
    pub path_nodes_per_tick: usize,
    pub path_limits: PathLimits,
    pub budget: Duration,
}

impl Default for AiConfig {
    fn default() -> Self {
        AiConfig {
            full_radius: 4096.0,
            far_every: 4,
            evaluate_every: 1.0,
            paths_per_tick: 4,
            path_nodes_per_tick: 4096,
            path_limits: PathLimits::default(),
            budget: Duration::from_millis(2),
        }
    }
}

/// What the AI asks of the game.
pub trait AiHost {
    /// Whether the package's conditions pass, run on `actor`.
    fn conditions_pass(&mut self, actor: GlobalFormId, package: &Package) -> bool;
    /// Where a reference is (game units), when known.
    fn position_of(&mut self, reference: GlobalFormId) -> Option<Vec3>;
    /// The actor's linked reference (with `keyword`).
    fn linked_reference(
        &mut self,
        actor: GlobalFormId,
        keyword: Option<GlobalFormId>,
    ) -> Option<GlobalFormId>;
    /// Where `actor` heads for a package place at `reference`: the
    /// reference itself when it is in the actor's space; for one in
    /// another space (an interior, another worldspace) the host gives the
    /// way out toward it (a load door), or None. By default the
    /// reference's position.
    fn way_to(&mut self, actor: GlobalFormId, reference: GlobalFormId) -> Option<Vec3> {
        let _ = actor;
        self.position_of(reference)
    }
    /// Where `actor` heads for a package place in cell `cell` (an "in
    /// cell" location, or its editor location's cell): when the cell is
    /// in another space, a way into it (a load door). None (the default)
    /// keeps the rule for the actor's own space: its editor location in
    /// its editor cell, else where it stands.
    fn way_into(&mut self, actor: GlobalFormId, cell: GlobalFormId) -> Option<Vec3> {
        let _ = (actor, cell);
        None
    }
}

/// A package change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiEvent {
    /// `OnPackageEnd(old)`.
    End {
        actor: GlobalFormId,
        package: GlobalFormId,
    },
    /// `OnPackageChange(old)`.
    Change {
        actor: GlobalFormId,
        package: GlobalFormId,
    },
    /// `OnPackageStart(new)`.
    Start {
        actor: GlobalFormId,
        package: GlobalFormId,
    },
}

/// One actor to run.
#[derive(Debug, Clone)]
pub struct ActorSpec {
    pub reference: GlobalFormId,
    pub packages: Vec<Package>,
    /// Editor location (feet).
    pub feet: Vec3,
    /// Heading: radians counter-clockwise from +x.
    pub yaw: f32,
    pub editor_cell: Option<GlobalFormId>,
    pub cell: Option<GlobalFormId>,
    pub capsule: PlayerConfig,
}

/// How an actor's body moves.
enum Body {
    Physics(Box<Player>),
    Kinematic(Vec3),
}

impl std::fmt::Debug for Body {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Body::Physics(p) => write!(f, "Physics({:?})", p.feet()),
            Body::Kinematic(at) => write!(f, "Kinematic({at:?})"),
        }
    }
}

impl Body {
    fn feet(&self) -> Vec3 {
        match self {
            Body::Physics(p) => p.feet(),
            Body::Kinematic(at) => *at,
        }
    }
}

/// Counters of one actor.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ActorStats {
    pub walked: f32,
    pub paths: u32,
    pub path_failures: u32,
    pub rescues: u32,
    /// Lowest feet height relative to the navmesh under them.
    pub lowest_below_nav: f32,
    pub package_changes: u32,
}

/// A running actor. See the module docs.
#[derive(Debug)]
pub struct AiActor {
    pub reference: GlobalFormId,
    pub packages: Vec<Package>,
    pub editor_feet: Vec3,
    pub editor_cell: Option<GlobalFormId>,
    pub cell: Option<GlobalFormId>,
    capsule: PlayerConfig,
    current: Option<usize>,
    procedure: Option<Procedure>,
    mover: Option<Mover>,
    /// The path search for the mover, run a slice a frame.
    search: Option<PathSearch>,
    status: MoveStatus,
    centre: Option<Vec3>,
    target: Option<Vec3>,
    body: Body,
    yaw: f32,
    blend: GaitBlend,
    rng: Rng,
    /// Seconds to the next package evaluation.
    evaluate_in: f32,
    /// Seconds accumulated for a far actor.
    pending: f32,
    pub stats: ActorStats,
}

impl AiActor {
    pub fn feet(&self) -> Vec3 {
        self.body.feet()
    }

    pub fn yaw(&self) -> f32 {
        self.yaw
    }

    /// The package running, if any.
    pub fn package(&self) -> Option<&Package> {
        self.packages.get(self.current?)
    }

    pub fn activity(&self) -> Option<Activity> {
        self.procedure.as_ref().map(Procedure::activity)
    }

    /// Its character controller (scaled to its size).
    pub fn capsule(&self) -> &PlayerConfig {
        &self.capsule
    }

    pub fn has_capsule(&self) -> bool {
        matches!(self.body, Body::Physics(_))
    }

    /// The clips to draw it with.
    pub fn clips(&self) -> ClipBlend {
        self.blend.blend()
    }

    /// Horizontal speed (smoothed), game units per second.
    pub fn speed(&self) -> f32 {
        self.blend.speed()
    }

    /// Where the running package is centred.
    pub fn centre(&self) -> Option<Vec3> {
        self.centre
    }

    /// The path of the move under way.
    pub fn path(&self) -> Option<&crate::navmesh::Path> {
        self.mover.as_ref().and_then(Mover::path)
    }
}

/// One frame of the world, for [`Ai::tick`].
pub struct Frame<'a> {
    /// Real seconds since the last tick.
    pub dt: f32,
    pub time: GameTime,
    pub nav: &'a NavWorld,
    pub collision: Option<&'a mut CollisionWorld>,
    /// The player's feet.
    pub player: Vec3,
    /// Whether the collision around a point is resident.
    pub ground_ready: &'a dyn Fn(Vec3) -> bool,
}

/// What one tick did.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TickStats {
    pub actors: usize,
    pub full: usize,
    pub far: usize,
    /// Actors whose time was carried over (budget spent, or far).
    pub deferred: usize,
    pub paths: usize,
    pub path_time: Duration,
    /// Path work done: triangle expansions plus string-pulling steps
    /// (what [`AiConfig::path_nodes_per_tick`] bounds).
    pub path_nodes: usize,
    pub path_failures: usize,
    /// Path searches that had to wait for the next frame.
    pub paths_waiting: usize,
    pub time: Duration,
}

/// The AI of the loaded actors. See the module docs.
#[derive(Debug, Default)]
pub struct Ai {
    pub config: AiConfig,
    actors: Vec<AiActor>,
    frame: u64,
}

fn heading(yaw: f32) -> Vec2 {
    Vec2::new(yaw.cos(), yaw.sin())
}

impl Ai {
    pub fn new(config: AiConfig) -> Ai {
        Ai {
            config,
            actors: Vec::new(),
            frame: 0,
        }
    }

    pub fn actors(&self) -> &[AiActor] {
        &self.actors
    }

    pub fn actor(&self, reference: GlobalFormId) -> Option<&AiActor> {
        self.actors.iter().find(|a| a.reference == reference)
    }

    /// Adds an actor (replacing one with the same reference).
    pub fn add(&mut self, spec: ActorSpec) {
        self.remove(spec.reference);
        let mut rng = Rng::new(spec.reference.0 ^ 0x5eed);
        let evaluate_in = rng.range(0.0, self.config.evaluate_every.max(0.0));
        let movement: Movement = spec.capsule.movement;
        let blend = GaitBlend::new(&movement, f64::from(rng.range(0.0, 10.0)));
        self.actors.push(AiActor {
            reference: spec.reference,
            packages: spec.packages,
            editor_feet: spec.feet,
            editor_cell: spec.editor_cell,
            cell: spec.cell,
            capsule: spec.capsule,
            current: None,
            procedure: None,
            mover: None,
            search: None,
            status: MoveStatus::Idle,
            centre: None,
            target: None,
            body: Body::Kinematic(spec.feet),
            yaw: spec.yaw,
            blend,
            rng,
            // The first evaluation happens on the first tick.
            evaluate_in: -evaluate_in,
            pending: 0.0,
            stats: ActorStats::default(),
        });
    }

    pub fn remove(&mut self, reference: GlobalFormId) {
        self.actors.retain(|a| a.reference != reference);
    }

    /// Drops every actor `keep` refuses.
    pub fn retain(&mut self, mut keep: impl FnMut(&AiActor) -> bool) {
        self.actors.retain(|a| keep(a));
    }

    /// `EvaluatePackage`: re-evaluate on the next tick.
    pub fn evaluate_package(&mut self, reference: GlobalFormId) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) {
            a.evaluate_in = 0.0;
        }
    }

    /// Changes an actor's controller (its size changed); a capsule in
    /// the collision world is made again at its feet.
    pub fn set_capsule(&mut self, reference: GlobalFormId, capsule: PlayerConfig) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) {
            a.capsule = capsule;
            if let Body::Physics(p) = &a.body {
                let feet = p.feet();
                a.body = Body::Physics(Box::new(Player::new(capsule, feet)));
            }
        }
    }

    /// Moves an actor (a script `MoveTo`, a teleport).
    pub fn teleport(&mut self, reference: GlobalFormId, feet: Vec3) {
        if let Some(a) = self.actors.iter_mut().find(|a| a.reference == reference) {
            a.body = Body::Kinematic(feet);
            a.mover = None;
            a.search = None;
            a.status = MoveStatus::Idle;
        }
    }

    /// One frame. See the module docs.
    pub fn tick(&mut self, mut f: Frame<'_>, host: &mut dyn AiHost) -> (Vec<AiEvent>, TickStats) {
        let t0 = Instant::now();
        self.frame += 1;
        let mut events = Vec::new();
        let mut stats = TickStats {
            actors: self.actors.len(),
            ..TickStats::default()
        };
        let mut budget = PathBudget {
            searches: self.config.paths_per_tick,
            nodes: self.config.path_nodes_per_tick,
        };
        let n = self.actors.len();
        // Start where the last frame stopped, so a spent budget does not
        // always starve the same actors.
        let first = (self.frame as usize).wrapping_mul(7) % n.max(1);
        for k in 0..n {
            let idx = (first + k) % n;
            let cfg = self.config;
            let Some(a) = self.actors.get_mut(idx) else {
                continue;
            };
            a.pending += f.dt;
            let near = a.feet().distance(f.player) <= cfg.full_radius;
            let due =
                near || (self.frame + idx as u64).is_multiple_of(u64::from(cfg.far_every.max(1)));
            if !due || t0.elapsed() >= cfg.budget {
                stats.deferred += 1;
                continue;
            }
            let dt = std::mem::take(&mut a.pending).min(1.0);
            if near {
                stats.full += 1;
            } else {
                stats.far += 1;
            }
            tick_actor(
                a,
                &mut f,
                dt,
                near,
                &cfg,
                &mut budget,
                host,
                &mut events,
                &mut stats,
            );
        }
        stats.time = t0.elapsed();
        (events, stats)
    }
}

/// What path searching may still do this frame.
#[derive(Debug, Clone, Copy)]
struct PathBudget {
    /// New searches.
    searches: usize,
    /// Triangle expansions.
    nodes: usize,
}

/// Runs the actor's path search to `goal` for what is left of the
/// frame's budget, beginning one when none is under way: `None` while it
/// needs more frames (or no budget is left).
fn run_search(
    search: &mut Option<PathSearch>,
    nav: &NavWorld,
    feet: Vec3,
    goal: Vec3,
    cfg: &AiConfig,
    budget: &mut PathBudget,
    stats: &mut TickStats,
) -> Option<Result<Path, PathError>> {
    if budget.nodes == 0 {
        return None;
    }
    if search.is_none() {
        if budget.searches == 0 {
            return None;
        }
        budget.searches -= 1;
        match nav.begin_path(feet, goal) {
            Ok(s) => *search = Some(s),
            Err(e) => return Some(Err(e)),
        }
    }
    let s = search.as_mut()?;
    let before = s.work();
    let r = nav.continue_path(s, cfg.path_limits, budget.nodes);
    let spent = s.work().saturating_sub(before);
    budget.nodes = budget.nodes.saturating_sub(spent.max(1));
    stats.path_nodes += spent;
    if r.is_some() {
        *search = None;
    }
    r
}

#[allow(clippy::too_many_arguments)]
fn tick_actor(
    a: &mut AiActor,
    f: &mut Frame<'_>,
    dt: f32,
    near: bool,
    cfg: &AiConfig,
    budget: &mut PathBudget,
    host: &mut dyn AiHost,
    events: &mut Vec<AiEvent>,
    stats: &mut TickStats,
) {
    // 1. Package.
    a.evaluate_in -= dt;
    if a.evaluate_in <= 0.0 {
        a.evaluate_in += cfg.evaluate_every.max(0.05);
        if a.evaluate_in <= 0.0 {
            a.evaluate_in = cfg.evaluate_every.max(0.05);
        }
        let actor = a.reference;
        let next = select(&a.packages, &f.time, |p| host.conditions_pass(actor, p));
        if next != a.current {
            let old = a.current.and_then(|i| a.packages.get(i)).map(|p| p.id);
            if let Some(old) = old {
                events.push(AiEvent::End {
                    actor,
                    package: old,
                });
                events.push(AiEvent::Change {
                    actor,
                    package: old,
                });
            }
            a.current = next;
            a.stats.package_changes += 1;
            a.mover = None;
            a.search = None;
            a.status = MoveStatus::Idle;
            a.procedure = None;
            if let Some(p) = next.and_then(|i| a.packages.get(i)) {
                events.push(AiEvent::Start {
                    actor,
                    package: p.id,
                });
                a.procedure = Some(Procedure::new(p.procedure.clone()));
                a.centre = resolve_location(a, p, host);
            }
        }
    }
    // Follow targets move: keep them current.
    let (radius, gait) = match a.package() {
        Some(p) => (p.location.map_or(0.0, |l| l.radius), p.gait),
        None => (0.0, sky_physics::Gait::Walk),
    };
    let target = a.package().and_then(|p| p.target);
    a.target = target.and_then(|t| resolve_target(a, t, host));

    // 2. Procedure.
    let feet = a.feet();
    let order = match a.procedure.as_mut() {
        Some(proc_) => proc_.update(&mut ProcInput {
            at: feet,
            centre: a.centre,
            radius,
            target: a.target,
            gait,
            status: a.status,
            nav: f.nav,
            rng: &mut a.rng,
            dt,
        }),
        None => Order::Stand,
    };
    let mut wish = Vec2::ZERO;
    let mut want_gait = sky_physics::Gait::Walk;
    match order {
        Order::Stand => {
            a.mover = None;
            a.search = None;
            a.status = MoveStatus::Idle;
        }
        Order::Go {
            goal,
            gait,
            tolerance,
        } => {
            let same = a
                .mover
                .as_ref()
                .is_some_and(|m| m.goal.distance(goal) < 64.0 && m.gait == gait);
            if !same {
                a.mover = Some(Mover::new(goal, gait, tolerance));
                a.search = None;
            }
            if let Some(m) = a.mover.as_mut() {
                let mut steer = m.steer(feet, dt);
                if steer == Steer::Repath {
                    let t = Instant::now();
                    let r = run_search(&mut a.search, f.nav, feet, m.goal, cfg, budget, stats);
                    stats.path_time += t.elapsed();
                    if let Some(r) = r {
                        stats.paths += 1;
                        a.stats.paths += 1;
                        match r {
                            Ok(p) => m.set_path(p),
                            Err(e) => {
                                stats.path_failures += 1;
                                a.stats.path_failures += 1;
                                // Off the navmesh but close: head straight
                                // for it (collision still applies).
                                let close = feet.truncate().distance(m.goal.truncate()) < 512.0;
                                if matches!(e, PathError::NoStart | PathError::NoGoal) && close {
                                    m.set_path(crate::navmesh::Path {
                                        points: vec![m.goal],
                                        triangles: 0,
                                        expanded: 0,
                                    });
                                } else {
                                    m.path_failed();
                                }
                            }
                        }
                        steer = m.steer(feet, 0.0);
                    } else {
                        stats.paths_waiting += 1;
                    }
                }
                match steer {
                    Steer::Go { direction, gait } => {
                        wish = direction;
                        want_gait = gait;
                        a.status = MoveStatus::Moving;
                    }
                    Steer::Stop => a.status = MoveStatus::Arrived,
                    Steer::Failed => a.status = MoveStatus::Failed,
                    Steer::Repath => a.status = MoveStatus::Moving,
                }
            }
        }
    }

    // 3. Body.
    if wish != Vec2::ZERO {
        let want = wish.y.atan2(wish.x);
        a.yaw = turn_toward(a.yaw, want, dt);
    }
    let facing = heading(a.yaw);
    // Move along the facing, slowing while turning.
    let along = facing * wish.dot(facing).max(0.0);
    let use_physics = near && f.collision.is_some() && (f.ground_ready)(feet);
    let before = a.feet();
    match (&mut a.body, use_physics) {
        (Body::Physics(p), true) => {
            if let Some(w) = f.collision.as_deref_mut() {
                let input = MoveInput {
                    wish: along,
                    facing,
                    gait: want_gait,
                    jump: false,
                };
                let steps = ((dt / STEP).ceil() as usize).clamp(1, 4);
                let sdt = dt / steps as f32;
                for _ in 0..steps {
                    p.step(w, &input, sdt);
                }
            }
        }
        (body @ Body::Kinematic(_), true) => {
            *body = Body::Physics(Box::new(Player::new(a.capsule, before)));
        }
        (body @ Body::Physics(_), false) => {
            *body = Body::Kinematic(before);
        }
        (Body::Kinematic(at), false) => {
            let m = &a.capsule.movement;
            let speed = match want_gait {
                sky_physics::Gait::Walk => m.walk.forward,
                _ => m.run.forward,
            };
            let step = along * speed * dt;
            let next = *at + step.extend(0.0);
            // Stay on the navmesh: snap to its plane, refuse to leave it
            // or to drop to a floor far from the feet (an actor placed
            // where no navmesh is stays put).
            match f.nav.locate(next + Vec3::Z * 32.0) {
                Some((t, p)) if p.truncate().distance(next.truncate()) < 1.0 => {
                    let z = f.nav.height_on(t, next.truncate()).unwrap_or(p.z);
                    if (z - at.z).abs() <= STAND_TOLERANCE {
                        *at = Vec3::new(next.x, next.y, z);
                    }
                }
                // Just off an edge (path corners lie on the boundary):
                // slide along it.
                Some((_, p))
                    if p.truncate().distance(next.truncate()) <= SLIDE
                        && (p.z - at.z).abs() <= STAND_TOLERANCE =>
                {
                    *at = p;
                }
                _ if f.nav.is_empty() => *at = next,
                _ => {}
            }
        }
    }
    // Never out of the world.
    let after = a.feet();
    if let Some((t, p)) = f.nav.locate(after + Vec3::Z * 32.0)
        && p.truncate().distance(after.truncate()) < 1.0
        && let Some(z) = f.nav.height_on(t, after.truncate())
    {
        let below = after.z - z;
        a.stats.lowest_below_nav = a.stats.lowest_below_nav.min(below);
        if below < -RESCUE_DEPTH {
            a.stats.rescues += 1;
            let fixed = Vec3::new(after.x, after.y, z);
            a.body = match &a.body {
                Body::Physics(_) => {
                    let mut p = Player::new(a.capsule, fixed);
                    p.teleport(fixed);
                    Body::Physics(Box::new(p))
                }
                Body::Kinematic(_) => Body::Kinematic(fixed),
            };
        }
    }
    let moved = (a.feet() - before).truncate().length();
    a.stats.walked += moved;
    let speed = if dt > 0.0 { moved / dt } else { 0.0 };
    a.blend.update(speed, dt);
}

fn resolve_location(a: &AiActor, p: &Package, host: &mut dyn AiHost) -> Option<Vec3> {
    let l = p.location?;
    Some(match l.place {
        Location::NearReference(r) => host.way_to(a.reference, r)?,
        Location::InCell(c) => match host.way_into(a.reference, c) {
            Some(way) => way,
            None if a.editor_cell == Some(c) => a.editor_feet,
            None => a.feet(),
        },
        Location::NearEditorLocation | Location::Other(_) => a
            .editor_cell
            .and_then(|c| host.way_into(a.reference, c))
            .unwrap_or(a.editor_feet),
        Location::NearSelf => a.feet(),
        Location::NearLinkedReference(kw) => {
            let r = host.linked_reference(a.reference, kw)?;
            host.way_to(a.reference, r)?
        }
    })
}

fn resolve_target(a: &AiActor, t: Target, host: &mut dyn AiHost) -> Option<Vec3> {
    match t {
        Target::Reference(r) => host.position_of(r),
        Target::LinkedReference(kw) => {
            let r = host.linked_reference(a.reference, kw)?;
            host.position_of(r)
        }
        Target::SelfRef => Some(a.feet()),
        Target::Other(_) => None,
    }
}
