//! The AI in the game loop: [`LiveAi`] runs the actors of the cells the
//! viewer shows ([`AiDriver`]), hands their motion to the scene, writes
//! where they are back to the runtime (`GetPosition` follows), and moves
//! actors whose package place is in another space (an interior, another
//! worldspace) there "offscreen".
//!
//! # Cells
//!
//! Every frame the viewer says which cells are shown. A cell that comes
//! in is read on a worker ([`CellAi::read`]: navmeshes, actors, packages
//! and the place each package sends its actor to); a cell that goes
//! drops its navmeshes and actors. Nothing is read on the frame. While
//! the script runtime is still starting, reads wait, so packages are
//! chosen with their conditions from the start.
//!
//! # Places in another space
//!
//! Each package's place is resolved from the records to a space (an
//! interior cell, or a worldspace) and a point ([`Place`]). The method,
//! after UESP and the CK wiki ("AI packages" run offscreen at low
//! process, `Actor.MoveToPackageLocation`):
//!
//! - **On load**: an actor whose current package (schedule and
//!   conditions now) sends it to another space is moved there at once:
//!   it was not loaded, so it has been there all along ("teleport when
//!   unloaded"). It is not shown in its own cell.
//! - **Running**: when the package of a running actor changes to a place
//!   in another space, an actor far from the player (beyond
//!   [`AiConfig::full_radius`]) moves there at once; a near one walks to
//!   the shown load door toward that space whose far side is nearest the
//!   place ([`Ways`], [`AiHost::way_to`]) and moves when it reaches it
//!   ([`LiveConfig::door_reach`]). With no door toward the space it moves
//!   at once.
//! - **Away**: an actor out of its record's space keeps its place there
//!   ([`Away`]). Every [`LiveConfig::offscreen_every`] seconds the
//!   packages of the actors away and not shown are chosen again, and an
//!   actor whose place changed moves to the new one at once (low detail:
//!   no travel time). A package that sends it back to its record's space
//!   ends the stay: the runtime gets the place, and its cell shows it
//!   there.
//! - **Visits**: an actor away whose place is in a shown cell of the
//!   space shown is added to that cell ([`ScriptHost::visit`]) and run
//!   there, until the cell goes or it moves on.
//!
//! Moving needs the script host (to hide an actor in its own cell and
//! show it in another): without scripts, actors walk to the door and
//! stay.
//!
//! # Unverified
//!
//! - Moving is instant: the original's low-process travel along the
//!   navmesh/door graph (`NAVI`) over time is not done, so an actor
//!   reaches a place in another space at once (no travel time, no
//!   intermediate spaces).
//! - Only actors whose cell has loaded once are moved: the original also
//!   runs persistent actors of cells never loaded.
//! - An actor near the player with no shown door toward its place
//!   vanishes where it stands.
//! - A load door counts as reached within [`LiveConfig::door_reach`].
//! - Non-persistent actors move like persistent ones.
//! - An actor shown in a cell it visits keeps its record's draw (as
//!   loaded with its own cell).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_ai::{AiConfig, GameTime, TickStats};
use sky_loadorder::GlobalFormId;
use sky_physics::{CollisionWorld, PlayerConfig};
use sky_render::ActorRecipe;
use sky_runtime::Runtime;
use sky_world::{CellSpace, Transform, World};

use crate::adapt::{CellRef, Draw, actor_key};
use crate::ai::{AiDriver, AiFrame, CellAi, Place, WayOut, Ways, actor_matrix, yaw_of};
use crate::doors::{self, Destination};
use crate::scripts::{CellKey, ScriptHost};
use crate::sink::SceneSink;
use crate::stream::grid_of;
use crate::travel::SpaceKey;

/// Tuning of [`LiveAi`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LiveConfig {
    pub ai: AiConfig,
    /// The actors' character controller at scale 1.
    pub capsule: PlayerConfig,
    /// Seconds between choices of the packages of actors away.
    pub offscreen_every: f32,
    /// An actor this close to a load door toward its package's space
    /// goes through.
    pub door_reach: f32,
    /// Seconds a near actor bound for another space walks before it
    /// goes anyway (a door it cannot reach).
    pub door_patience: f32,
    /// On load, an actor farther than this past its package location's
    /// radius stands at the location instead.
    pub load_snap: f32,
}

impl Default for LiveConfig {
    fn default() -> Self {
        LiveConfig {
            ai: AiConfig::default(),
            capsule: PlayerConfig::default(),
            offscreen_every: 1.0,
            door_reach: 160.0,
            door_patience: 60.0,
            load_snap: 512.0,
        }
    }
}

/// An actor out of its record's space: where it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Away {
    pub space: SpaceKey,
    pub at: Vec3,
    pub yaw: f32,
    /// The cell holding the place, when known.
    pub cell: Option<GlobalFormId>,
}

/// What was read about an actor, kept while the session lasts (an actor
/// away needs it when its own cell is not loaded).
#[derive(Debug, Clone)]
struct Known {
    spec: sky_ai::ActorSpec,
    scale: f32,
    recipe: Option<Arc<ActorRecipe>>,
    places: Vec<Option<Place>>,
    home: Option<SpaceKey>,
}

/// Reads the AI of one cell (on the worker).
pub type CellReader = Arc<dyn Fn(GlobalFormId) -> Option<CellAi> + Send + Sync>;

/// What one [`LiveAi::update`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LiveStats {
    pub tick: TickStats,
    /// Wall time of the whole update (tick included).
    pub time: Duration,
    /// Actors moved to another space this frame.
    pub moved: usize,
    /// Actors that started visiting a shown cell this frame.
    pub visits: usize,
    /// Actors away from their record's space.
    pub away: usize,
}

/// One frame of input for [`LiveAi::update`].
pub struct LiveFrame<'a, 'w> {
    pub world: &'a World<'w>,
    /// The script host (owning the runtime), when scripts run.
    pub host: Option<&'a mut ScriptHost>,
    pub scene: &'a mut dyn SceneSink,
    pub collision: Option<&'a mut CollisionWorld>,
    /// The space shown and its shown cells (id, the host's key).
    pub here: Option<SpaceKey>,
    pub cells: &'a [(GlobalFormId, CellKey)],
    pub player: Vec3,
    /// Real seconds since the last frame.
    pub dt: f32,
    pub time: GameTime,
    /// Whether the collision under a point is resident.
    pub ground_ready: &'a dyn Fn(Vec3) -> bool,
}

/// The AI of the shown cells. See the module docs.
pub struct LiveAi {
    pub driver: AiDriver,
    cfg: LiveConfig,
    requests: Sender<GlobalFormId>,
    results: Receiver<(GlobalFormId, Option<CellAi>)>,
    /// Reads that arrived while the runtime was starting.
    held: Vec<CellAi>,
    /// Shown cells and their host keys.
    active: HashMap<GlobalFormId, CellKey>,
    /// Cells asked for and not read yet.
    pending: HashSet<GlobalFormId>,
    /// The actors each shown cell's records place there.
    cell_actors: HashMap<GlobalFormId, Vec<GlobalFormId>>,
    known: HashMap<GlobalFormId, Known>,
    away: HashMap<GlobalFormId, Away>,
    /// Where each running actor was last written to the runtime.
    written: HashMap<GlobalFormId, (Vec3, f32)>,
    here: Option<SpaceKey>,
    ways: Ways,
    /// Seconds each near actor has been bound for another space.
    bound: HashMap<GlobalFormId, f32>,
    since_offscreen: f32,
    stats: LiveStats,
}

/// The space a load door's destination is in.
fn space_of(d: &Destination) -> SpaceKey {
    match *d {
        Destination::Interior { cell } => SpaceKey::Interior(cell),
        Destination::Exterior { world, .. } => SpaceKey::Exterior(world),
    }
}

/// The load doors the host shows, for actors heading out of `here`.
pub fn ways_of(world: &World<'_>, host: &ScriptHost, here: Option<SpaceKey>) -> Ways {
    Ways {
        here,
        doors: host
            .load_doors()
            .into_iter()
            .filter_map(|(_, at, link)| {
                let d = doors::destination(world, link.door, link.position)?;
                Some(WayOut {
                    door: at,
                    to: space_of(&d),
                    arrival: Vec3::from(link.position),
                })
            })
            .collect(),
    }
}

/// Reads cell `cell`'s AI from the records: an interior, or a grid cell
/// of a worldspace. None for other forms or a cell that fails to read.
pub fn read_cell(world: &World<'_>, cell: GlobalFormId, capsule: PlayerConfig) -> Option<CellAi> {
    let actors = match world.cell_space(cell)? {
        CellSpace::Interior => world.interior_cell(cell).ok()?.actors,
        CellSpace::Exterior {
            world: ws,
            grid: Some((x, y)),
        } => world.exterior(ws, x, y).ok()??.scene.actors,
        CellSpace::Exterior { grid: None, .. } => return None,
    };
    Some(CellAi::read(world, cell, &actors, capsule))
}

/// The angles stored for an actor facing `yaw`.
fn angle_of_yaw(yaw: f32) -> [f32; 3] {
    [0.0, 0.0, std::f32::consts::FRAC_PI_2 - yaw]
}

impl LiveAi {
    /// Reads cells of `world` on a worker thread.
    pub fn for_world(world: Arc<World<'static>>, cfg: LiveConfig) -> LiveAi {
        let capsule = cfg.capsule;
        LiveAi::new(
            cfg,
            Arc::new(move |cell| {
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    read_cell(&world, cell, capsule)
                }))
                .ok()
                .flatten()
            }),
        )
    }

    /// Reads cells with `reader` on a worker thread.
    pub fn new(cfg: LiveConfig, reader: CellReader) -> LiveAi {
        let (requests, rx) = channel::<GlobalFormId>();
        let (tx, results) = channel();
        std::thread::spawn(move || {
            while let Ok(cell) = rx.recv() {
                if tx.send((cell, reader(cell))).is_err() {
                    break;
                }
            }
        });
        LiveAi {
            driver: AiDriver::new(cfg.ai),
            cfg,
            requests,
            results,
            held: Vec::new(),
            active: HashMap::new(),
            pending: HashSet::new(),
            cell_actors: HashMap::new(),
            known: HashMap::new(),
            away: HashMap::new(),
            written: HashMap::new(),
            here: None,
            ways: Ways::default(),
            bound: HashMap::new(),
            since_offscreen: 0.0,
            stats: LiveStats::default(),
        }
    }

    pub fn stats(&self) -> LiveStats {
        self.stats
    }

    /// Where an actor out of its record's space is.
    pub fn away(&self, actor: GlobalFormId) -> Option<Away> {
        self.away.get(&actor).copied()
    }

    /// Cells asked for and not read yet.
    pub fn pending(&self) -> usize {
        self.pending.len() + self.held.len()
    }

    /// One frame (see the module docs). Never waits on a read.
    pub fn update(&mut self, f: LiveFrame<'_, '_>) -> LiveStats {
        let t0 = Instant::now();
        let LiveFrame {
            world,
            mut host,
            scene,
            collision,
            here,
            cells,
            player,
            dt,
            time,
            ground_ready,
        } = f;
        let mut stats = LiveStats::default();
        self.here = here;
        self.sync_cells(cells);
        self.poll_reads();
        let starting = host.as_deref().is_some_and(|h| !h.is_running());
        if !starting {
            for c in std::mem::take(&mut self.held) {
                self.add_cell(c, host.as_deref_mut(), &time, &mut stats);
            }
            stats.visits = self.start_visits(world, host.as_deref_mut());
        }
        self.ways = match host.as_deref() {
            Some(h) => ways_of(world, h, here),
            None => Ways {
                here,
                doors: Vec::new(),
            },
        };
        if !starting {
            self.follow_runtime(host.as_deref_mut());
            let runtime = host.as_deref_mut().and_then(ScriptHost::runtime_mut);
            let (_, tick) = self.driver.tick(AiFrame {
                world,
                runtime,
                collision,
                player,
                dt,
                time,
                ground_ready,
                ways: Some(&self.ways),
            });
            stats.tick = tick;
            self.write_back(host.as_deref_mut());
            stats.moved += self.leave_for_elsewhere(host.as_deref_mut(), player, dt);
            self.since_offscreen += dt;
            if self.since_offscreen >= self.cfg.offscreen_every {
                self.since_offscreen = 0.0;
                stats.moved += self.offscreen(host.as_deref_mut(), &time);
                self.recheck(host);
            }
        }
        for (key, m, pose) in self.driver.motions() {
            scene.set_actor_motion(&key, m, Some(pose));
        }
        stats.away = self.away.len();
        stats.time = t0.elapsed();
        self.stats = stats;
        stats
    }

    /// Follows the shown cells: reads the new ones, drops the gone ones.
    fn sync_cells(&mut self, cells: &[(GlobalFormId, CellKey)]) {
        let now: HashMap<GlobalFormId, CellKey> = cells.iter().copied().collect();
        let gone: Vec<GlobalFormId> = self
            .active
            .keys()
            .filter(|c| !now.contains_key(c))
            .copied()
            .collect();
        for cell in gone {
            self.drop_cell(cell);
        }
        for (&cell, &key) in &now {
            if self.active.insert(cell, key).is_none() && self.pending.insert(cell) {
                // The worker lives as long as the receiver; a send can
                // only fail once it died, and then nothing loads.
                let _ = self.requests.send(cell);
            }
        }
    }

    fn drop_cell(&mut self, cell: GlobalFormId) {
        self.active.remove(&cell);
        self.pending.remove(&cell);
        self.held.retain(|c| c.cell != cell);
        self.cell_actors.remove(&cell);
        // Visitors keep where they got to.
        for a in self.driver.ai.actors() {
            if a.cell == Some(cell)
                && let Some(w) = self.away.get_mut(&a.reference)
            {
                w.at = a.feet();
                w.yaw = a.yaw();
            }
        }
        for a in self.driver.ai.actors() {
            if a.cell == Some(cell) {
                self.written.remove(&a.reference);
            }
        }
        self.driver.remove_cell(cell);
    }

    fn poll_reads(&mut self) {
        while let Ok((cell, read)) = self.results.try_recv() {
            if !self.pending.remove(&cell) || !self.active.contains_key(&cell) {
                continue;
            }
            if let Some(c) = read {
                self.held.push(c);
            }
        }
    }

    /// The place of the package `actor` would run now.
    fn chosen_place(
        known: &Known,
        actor: GlobalFormId,
        runtime: Option<&Runtime>,
        time: &GameTime,
    ) -> Option<Place> {
        let i = sky_ai::select(&known.spec.packages, time, |p| {
            runtime.is_some_and(|rt| rt.conditions_pass(actor, &p.conditions))
        })?;
        known.places.get(i).copied().flatten()
    }

    /// A read cell arrived: its navmeshes go to the AI, and its actors
    /// run, unless away or disabled; one whose package is in another
    /// space goes there at once, and one far from its package's place in
    /// this space starts there (see the module docs).
    fn add_cell(
        &mut self,
        c: CellAi,
        mut host: Option<&mut ScriptHost>,
        time: &GameTime,
        stats: &mut LiveStats,
    ) {
        let cell = c.cell;
        let mut run = Vec::new();
        let mut ids = Vec::new();
        for a in c.actors {
            let id = a.spec.reference;
            ids.push(id);
            let known = Known {
                spec: a.spec.clone(),
                scale: a.scale,
                recipe: a.recipe.clone(),
                places: a.places.clone(),
                home: a.home,
            };
            self.known.insert(id, known);
            if self.away.contains_key(&id) {
                if let Some(h) = host.as_deref_mut() {
                    h.set_away(id, true);
                }
                continue;
            }
            let runtime = host.as_deref().and_then(ScriptHost::runtime);
            if runtime.is_some_and(|rt| rt.is_disabled(id)) {
                continue;
            }
            let mut a = a;
            if let Some(p) = runtime.and_then(|rt| rt.placement(id)) {
                a.spec.feet = Vec3::from(p.position);
                a.spec.yaw = yaw_of(p.angle);
            }
            let place = self
                .known
                .get(&id)
                .and_then(|k| Self::chosen_place(k, id, runtime, time));
            if let (Some(h), Some(here), Some(place)) = (host.as_deref_mut(), self.here, place) {
                if place.space != here {
                    let yaw = a.spec.yaw;
                    self.move_away(id, place, yaw, h);
                    stats.moved += 1;
                    continue;
                }
                if place.at.distance(a.spec.feet) > place.radius + self.cfg.load_snap {
                    a.spec.feet = place.at;
                    stats.moved += 1;
                }
            }
            run.push(a);
        }
        self.cell_actors.insert(cell, ids);
        self.driver.add_cell(CellAi {
            cell,
            navmeshes: c.navmeshes,
            actors: run,
        });
    }

    /// Moves `actor` to `place` (see the module docs): out of the AI and
    /// the shown cell; away, or home when the place is in its record's
    /// space.
    fn move_away(&mut self, actor: GlobalFormId, place: Place, yaw: f32, host: &mut ScriptHost) {
        self.driver.remove_actor(actor);
        self.written.remove(&actor);
        self.bound.remove(&actor);
        // The runtime first: the host shows what it says.
        if let Some(rt) = host.runtime_mut() {
            rt.set_reference_placement(actor, place.at.to_array(), angle_of_yaw(yaw));
        }
        host.leave(actor);
        let home = self.known.get(&actor).and_then(|k| k.home);
        if home == Some(place.space) {
            self.away.remove(&actor);
            host.set_away(actor, false);
        } else {
            host.set_away(actor, true);
            self.away.insert(
                actor,
                Away {
                    space: place.space,
                    at: place.at,
                    yaw,
                    cell: place.cell,
                },
            );
        }
    }

    /// The host key and cell id for a point of the space shown, when that
    /// cell is shown.
    fn shown_cell(&self, world: &World<'_>, away: &Away) -> Option<(GlobalFormId, CellKey)> {
        match self.here? {
            SpaceKey::Interior(c) => {
                if away.space != SpaceKey::Interior(c) {
                    return None;
                }
                Some((c, *self.active.get(&c)?))
            }
            SpaceKey::Exterior(ws) => {
                if away.space != SpaceKey::Exterior(ws) {
                    return None;
                }
                let (x, y) = grid_of(away.at.truncate());
                let c = world.exterior_id(ws, x, y)?;
                Some((c, *self.active.get(&c)?))
            }
        }
    }

    /// Actors away whose place is in a shown cell start visiting it.
    fn start_visits(&mut self, world: &World<'_>, host: Option<&mut ScriptHost>) -> usize {
        let Some(h) = host else {
            return 0;
        };
        let mut started = 0;
        let mut ids: Vec<GlobalFormId> = self.away.keys().copied().collect();
        ids.sort_unstable();
        for id in ids {
            if self.driver.ai.actor(id).is_some() {
                continue;
            }
            let (Some(w), Some(k)) = (self.away.get(&id).copied(), self.known.get(&id)) else {
                continue;
            };
            let Some((cell, key)) = self.shown_cell(world, &w) else {
                continue;
            };
            if h.runtime().is_some_and(|rt| rt.is_disabled(id)) {
                continue;
            }
            let r = CellRef {
                id,
                draw: Some(Draw {
                    model: actor_key(id),
                    transform: Transform {
                        position: w.at.to_array(),
                        rotation: angle_of_yaw(w.yaw),
                        scale: k.scale,
                    },
                    actor: k.recipe.clone(),
                }),
                light: None,
                enable_parent: None,
                initially_disabled: false,
                activatable: true,
                base: None,
                teleport: None,
                door: false,
            };
            if let Some(rt) = h.runtime_mut() {
                rt.set_reference_placement(id, w.at.to_array(), angle_of_yaw(w.yaw));
            }
            if !h.visit(key, r) {
                continue;
            }
            let mut spec = k.spec.clone();
            spec.feet = w.at;
            spec.yaw = w.yaw;
            spec.cell = Some(cell);
            self.driver.add_actor(spec, k.scale);
            started += 1;
        }
        started
    }

    /// Scripts moved or disabled running actors: the AI follows.
    fn follow_runtime(&mut self, host: Option<&mut ScriptHost>) {
        let Some(rt) = host.and_then(|h| h.runtime()) else {
            return;
        };
        let mut gone = Vec::new();
        let mut moved = Vec::new();
        for a in self.driver.ai.actors() {
            let id = a.reference;
            if rt.is_disabled(id) {
                gone.push(id);
                continue;
            }
            if let (Some(&(was, _)), Some(now)) = (self.written.get(&id), rt.position(id)) {
                let now = Vec3::from(now);
                if now.distance(was) > 1.0 {
                    moved.push((id, now));
                }
            }
        }
        for id in gone {
            self.driver.remove_actor(id);
            self.written.remove(&id);
        }
        for (id, at) in moved {
            self.driver.ai.teleport(id, at);
            self.written.insert(id, (at, 0.0));
        }
    }

    /// Where the running actors are goes to the runtime.
    fn write_back(&mut self, host: Option<&mut ScriptHost>) {
        let Some(rt) = host.and_then(ScriptHost::runtime_mut) else {
            return;
        };
        for a in self.driver.ai.actors() {
            let (feet, yaw) = (a.feet(), a.yaw());
            let same = self
                .written
                .get(&a.reference)
                .is_some_and(|&(p, y)| p.distance_squared(feet) < 0.01 && (y - yaw).abs() < 1e-4);
            if !same {
                rt.set_reference_placement(a.reference, feet.to_array(), angle_of_yaw(yaw));
                self.written.insert(a.reference, (feet, yaw));
            }
        }
    }

    /// The place of a running actor's package when it is in another
    /// space.
    fn elsewhere(&self, a: &sky_ai::AiActor) -> Option<Place> {
        let here = self.here?;
        let p = a.package()?;
        let k = self.known.get(&a.reference)?;
        let i = k.spec.packages.iter().position(|q| q.id == p.id)?;
        k.places
            .get(i)
            .copied()
            .flatten()
            .filter(|pl| pl.space != here)
    }

    /// Running actors whose package is in another space go (see the
    /// module docs).
    fn leave_for_elsewhere(
        &mut self,
        host: Option<&mut ScriptHost>,
        player: Vec3,
        dt: f32,
    ) -> usize {
        let Some(h) = host else {
            return 0;
        };
        let mut go = Vec::new();
        let mut bound = HashMap::new();
        for a in self.driver.ai.actors() {
            let Some(place) = self.elsewhere(a) else {
                continue;
            };
            let feet = a.feet();
            let far = feet.distance(player) > self.cfg.ai.full_radius;
            let mut doors = self.ways.doors.iter().filter(|d| d.to == place.space);
            let no_door = doors.clone().next().is_none();
            let at_door = doors.any(|d| feet.distance(d.door) <= self.cfg.door_reach);
            let waited = self.bound.get(&a.reference).copied().unwrap_or(0.0) + dt;
            if far || no_door || at_door || waited >= self.cfg.door_patience {
                go.push((a.reference, place, a.yaw()));
            } else {
                bound.insert(a.reference, waited);
            }
        }
        self.bound = bound;
        let n = go.len();
        for (id, place, yaw) in go {
            self.move_away(id, place, yaw, h);
        }
        n
    }

    /// Low detail for actors away and not running: their package is
    /// chosen again and they move to its place (see the module docs).
    fn offscreen(&mut self, host: Option<&mut ScriptHost>, time: &GameTime) -> usize {
        let Some(h) = host else {
            return 0;
        };
        let mut moves = Vec::new();
        for (&id, w) in &self.away {
            if self.driver.ai.actor(id).is_some() {
                continue;
            }
            let Some(k) = self.known.get(&id) else {
                continue;
            };
            let Some(place) = Self::chosen_place(k, id, h.runtime(), time) else {
                continue;
            };
            if place.space != w.space || place.at.distance(w.at) > 1.0 {
                moves.push((id, place, w.yaw));
            }
        }
        moves.sort_unstable_by_key(|m| m.0);
        let n = moves.len();
        for (id, place, yaw) in moves {
            self.move_away(id, place, yaw, h);
        }
        n
    }

    /// Actors of shown cells that are not running and not away (enabled
    /// since, or back home) start running.
    fn recheck(&mut self, host: Option<&mut ScriptHost>) {
        let runtime = host.as_deref().and_then(ScriptHost::runtime);
        let mut start = Vec::new();
        for ids in self.cell_actors.values() {
            for &id in ids {
                if self.away.contains_key(&id) || self.driver.ai.actor(id).is_some() {
                    continue;
                }
                if runtime.is_some_and(|rt| rt.is_disabled(id)) {
                    continue;
                }
                let Some(k) = self.known.get(&id) else {
                    continue;
                };
                let mut spec = k.spec.clone();
                if let Some(p) = runtime.and_then(|rt| rt.placement(id)) {
                    spec.feet = Vec3::from(p.position);
                    spec.yaw = yaw_of(p.angle);
                }
                start.push((spec, k.scale));
            }
        }
        for (spec, scale) in start {
            self.driver.add_actor(spec, scale);
        }
    }

    /// The draw transform of a running actor (tests, headless renders).
    pub fn matrix_of(&self, actor: GlobalFormId) -> Option<glam::Mat4> {
        let a = self.driver.ai.actor(actor)?;
        Some(actor_matrix(
            a.feet(),
            a.yaw(),
            self.driver.scale(actor).unwrap_or(1.0),
        ))
    }
}
