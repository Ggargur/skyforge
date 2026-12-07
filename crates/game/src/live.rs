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
//! drops its navmeshes and actors. Nothing is read on the frame, and a
//! frame never waits for a read. While the script runtime is still
//! starting, reads wait, so packages are chosen with their conditions
//! from the start.
//!
//! The host holds back the actors of a cell that loads
//! ([`ScriptHost::set_hold_actors`]) until their read arrives and each is
//! placed: one that is elsewhere never shows at its record's spot, and
//! one placed again shows there at once. Actors whose read never arrives
//! stay hidden.
//!
//! # Where an actor is
//!
//! The runtime owns it: a position and the cell holding it
//! ([`Runtime::parent_cell`], `GetParentCell`). The AI writes both when
//! it moves an actor to another space ([`Runtime::set_reference_location`]);
//! a script's `MoveTo` sets both too. An actor is *away* when that cell is
//! not in its record's space: it is hidden in its own cell
//! ([`ScriptHost::set_away`]), and when a cell of the space shown holds
//! its position it shows there ([`ScriptHost::visit`]) and runs. What
//! [`LiveAi::away`] lists is rebuilt from the runtime whenever a cell
//! loads or a script moves the actor, so a script always wins.
//!
//! # Places in another space
//!
//! Each package's place is resolved from the records to a space and a
//! point ([`Place`]). The method, after UESP and the CK wiki ("AI
//! packages" run offscreen at low process, `Actor.MoveToPackageLocation`):
//!
//! - **On load**: an actor whose package (schedule and conditions now)
//!   sends it to another space is moved there at once: it was not
//!   loaded, so it has been there all along ("teleport when unloaded").
//!   It never shows in its own cell.
//! - **Running**: when the package of a running actor sends it to another
//!   space, it walks to the shown load door toward that space whose far
//!   side is nearest the place ([`Ways`], [`AiHost::way_to`]) and moves
//!   when it reaches it ([`LiveConfig::door_reach`]). It also moves when
//!   the player is farther than [`LiveConfig::pop_radius`]; with no door
//!   and the player near, it waits.
//! - **Offstage** (away, or at home in a cell no longer shown,
//!   [`LiveAi::offstage`]): a few such actors a frame
//!   ([`LiveConfig::offscreen_per_frame`], in turn) have their package
//!   chosen again; when it changed, the
//!   actor moves to the new place at once (low detail: no travel time).
//!   A script's move holds until the package changes.
//! - **Arriving near the player**: an actor never appears or vanishes
//!   within [`LiveConfig::pop_radius`] of the player. A move into the
//!   shown space near the player puts the actor at a shown load door
//!   from the space it is in, and it walks to its place; with no such
//!   door the move waits until the player is farther.
//! - Actors sent to one place stand apart ([`LiveConfig::spread`]).
//!
//! # Unverified
//!
//! - Moving is instant away from the player: the original's low-process
//!   travel along the navmesh/door graph (`NAVI`) over time is not done.
//! - "In view" is a distance ([`LiveConfig::pop_radius`]), not a line of
//!   sight test.
//! - Only actors whose cell has loaded once are moved: the original also
//!   runs persistent actors of cells never loaded.
//! - An actor going home to a cell of the shown space that is not shown
//!   stays hidden until that cell loads.
//! - A load door counts as reached within [`LiveConfig::door_reach`].
//! - Non-persistent actors move like persistent ones. A visitor keeps its
//!   record's draw.
//! - Actors sent to one place stand on a spiral around it, not on the
//!   cell's beds or markers.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Bound;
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
use crate::ai::{
    AiDriver, AiFrame, CellAi, Place, WayOut, Ways, actor_matrix, space_of_cell, yaw_of,
};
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
    /// Actors away whose package is chosen again each frame, in turn.
    pub offscreen_per_frame: usize,
    /// An actor this close to a load door toward its package's space
    /// goes through.
    pub door_reach: f32,
    /// No actor appears or vanishes this close to the player (see the
    /// module docs).
    pub pop_radius: f32,
    /// On load, an actor farther than this past its package location's
    /// radius stands at the location instead (unless a script moved it).
    pub load_snap: f32,
    /// How far apart actors sent to one place stand.
    pub spread: f32,
}

impl Default for LiveConfig {
    fn default() -> Self {
        LiveConfig {
            ai: AiConfig::default(),
            capsule: PlayerConfig::default(),
            offscreen_per_frame: 8,
            door_reach: 160.0,
            pop_radius: 8192.0,
            load_snap: 512.0,
            spread: 64.0,
        }
    }
}

/// An actor that is not running: out of its record's space, or at home
/// in a cell not shown. Where it is (as the runtime says) and why.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Away {
    /// Out of its record's space (else at home, its cell not shown).
    pub out: bool,
    pub space: SpaceKey,
    pub at: Vec3,
    pub yaw: f32,
    /// The cell holding it.
    pub cell: Option<GlobalFormId>,
    /// The place it was sent to (it may stand apart from it).
    pub target: Vec3,
    /// The package that sent it there (a script's move: the package of
    /// then).
    pub package: Option<GlobalFormId>,
}

/// What was read about an actor, kept while its cell is shown or while
/// it is away (an actor away needs it when its own cell is not loaded).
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

/// Away actors kept at most: past it, those of other spaces whose own
/// cell is not shown are forgotten (the runtime still knows where they
/// are; their cell's next load finds them away again).
const AWAY_LIMIT: usize = 2048;

/// The AI of the shown cells. See the module docs.
pub struct LiveAi {
    pub driver: AiDriver,
    cfg: LiveConfig,
    requests: Sender<GlobalFormId>,
    results: Receiver<(GlobalFormId, Option<CellAi>)>,
    /// Reads that arrived and are not applied yet (None: it failed).
    held: Vec<(GlobalFormId, Option<CellAi>)>,
    /// Shown cells and their host keys.
    active: HashMap<GlobalFormId, CellKey>,
    /// Cells asked for and not read yet.
    pending: HashSet<GlobalFormId>,
    /// The actors each shown cell's records place there.
    cell_actors: HashMap<GlobalFormId, Vec<GlobalFormId>>,
    known: HashMap<GlobalFormId, Known>,
    away: BTreeMap<GlobalFormId, Away>,
    /// Actors shown in a cell they visit.
    visiting: HashSet<GlobalFormId>,
    /// Where each running actor was last written to the runtime.
    written: HashMap<GlobalFormId, (Vec3, f32)>,
    here: Option<SpaceKey>,
    ways: Ways,
    /// The host's doors version and the space `ways` was built for.
    ways_for: Option<(u64, Option<SpaceKey>)>,
    /// The last away actor whose package was chosen again.
    cursor: Option<GlobalFormId>,
    /// Visits and starts to look for (cells, away actors or scripts
    /// changed).
    dirty: bool,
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

/// The space the runtime has `id` in.
fn space_now(world: &World<'_>, rt: &Runtime, id: GlobalFormId) -> Option<SpaceKey> {
    space_of_cell(world, rt.parent_cell(id)?)
}

/// The cell of `space` holding `at`: the interior itself, or the grid
/// cell of the worldspace.
fn cell_at(world: &World<'_>, space: SpaceKey, at: Vec3) -> Option<GlobalFormId> {
    match space {
        SpaceKey::Interior(c) => Some(c),
        SpaceKey::Exterior(ws) => {
            let (x, y) = grid_of(at.truncate());
            world.exterior_id(ws, x, y)
        }
    }
}

/// Moves `id` in the runtime to `at` in `space` (the cell holding it, else
/// `fallback`); the cell it ends in.
fn put(
    world: &World<'_>,
    rt: &mut Runtime,
    id: GlobalFormId,
    space: SpaceKey,
    at: Vec3,
    yaw: f32,
    fallback: Option<GlobalFormId>,
) -> Option<GlobalFormId> {
    let cell = cell_at(world, space, at).or(fallback);
    match cell {
        Some(c) => rt.set_reference_location(id, at.to_array(), angle_of_yaw(yaw), c),
        None => rt.set_reference_placement(id, at.to_array(), angle_of_yaw(yaw)),
    };
    cell
}

/// The `k`th point of a spiral around `at` (`k = 0` is `at`).
fn spread_point(at: Vec3, k: usize, step: f32) -> Vec3 {
    if k == 0 {
        return at;
    }
    let k = k as f32;
    let angle = k * 2.399_963;
    at + Vec3::new(angle.cos(), angle.sin(), 0.0) * step * k.sqrt()
}

impl LiveAi {
    /// Reads cells of `world` on a worker thread; an error when the
    /// thread cannot start (run without the AI then).
    pub fn for_world(world: Arc<World<'static>>, cfg: LiveConfig) -> std::io::Result<LiveAi> {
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
    pub fn new(cfg: LiveConfig, reader: CellReader) -> std::io::Result<LiveAi> {
        let (requests, rx) = channel::<GlobalFormId>();
        let (tx, results) = channel();
        std::thread::Builder::new()
            .name("ai-cells".to_owned())
            .spawn(move || {
                while let Ok(cell) = rx.recv() {
                    if tx.send((cell, reader(cell))).is_err() {
                        break;
                    }
                }
            })?;
        Ok(LiveAi {
            driver: AiDriver::new(cfg.ai),
            cfg,
            requests,
            results,
            held: Vec::new(),
            active: HashMap::new(),
            pending: HashSet::new(),
            cell_actors: HashMap::new(),
            known: HashMap::new(),
            away: BTreeMap::new(),
            visiting: HashSet::new(),
            written: HashMap::new(),
            here: None,
            ways: Ways::default(),
            ways_for: None,
            cursor: None,
            dirty: false,
            stats: LiveStats::default(),
        })
    }

    /// Has `host` hold back the actors of the cells that load until the
    /// AI placed them (call before cells load; [`LiveAi::update`] does it
    /// too).
    pub fn attach(&self, host: &mut ScriptHost) {
        host.set_hold_actors(true);
    }

    pub fn stats(&self) -> LiveStats {
        self.stats
    }

    /// Where an actor out of its record's space is.
    pub fn away(&self, actor: GlobalFormId) -> Option<Away> {
        self.away.get(&actor).copied().filter(|w| w.out)
    }

    /// Where an actor not running is kept: away, or at home in a cell
    /// not shown (its package is still chosen offscreen).
    pub fn offstage(&self, actor: GlobalFormId) -> Option<Away> {
        self.away.get(&actor).copied()
    }

    /// Whether an actor is shown in a cell it visits.
    pub fn is_visiting(&self, actor: GlobalFormId) -> bool {
        self.visiting.contains(&actor)
    }

    /// Cells asked for and not applied yet.
    pub fn pending(&self) -> usize {
        self.pending.len() + self.held.len()
    }

    /// Actors whose records are kept.
    pub fn known(&self) -> usize {
        self.known.len()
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
        if self.here != here {
            self.here = here;
            self.dirty = true;
        }
        if self.sync_cells(cells) {
            self.dirty = true;
        }
        self.poll_reads();
        if let Some(h) = host.as_deref_mut() {
            h.set_hold_actors(true);
        }
        let starting = host.as_deref().is_some_and(|h| !h.is_running());
        if !starting {
            self.refresh_ways(world, host.as_deref(), here);
            for (cell, read) in std::mem::take(&mut self.held) {
                self.add_cell(world, cell, read, host.as_deref_mut(), &time, &mut stats);
            }
            self.follow_scripts(world, host.as_deref_mut(), &time);
            if std::mem::take(&mut self.dirty) {
                stats.visits = self.start_visits(world, host.as_deref_mut());
                self.recheck(host.as_deref());
            }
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
            stats.moved += self.leave_for_elsewhere(world, host.as_deref_mut(), player);
            stats.moved += self.offscreen(world, host, &time, player);
            self.bound_away();
        }
        for (key, m, pose) in self.driver.motions() {
            scene.set_actor_motion(key, m, Some(pose));
        }
        stats.away = self.away.values().filter(|w| w.out).count();
        stats.time = t0.elapsed();
        self.stats = stats;
        stats
    }

    /// Rebuilds the ways out when the shown doors or the space changed.
    fn refresh_ways(
        &mut self,
        world: &World<'_>,
        host: Option<&ScriptHost>,
        here: Option<SpaceKey>,
    ) {
        let version = host.map_or(0, ScriptHost::doors_version);
        if self.ways_for == Some((version, here)) {
            return;
        }
        self.ways_for = Some((version, here));
        self.ways = match host {
            Some(h) => ways_of(world, h, here),
            None => Ways {
                here,
                doors: Vec::new(),
            },
        };
    }

    /// Follows the shown cells: reads the new ones, drops the gone ones.
    /// Whether the set changed.
    fn sync_cells(&mut self, cells: &[(GlobalFormId, CellKey)]) -> bool {
        let mut changed = false;
        let gone: Vec<GlobalFormId> = self
            .active
            .keys()
            .filter(|c| !cells.iter().any(|(n, _)| n == *c))
            .copied()
            .collect();
        for cell in gone {
            self.drop_cell(cell);
            changed = true;
        }
        for &(cell, key) in cells {
            if self.active.insert(cell, key).is_none() && self.pending.insert(cell) {
                changed = true;
                // The worker lives as long as the receiver; a send can
                // only fail once it died, and then nothing loads.
                let _ = self.requests.send(cell);
            }
        }
        changed
    }

    fn drop_cell(&mut self, cell: GlobalFormId) {
        self.active.remove(&cell);
        self.pending.remove(&cell);
        self.held.retain(|c| c.0 != cell);
        // Visitors keep where they got to (the runtime has it); actors at
        // home stay offstage, their package chosen offscreen.
        for a in self.driver.ai.actors() {
            if a.cell != Some(cell) {
                continue;
            }
            self.written.remove(&a.reference);
            self.visiting.remove(&a.reference);
            if let Some(w) = self.away.get_mut(&a.reference) {
                w.at = a.feet();
                w.yaw = a.yaw();
                continue;
            }
            let Some(space) = self.known.get(&a.reference).and_then(|k| k.home) else {
                continue;
            };
            self.away.insert(
                a.reference,
                Away {
                    out: false,
                    space,
                    at: a.feet(),
                    yaw: a.yaw(),
                    cell: Some(cell),
                    target: a.feet(),
                    package: a.package().map(|p| p.id),
                },
            );
        }
        self.driver.remove_cell(cell);
        // The records of its actors go, unless away.
        for id in self.cell_actors.remove(&cell).unwrap_or_default() {
            if !self.away.contains_key(&id) {
                self.known.remove(&id);
            }
        }
    }

    fn poll_reads(&mut self) {
        while let Ok((cell, read)) = self.results.try_recv() {
            if !self.pending.remove(&cell) || !self.active.contains_key(&cell) {
                continue;
            }
            self.held.push((cell, read));
        }
    }

    /// The package `actor` would run now and its place.
    fn chosen(
        known: &Known,
        actor: GlobalFormId,
        runtime: Option<&Runtime>,
        time: &GameTime,
    ) -> Option<(GlobalFormId, Option<Place>)> {
        let i = sky_ai::select(&known.spec.packages, time, |p| {
            runtime.is_some_and(|rt| rt.conditions_pass(actor, &p.conditions))
        })?;
        let id = known.spec.packages.get(i)?.id;
        Some((id, known.places.get(i).copied().flatten()))
    }

    /// Where the runtime has an actor away, with the package chosen now.
    fn away_from_runtime(
        &self,
        rt: &Runtime,
        id: GlobalFormId,
        space: SpaceKey,
        time: &GameTime,
    ) -> Away {
        let p = rt.placement(id).unwrap_or_default();
        let at = Vec3::from(p.position);
        let package = self
            .known
            .get(&id)
            .and_then(|k| Self::chosen(k, id, Some(rt), time))
            .map(|c| c.0);
        let home = self.known.get(&id).and_then(|k| k.home);
        Away {
            out: home != Some(space),
            space,
            at,
            yaw: yaw_of(p.angle),
            cell: rt.parent_cell(id),
            target: at,
            package,
        }
    }

    /// A read cell arrived: its navmeshes go to the AI and its actors are
    /// placed (see the module docs), then shown.
    fn add_cell(
        &mut self,
        world: &World<'_>,
        cell: GlobalFormId,
        read: Option<CellAi>,
        mut host: Option<&mut ScriptHost>,
        time: &GameTime,
        stats: &mut LiveStats,
    ) {
        let key = self.active.get(&cell).copied();
        let Some(c) = read else {
            if let (Some(h), Some(k)) = (host, key) {
                h.release_cell(k);
            }
            return;
        };
        let mut run = Vec::new();
        let mut ids = Vec::new();
        for a in c.actors {
            let id = a.spec.reference;
            ids.push(id);
            let record_feet = a.spec.feet;
            self.known.insert(
                id,
                Known {
                    spec: a.spec.clone(),
                    scale: a.scale,
                    recipe: a.recipe.clone(),
                    places: a.places.clone(),
                    home: a.home,
                },
            );
            let Some(h) = host.as_deref_mut() else {
                run.push(a);
                continue;
            };
            let Some(rt) = h.runtime() else {
                run.push(a);
                continue;
            };
            let now = space_now(world, rt, id);
            if now.is_some() && now != a.home {
                // The runtime has it elsewhere (moved before, by the AI or
                // a script): away.
                let Some(space) = now else { continue };
                let w = self.away_from_runtime(rt, id, space, time);
                self.away.insert(id, w);
                h.set_away(id, true);
                h.release(id);
                self.dirty = true;
                continue;
            }
            let disabled = rt.is_disabled(id);
            let placement = rt.placement(id);
            let chosen = self
                .known
                .get(&id)
                .and_then(|k| Self::chosen(k, id, Some(rt), time));
            if self.away.remove(&id).is_some() {
                h.set_away(id, false);
            }
            if disabled {
                continue;
            }
            let mut a = a;
            if let Some(p) = placement {
                a.spec.feet = Vec3::from(p.position);
                a.spec.yaw = yaw_of(p.angle);
            }
            if let Some((package, Some(place))) = chosen {
                if Some(place.space) != a.home {
                    // Not loaded until now: it has been there all along.
                    self.move_hidden(world, h, id, place, Some(package), a.spec.yaw);
                    stats.moved += 1;
                    continue;
                }
                let far = place.at.distance(a.spec.feet) > place.radius + self.cfg.load_snap;
                let unmoved = a.spec.feet.distance(record_feet) < 1.0;
                if far && unmoved {
                    if let Some(rt) = h.runtime_mut() {
                        put(world, rt, id, place.space, place.at, a.spec.yaw, place.cell);
                    }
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
        if let (Some(h), Some(k)) = (host, key) {
            h.release_cell(k);
        }
    }

    /// Moves `actor` to `place` at once, out of the AI and any cell it is
    /// shown in: away, or home when the place is in its record's space.
    /// Only for an actor the player does not see go or come (see the
    /// module docs).
    fn move_hidden(
        &mut self,
        world: &World<'_>,
        host: &mut ScriptHost,
        actor: GlobalFormId,
        place: Place,
        package: Option<GlobalFormId>,
        yaw: f32,
    ) {
        self.driver.remove_actor(actor);
        self.written.remove(&actor);
        if self.visiting.remove(&actor) {
            host.leave(actor);
        }
        let home = self.known.get(&actor).and_then(|k| k.home);
        let at_home = home == Some(place.space);
        let at = if at_home {
            place.at
        } else {
            let k = self
                .away
                .iter()
                .filter(|(o, w)| {
                    **o != actor && w.space == place.space && w.target.distance(place.at) < 1.0
                })
                .count();
            spread_point(place.at, k, self.cfg.spread)
        };
        // The runtime first: the host shows what it says.
        let cell = host
            .runtime_mut()
            .and_then(|rt| put(world, rt, actor, place.space, at, yaw, place.cell));
        host.set_away(actor, !at_home);
        if at_home && self.home_shown(actor) {
            // Its cell is shown: it runs there (`recheck`).
            self.away.remove(&actor);
        } else {
            self.away.insert(
                actor,
                Away {
                    out: !at_home,
                    space: place.space,
                    at,
                    yaw,
                    cell,
                    target: place.at,
                    package,
                },
            );
        }
        self.dirty = true;
    }

    /// Whether the cell `actor`'s record places it in is shown.
    fn home_shown(&self, actor: GlobalFormId) -> bool {
        self.cell_actors.values().any(|ids| ids.contains(&actor))
    }

    /// Moves an actor that is not shown to `place`, unless the player
    /// would see it appear: a place of the space shown near the player is
    /// reached through a shown load door from the space the actor is in
    /// (it stands at the door and walks), else the move waits. Whether
    /// it moved.
    #[allow(clippy::too_many_arguments)]
    fn arrive(
        &mut self,
        world: &World<'_>,
        host: &mut ScriptHost,
        actor: GlobalFormId,
        place: Place,
        package: Option<GlobalFormId>,
        yaw: f32,
        from: Option<SpaceKey>,
        player: Vec3,
    ) -> bool {
        let near =
            self.here == Some(place.space) && place.at.distance(player) <= self.cfg.pop_radius;
        if !near {
            self.move_hidden(world, host, actor, place, package, yaw);
            return true;
        }
        let door = from.and_then(|from| {
            self.ways
                .doors
                .iter()
                .filter(|d| d.to == from)
                .min_by(|a, b| {
                    a.door
                        .distance_squared(place.at)
                        .total_cmp(&b.door.distance_squared(place.at))
                })
                .map(|d| d.door)
        });
        let Some(door) = door else {
            return false;
        };
        let inside = Place {
            space: place.space,
            at: door,
            cell: None,
            radius: 0.0,
        };
        self.move_hidden(world, host, actor, inside, package, yaw);
        if let Some(w) = self.away.get_mut(&actor) {
            w.target = place.at;
        }
        true
    }

    /// The host key and cell id for a point of the space shown, when that
    /// cell is shown.
    fn shown_cell(&self, world: &World<'_>, away: &Away) -> Option<(GlobalFormId, CellKey)> {
        let here = self.here?;
        if away.space != here {
            return None;
        }
        let c = cell_at(world, here, away.at)?;
        Some((c, *self.active.get(&c)?))
    }

    /// Actors away whose place is in a shown cell start visiting it.
    fn start_visits(&mut self, world: &World<'_>, host: Option<&mut ScriptHost>) -> usize {
        let Some(h) = host else {
            return 0;
        };
        let visits: Vec<(GlobalFormId, Away, GlobalFormId, CellKey)> = self
            .away
            .iter()
            .filter(|(id, w)| w.out && self.driver.ai.actor(**id).is_none())
            .filter_map(|(&id, w)| {
                let (cell, key) = self.shown_cell(world, w)?;
                Some((id, *w, cell, key))
            })
            .collect();
        let mut started = 0;
        for (id, w, cell, key) in visits {
            if h.runtime().is_some_and(|rt| rt.is_disabled(id)) {
                continue;
            }
            let Some(k) = self.known.get(&id) else {
                continue;
            };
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
            let mut spec = k.spec.clone();
            let scale = k.scale;
            if let Some(rt) = h.runtime_mut() {
                rt.set_reference_location(id, w.at.to_array(), angle_of_yaw(w.yaw), cell);
            }
            if !h.visit(key, r) {
                continue;
            }
            spec.feet = w.at;
            spec.yaw = w.yaw;
            spec.cell = Some(cell);
            self.driver.add_actor(spec, scale);
            self.visiting.insert(id);
            if let Some(a) = self.away.get_mut(&id) {
                a.cell = Some(cell);
            }
            started += 1;
        }
        started
    }

    /// Scripts moved, disabled or enabled actors the AI knows: the AI
    /// follows the runtime (a script always wins).
    fn follow_scripts(
        &mut self,
        world: &World<'_>,
        host: Option<&mut ScriptHost>,
        time: &GameTime,
    ) {
        let Some(h) = host else {
            return;
        };
        let changed: Vec<GlobalFormId> = h
            .script_changes()
            .iter()
            .copied()
            .filter(|id| self.known.contains_key(id))
            .collect();
        for id in changed {
            self.dirty = true;
            let Some(rt) = h.runtime() else {
                return;
            };
            let running = self.driver.ai.actor(id).is_some();
            if rt.is_disabled(id) {
                if running {
                    self.driver.remove_actor(id);
                    self.written.remove(&id);
                }
                continue;
            }
            let Some(p) = rt.placement(id) else {
                continue;
            };
            let at = Vec3::from(p.position);
            let space = space_now(world, rt, id);
            if running && space == self.here {
                // Moved within the space shown.
                let was = self.written.get(&id).map(|w| w.0);
                if was.is_none_or(|w| w.distance(at) > 1.0) {
                    self.driver.ai.teleport(id, at);
                    self.written.insert(id, (at, yaw_of(p.angle)));
                }
                if let Some(w) = self.away.get_mut(&id) {
                    w.at = at;
                    w.target = at;
                }
                continue;
            }
            // Moved to another space, or moved while not running.
            let away = space.map(|s| self.away_from_runtime(rt, id, s, time));
            let moved = match (self.away.get(&id), &away) {
                (Some(old), Some(new)) => old.space != new.space || old.at.distance(new.at) > 1.0,
                _ => true,
            };
            if !moved {
                continue;
            }
            if running {
                self.driver.remove_actor(id);
                self.written.remove(&id);
            }
            if self.visiting.remove(&id) {
                h.leave(id);
            }
            h.set_away(id, away.is_some_and(|w| w.out));
            match away {
                Some(w) if w.out || !self.home_shown(id) => {
                    self.away.insert(id, w);
                }
                _ => {
                    self.away.remove(&id);
                }
            }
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
    /// space, with the package.
    fn elsewhere(&self, a: &sky_ai::AiActor) -> Option<(GlobalFormId, Place)> {
        let here = self.here?;
        let p = a.package()?;
        let k = self.known.get(&a.reference)?;
        let i = k.spec.packages.iter().position(|q| q.id == p.id)?;
        let place = k.places.get(i).copied().flatten()?;
        (place.space != here).then_some((p.id, place))
    }

    /// Running actors whose package is in another space go through the
    /// door they reached, or when the player is far (see the module
    /// docs).
    fn leave_for_elsewhere(
        &mut self,
        world: &World<'_>,
        host: Option<&mut ScriptHost>,
        player: Vec3,
    ) -> usize {
        let Some(h) = host else {
            return 0;
        };
        let mut go = Vec::new();
        for a in self.driver.ai.actors() {
            let Some((package, place)) = self.elsewhere(a) else {
                continue;
            };
            let feet = a.feet();
            let far = feet.distance(player) > self.cfg.pop_radius;
            let at_door = self
                .ways
                .doors
                .iter()
                .any(|d| d.to == place.space && feet.distance(d.door) <= self.cfg.door_reach);
            if far || at_door {
                go.push((a.reference, place, package, a.yaw()));
            }
        }
        let n = go.len();
        for (id, place, package, yaw) in go {
            self.move_hidden(world, h, id, place, Some(package), yaw);
        }
        n
    }

    /// Low detail for a few actors away and not running a frame, in turn:
    /// their package is chosen again, and when it changed they move to
    /// its place (see the module docs).
    fn offscreen(
        &mut self,
        world: &World<'_>,
        host: Option<&mut ScriptHost>,
        time: &GameTime,
        player: Vec3,
    ) -> usize {
        let Some(h) = host else {
            return 0;
        };
        let n = self.cfg.offscreen_per_frame.min(self.away.len());
        let mut turn: Vec<GlobalFormId> = Vec::with_capacity(n);
        let after = self.cursor.map_or(Bound::Unbounded, Bound::Excluded);
        turn.extend(
            self.away
                .range((after, Bound::Unbounded))
                .map(|(id, _)| *id)
                .take(n),
        );
        if turn.len() < n {
            let first = turn.first().copied();
            turn.extend(
                self.away
                    .keys()
                    .copied()
                    .take_while(|id| Some(*id) != first && Some(*id) <= self.cursor)
                    .take(n - turn.len()),
            );
        }
        self.cursor = turn.last().copied();
        let mut moved = 0;
        for id in turn {
            if self.driver.ai.actor(id).is_some() {
                continue;
            }
            let (Some(w), Some(k)) = (self.away.get(&id).copied(), self.known.get(&id)) else {
                continue;
            };
            let rt = h.runtime();
            if rt.is_some_and(|rt| rt.is_disabled(id)) {
                continue;
            }
            let Some((package, place)) = Self::chosen(k, id, rt, time) else {
                continue;
            };
            if w.package == Some(package) {
                continue;
            }
            let Some(place) = place.filter(|p| p.space != w.space || p.at.distance(w.target) > 1.0)
            else {
                if let Some(w) = self.away.get_mut(&id) {
                    w.package = Some(package);
                }
                continue;
            };
            if self.arrive(
                world,
                h,
                id,
                place,
                Some(package),
                w.yaw,
                Some(w.space),
                player,
            ) {
                moved += 1;
            }
        }
        moved
    }

    /// Actors of shown cells that are not running and not away (enabled
    /// since, or back home) start running.
    fn recheck(&mut self, host: Option<&ScriptHost>) {
        let runtime = host.and_then(ScriptHost::runtime);
        let mut start = Vec::new();
        for ids in self.cell_actors.values() {
            for &id in ids {
                if self.away.contains_key(&id) || self.driver.ai.actor(id).is_some() {
                    continue;
                }
                if runtime.is_some_and(|rt| rt.is_disabled(id))
                    || host.is_some_and(|h| h.is_held(id))
                {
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

    /// Forgets away actors past [`AWAY_LIMIT`]: those of other spaces
    /// whose own cell is not shown.
    fn bound_away(&mut self) {
        if self.away.len() <= AWAY_LIMIT {
            return;
        }
        let shown: HashSet<GlobalFormId> = self.cell_actors.values().flatten().copied().collect();
        let here = self.here;
        let drop: Vec<GlobalFormId> = self
            .away
            .iter()
            .filter(|(id, w)| Some(w.space) != here && !shown.contains(id))
            .map(|(id, _)| *id)
            .take(self.away.len() - AWAY_LIMIT)
            .collect();
        for id in drop {
            self.away.remove(&id);
            self.known.remove(&id);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Actors sent to one place (a jail, a bed shared by name) stand apart.
    #[test]
    fn actors_sent_to_one_place_stand_apart() {
        let at = Vec3::new(10.0, 20.0, 5.0);
        let points: Vec<Vec3> = (0..12).map(|k| spread_point(at, k, 64.0)).collect();
        assert_eq!(points[0], at);
        for (i, a) in points.iter().enumerate() {
            assert_eq!(a.z, at.z);
            for b in &points[i + 1..] {
                assert!(a.distance(*b) > 30.0, "{a} {b}");
            }
        }
    }
}
