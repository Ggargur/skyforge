//! Going through load doors without a loading screen.
//!
//! [`Travel`] owns the *space* the player is in (an interior cell, or a
//! worldspace streamed around the camera) and *staged* spaces: the
//! destination of a nearby load door being prefetched, and the space the
//! player just left, kept for [`TravelConfig::keep`].
//!
//! - **Prefetch**: every frame the load doors the script host shows are
//!   checked ([`doors::prefetch_choice`]: the door aimed at, else the
//!   nearest within reach). Its destination is staged: an interior is
//!   assembled on a worker thread; an exterior gets a detached
//!   [`ExteriorStream`] loading the grid around the arrival point. The
//!   models and textures of staged spaces go to the scene's prefetch set
//!   (loaded and kept on the GPU without being drawn) and the references'
//!   runtime state is warmed ([`ScriptHost::warm`]).
//! - **Activation**: [`Travel::teleport`] swaps at once when the
//!   destination is staged and its assets are resident: the old space's
//!   instances, terrain and water leave the scene and the new ones enter
//!   it in the same frame (the script host gets the cell unload and load).
//!   Otherwise the frame fades to black ([`doors::Fade`]) and the swap
//!   happens in [`Travel::update`] once the destination is assembled (an
//!   exterior: the 3×3 cells around the arrival point) and its assets are
//!   resident, or after [`TravelConfig::cold_cap`] with whatever arrived;
//!   then it fades back in.
//! - Nothing here blocks: assembly and cell loads run on workers, swaps
//!   only move prepared data.
//! - Failure never leaves the frame black: an exterior cell that fails to
//!   load counts as settled, a space that fails to assemble is dropped,
//!   and a trip still waiting after [`TravelConfig::give_up`] is
//!   abandoned (the frame fades back in where the player stood). While a
//!   trip waits, another activation is refused ([`Trip::Busy`]).
//! - At most [`TravelConfig::max_staged`] spaces are staged; the scene
//!   loads their assets only once everything drawn is resident.
//!
//! # Unverified choices
//!
//! - The original shows a loading screen (here only a long wait does,
//!   [`crate::loading`]); prefetching is this engine's
//!   own optimisation (same arrival point and facing, same events). The
//!   prefetch radius, aim cone, fade length, keep time, staged limit and
//!   the give-up deadline are viewer choices.
//! - While a destination is prefetched its references' scripts get
//!   nothing: `OnCellAttach`/`OnLoad` are sent only when the swap loads
//!   the cell, as with a loading screen.
//! - A prefetched actor keeps the level its body was picked at, also when
//!   the player levels up before entering (see [`sky_world::leveling`]).
//! - A teleport within the space the player is in only moves the camera.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use glam::Vec3;
use sky_loadorder::GlobalFormId;
use sky_render::{Instance, Lighting, PointLight};
use sky_runtime::Teleport;
use sky_world::World;

use crate::adapt::Spawn;
use crate::doors::{self, Destination, Fade};
use crate::exterior::{ExteriorStream, SlowDisk, remove_instances};
use crate::scripts::{CellKey, ScriptHost};
use crate::setup::{InteriorData, assemble_interior};
use crate::sink::SceneSink;
use crate::stream::StreamConfig;
use crate::water::WaterOptions;

/// Failure messages kept by [`Travel::failures`]; older ones are dropped
/// (see [`Travel::failure_count`]).
pub const MAX_FAILURES: usize = 64;

/// Scene key of an interior's water plane.
pub const INTERIOR_WATER_KEY: u64 = u64::MAX;

/// Which space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpaceKey {
    Interior(GlobalFormId),
    /// A worldspace.
    Exterior(GlobalFormId),
}

/// An interior cell or a streamed worldspace, with everything needed to
/// show it.
pub enum Space {
    Interior(InteriorData),
    Exterior {
        stream: ExteriorStream,
        /// Where a detached stream streams around.
        at: Vec3,
    },
}

/// Parameters of a [`Travel`].
#[derive(Debug, Clone)]
pub struct TravelConfig {
    /// Cell loader threads of each exterior stream.
    pub threads: usize,
    pub stream: StreamConfig,
    pub water: WaterOptions,
    /// References are shown by the script host (cells carry
    /// [`crate::adapt::CellRef`]s), not as plain instances.
    pub scripted: bool,
    /// Prefetch the destinations of nearby load doors.
    pub prefetch: bool,
    /// How long a staged space nobody wants stays loaded.
    pub keep: Duration,
    /// How long a swap to a destination that is assembled but whose
    /// assets are still loading waits for them.
    pub cold_cap: Duration,
    /// A trip whose destination is still not assembled this long after
    /// the door was activated is abandoned (the frame fades back in where
    /// the player stood).
    pub give_up: Duration,
    /// Staged spaces kept at most; the least recently wanted go first.
    pub max_staged: usize,
    /// How late the exterior cells load ([`crate::exterior::SlowDisk`]).
    pub slow_disk: SlowDisk,
}

impl Default for TravelConfig {
    fn default() -> Self {
        TravelConfig {
            threads: 4,
            stream: StreamConfig::default(),
            water: WaterOptions::default(),
            scripted: true,
            prefetch: true,
            keep: Duration::from_secs(30),
            cold_cap: Duration::from_millis(1500),
            give_up: Duration::from_secs(10),
            max_staged: 2,
            slow_disk: SlowDisk::default(),
        }
    }
}

/// What a swap did.
#[derive(Debug, Clone, PartialEq)]
pub struct Arrival {
    /// The camera at the destination.
    pub spawn: Spawn,
    pub space: SpaceKey,
    /// An interior's sun, ambient and fog; `None` in a worldspace (its sky
    /// gives the lighting).
    pub lighting: Option<Lighting>,
    /// An interior's point lights when there is no script host (with one,
    /// the host gives the lights).
    pub lights: Vec<PointLight>,
    /// From the activation to the swap.
    pub elapsed: Duration,
    /// The destination was resident when the door was activated.
    pub prefetched: bool,
    /// The space changed. `false` for a door within the space: only the
    /// camera moves, and lighting, sky and the rest stay as they are.
    pub switched: bool,
}

/// What [`Travel::teleport`] did.
#[derive(Debug, Clone, PartialEq)]
pub enum Trip {
    /// Swapped (or moved within the space) at once.
    Arrived(Box<Arrival>),
    /// Fading out until the destination is resident.
    Waiting,
    /// The linked door is in no cell (or it or its cell is deleted), or
    /// its space failed to assemble moments ago.
    Nowhere,
    /// Another trip is still waiting for its destination; this one is
    /// ignored.
    Busy,
}

// Few staged spaces exist at once; boxing the ready one buys nothing.
#[allow(clippy::large_enum_variant)]
enum Slot {
    Loading(Receiver<Result<InteriorData, String>>),
    Ready(Space),
    Failed,
}

struct Staged {
    key: SpaceKey,
    slot: Slot,
    /// Last time something wanted this space.
    wanted: Instant,
}

struct Pending {
    teleport: Teleport,
    key: SpaceKey,
    pressed: Instant,
}

/// The current space, staged spaces and trips between them. See the
/// module docs.
pub struct Travel {
    world: Arc<World<'static>>,
    cfg: TravelConfig,
    key: SpaceKey,
    space: Space,
    /// The current space is staged when it is left (not after a load,
    /// see [`Travel::discard_staged`]).
    keep_current: bool,
    staged: Vec<Staged>,
    pending: Option<Pending>,
    fade: Fade,
    /// Destination of each (source door, linked door) seen, resolved once.
    destinations: HashMap<(GlobalFormId, GlobalFormId), Option<Destination>>,
    /// What the scene's prefetch set was built from.
    prefetch_sig: Vec<(SpaceKey, usize)>,
    camera: Vec3,
    failures: VecDeque<String>,
    failure_count: usize,
    /// Spaces that failed to assemble, and when: not staged again for
    /// [`TravelConfig::keep`].
    failed: HashMap<SpaceKey, Instant>,
}

fn key_of(d: &Destination) -> SpaceKey {
    match *d {
        Destination::Interior { cell } => SpaceKey::Interior(cell),
        Destination::Exterior { world, .. } => SpaceKey::Exterior(world),
    }
}

impl Space {
    /// Puts the space into the scene (and its references into the host).
    fn show(&mut self, scene: &mut dyn SceneSink, host: Option<&mut ScriptHost>) {
        match self {
            Space::Interior(d) => {
                match host {
                    Some(h) => h.cell_loaded_in(CellKey::Interior, Some(d.cell), d.refs.clone()),
                    None => scene.add_instances(d.instances.clone()),
                }
                if let Some(w) = &d.water {
                    scene.add_water(INTERIOR_WATER_KEY, w.clone());
                }
            }
            Space::Exterior { stream, .. } => stream.attach(scene, host),
        }
    }

    /// Takes the space out of the scene (and the host); it stays loaded.
    fn hide(&mut self, scene: &mut dyn SceneSink, host: Option<&mut ScriptHost>, at: Vec3) {
        match self {
            Space::Interior(d) => {
                match host {
                    Some(h) => h.cell_unloaded(CellKey::Interior),
                    None => remove_instances(scene, &d.instances),
                }
                scene.remove_water(INTERIOR_WATER_KEY);
            }
            Space::Exterior { stream, at: centre } => {
                stream.detach(scene, host);
                *centre = at;
            }
        }
    }

    /// Size of what is loaded (changes when an exterior stream loads or
    /// drops a cell).
    fn loaded_count(&self) -> usize {
        match self {
            Space::Interior(d) => d.refs.len() + d.instances.len(),
            Space::Exterior { stream, .. } => stream.cells_loaded(),
        }
    }

    fn assets(&self) -> (Vec<String>, Vec<String>) {
        match self {
            Space::Interior(d) => (d.models(), Vec::new()),
            Space::Exterior { stream, .. } => stream.assets(),
        }
    }

    fn reference_ids(&self) -> Vec<GlobalFormId> {
        match self {
            Space::Interior(d) => d.refs.iter().map(|r| r.id).collect(),
            Space::Exterior { stream, .. } => stream.reference_ids(),
        }
    }

    /// Assembled enough to swap to: an interior once assembled; an
    /// exterior once the cells within `radius` of its centre are loaded.
    fn ready(&self, radius: i32) -> bool {
        match self {
            Space::Interior(_) => true,
            Space::Exterior { stream, at } => stream.ready_around(*at, radius),
        }
    }
}

impl Travel {
    /// Starts in `space` (not shown yet: call [`Travel::show_current`]).
    pub fn new(
        world: Arc<World<'static>>,
        cfg: TravelConfig,
        key: SpaceKey,
        space: Space,
    ) -> Travel {
        Travel {
            world,
            cfg,
            key,
            space,
            keep_current: true,
            staged: Vec::new(),
            pending: None,
            fade: Fade::Clear,
            destinations: HashMap::new(),
            prefetch_sig: Vec::new(),
            camera: Vec3::ZERO,
            failures: VecDeque::new(),
            failure_count: 0,
            failed: HashMap::new(),
        }
    }

    /// Starts in interior `data`.
    pub fn in_interior(
        world: Arc<World<'static>>,
        cfg: TravelConfig,
        data: InteriorData,
    ) -> Travel {
        Travel::new(
            world,
            cfg,
            SpaceKey::Interior(data.cell),
            Space::Interior(data),
        )
    }

    /// Starts in worldspace `ws`, streamed by an attached `stream`.
    pub fn in_exterior(
        world: Arc<World<'static>>,
        cfg: TravelConfig,
        ws: GlobalFormId,
        stream: ExteriorStream,
        at: Vec3,
    ) -> Travel {
        Travel::new(
            world,
            cfg,
            SpaceKey::Exterior(ws),
            Space::Exterior { stream, at },
        )
    }

    /// Shows the starting space (an exterior stream shows its cells as
    /// they load, so this only matters for an interior).
    pub fn show_current(&mut self, scene: &mut dyn SceneSink, host: Option<&mut ScriptHost>) {
        if let Space::Interior(_) = self.space {
            self.space.show(scene, host);
        }
    }

    pub fn current(&self) -> SpaceKey {
        self.key
    }

    /// The setting of every stream of this game.
    pub fn slow_disk(&self) -> &SlowDisk {
        &self.cfg.slow_disk
    }

    /// The current space's exterior stream, in a worldspace.
    pub fn exterior(&self) -> Option<&ExteriorStream> {
        match &self.space {
            Space::Exterior { stream, .. } => Some(stream),
            Space::Interior(_) => None,
        }
    }

    pub fn exterior_mut(&mut self) -> Option<&mut ExteriorStream> {
        match &mut self.space {
            Space::Exterior { stream, .. } => Some(stream),
            Space::Interior(_) => None,
        }
    }

    /// The current interior.
    pub fn interior(&self) -> Option<&InteriorData> {
        match &self.space {
            Space::Interior(d) => Some(d),
            Space::Exterior { .. } => None,
        }
    }

    /// Staged spaces and whether each is ready to swap to (an interior
    /// assembled; an exterior with its cells around the arrival point
    /// loaded).
    pub fn staged(&self) -> Vec<(SpaceKey, bool)> {
        let radius = self.cfg.stream.radius;
        self.staged
            .iter()
            .map(|s| {
                (
                    s.key,
                    matches!(&s.slot, Slot::Ready(sp) if sp.ready(radius)),
                )
            })
            .collect()
    }

    /// A trip is waiting for its destination.
    pub fn is_waiting(&self) -> bool {
        self.pending.is_some()
    }

    /// The picture was black as the trip under way began: it stays so
    /// until the arrival, instead of darkening from the place left.
    pub fn stay_black(&mut self, now: Instant) {
        if self.is_waiting() {
            self.fade = Fade::Out {
                since: now,
                from: 1.0,
            };
        }
    }

    /// How dark the frame should be at `now` (0 visible, 1 black).
    pub fn fade_level(&self, now: Instant) -> f32 {
        self.fade.level(now)
    }

    /// The latest failures (spaces that failed to assemble, trips given
    /// up), at most [`MAX_FAILURES`], oldest first.
    pub fn failures(&self) -> Vec<String> {
        self.failures.iter().cloned().collect()
    }

    /// Failures since the start, including those no longer kept.
    pub fn failure_count(&self) -> usize {
        self.failure_count
    }

    fn fail(&mut self, message: String) {
        if self.failures.len() >= MAX_FAILURES {
            self.failures.pop_front();
        }
        self.failures.push_back(message);
        self.failure_count += 1;
    }

    /// `key` failed to assemble less than [`TravelConfig::keep`] before
    /// `now`.
    fn failed_recently(&self, key: SpaceKey, now: Instant) -> bool {
        self.failed
            .get(&key)
            .is_some_and(|&at| now.saturating_duration_since(at) < self.cfg.keep)
    }

    /// Where load door `from`, linked to `door` with arrival `position`,
    /// leads (resolved once per pair).
    pub fn destination(
        &mut self,
        from: GlobalFormId,
        door: GlobalFormId,
        position: [f32; 3],
    ) -> Option<Destination> {
        let world = &self.world;
        // A script's trip has no door: its place differs each time.
        if from == GlobalFormId::NULL {
            return doors::destination(world, door, position);
        }
        *self
            .destinations
            .entry((from, door))
            .or_insert_with(|| doors::destination(world, door, position))
    }

    /// Stages the space behind `dest` (or marks it wanted again). A space
    /// that failed to assemble is not tried again for
    /// [`TravelConfig::keep`].
    pub fn want(&mut self, dest: Destination, now: Instant) {
        let key = key_of(&dest);
        if key == self.key || self.failed_recently(key, now) {
            return;
        }
        if let Some(s) = self.staged.iter_mut().find(|s| s.key == key) {
            s.wanted = now;
            if let (Destination::Exterior { at, .. }, Slot::Ready(Space::Exterior { at: c, .. })) =
                (dest, &mut s.slot)
            {
                *c = at;
            }
            return;
        }
        let slot = match dest {
            Destination::Interior { cell } => {
                let (tx, rx) = std::sync::mpsc::channel();
                let world = Arc::clone(&self.world);
                let water = self.cfg.water;
                std::thread::spawn(move || {
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        assemble_interior(&world, cell, water).map_err(|e| format!("{e:#}"))
                    }))
                    .unwrap_or_else(|_| Err("interior assembly panicked".to_owned()));
                    let _ = tx.send(r);
                });
                Slot::Loading(rx)
            }
            Destination::Exterior { world, at } => Slot::Ready(Space::Exterior {
                stream: ExteriorStream::with_slow_disk(
                    Arc::clone(&self.world),
                    world,
                    self.cfg.stream,
                    self.cfg.threads,
                    self.cfg.scripted,
                    Arc::clone(&self.cfg.slow_disk),
                )
                .unattached(),
                at,
            }),
        };
        self.staged.push(Staged {
            key,
            slot,
            wanted: now,
        });
    }

    /// One frame: streams the current worldspace around `camera`,
    /// prefetches the destination of the load door in view or nearby,
    /// advances staged spaces, and finishes a waiting trip when its
    /// destination is resident. Never blocks.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        scene: &mut dyn SceneSink,
        mut host: Option<&mut ScriptHost>,
        camera: Vec3,
        forward: Vec3,
        dt: f32,
        now: Instant,
    ) -> Option<Arrival> {
        self.camera = camera;
        self.fade.tick(now);
        if let Space::Exterior { stream, .. } = &mut self.space {
            match host.as_deref_mut() {
                Some(h) => stream.update_scripted(scene, h, camera, dt),
                None => stream.update(scene, camera, dt),
            };
        }
        if self.cfg.prefetch
            && let Some(h) = host.as_deref()
        {
            let doors: Vec<_> = h.load_doors();
            let spots: Vec<(GlobalFormId, Vec3)> = doors.iter().map(|d| (d.0, d.1)).collect();
            if let Some(id) = doors::prefetch_choice(camera, forward, &spots)
                && let Some(&(_, _, link)) = doors.iter().find(|d| d.0 == id)
                && let Some(dest) = self.destination(id, link.door, link.position)
            {
                self.want(dest, now);
            }
        }
        if let Some(p) = &self.pending {
            let key = p.key;
            if let Some(s) = self.staged.iter_mut().find(|s| s.key == key) {
                s.wanted = now;
            }
        }
        self.advance_staged(dt, now);
        self.refresh_prefetch(scene, host.as_deref_mut());
        self.finish_trip(scene, host, now)
    }

    fn advance_staged(&mut self, dt: f32, now: Instant) {
        let mut failed = Vec::new();
        for s in &mut self.staged {
            match &mut s.slot {
                Slot::Loading(rx) => match rx.try_recv() {
                    Ok(Ok(d)) => s.slot = Slot::Ready(Space::Interior(d)),
                    Ok(Err(e)) => {
                        failed.push((s.key, e));
                        s.slot = Slot::Failed;
                    }
                    Err(TryRecvError::Empty) => {}
                    Err(TryRecvError::Disconnected) => {
                        failed.push((s.key, "interior assembly thread died".to_owned()));
                        s.slot = Slot::Failed;
                    }
                },
                Slot::Ready(Space::Exterior { stream, at }) => stream.prefetch(*at, dt),
                _ => {}
            }
        }
        for (key, e) in failed {
            self.failed.insert(key, now);
            self.fail(format!("{key:?}: {e}"));
        }
        let keep = self.cfg.keep;
        self.failed
            .retain(|_, at| now.saturating_duration_since(*at) < keep);
        let keep = self.cfg.keep;
        let pending = self.pending.as_ref().map(|p| p.key);
        self.staged.retain(|s| {
            !matches!(s.slot, Slot::Failed)
                && (Some(s.key) == pending || now.saturating_duration_since(s.wanted) < keep)
        });
        // Over the limit: the least recently wanted go (never the one a
        // trip waits for).
        while self.staged.len() > self.cfg.max_staged {
            let Some(i) = self
                .staged
                .iter()
                .enumerate()
                .filter(|(_, s)| Some(s.key) != pending)
                .min_by_key(|(_, s)| s.wanted)
                .map(|(i, _)| i)
            else {
                break;
            };
            self.staged.remove(i);
        }
    }

    /// Hands the scene the assets of every staged space when they changed,
    /// and warms the references' runtime state.
    fn refresh_prefetch(&mut self, scene: &mut dyn SceneSink, host: Option<&mut ScriptHost>) {
        let sig: Vec<(SpaceKey, usize)> = self
            .staged
            .iter()
            .filter_map(|s| match &s.slot {
                Slot::Ready(sp) => Some((s.key, sp.loaded_count())),
                _ => None,
            })
            .collect();
        if sig == self.prefetch_sig {
            return;
        }
        let mut models = Vec::new();
        let mut textures = Vec::new();
        let mut ids = Vec::new();
        for s in &self.staged {
            if let Slot::Ready(sp) = &s.slot {
                let (m, t) = sp.assets();
                models.extend(m);
                textures.extend(t);
                let changed = !self.prefetch_sig.contains(&(s.key, sp.loaded_count()));
                if changed {
                    ids.extend(sp.reference_ids());
                }
            }
        }
        models.sort_unstable();
        models.dedup();
        textures.sort_unstable();
        textures.dedup();
        scene.set_prefetch(models, textures);
        if let Some(h) = host {
            h.warm(ids);
        }
        self.prefetch_sig = sig;
    }

    /// Drops every staged space, and does not keep the current one when
    /// it is left: they were assembled for a game that is no more (a save
    /// was loaded).
    pub fn discard_staged(&mut self) {
        self.staged.clear();
        self.keep_current = false;
    }

    /// Goes through a load door: see the module docs.
    pub fn teleport(
        &mut self,
        t: Teleport,
        scene: &mut dyn SceneSink,
        host: Option<&mut ScriptHost>,
        now: Instant,
    ) -> Trip {
        if self.pending.is_some() {
            return Trip::Busy;
        }
        let Some(dest) = self.destination(t.door, t.destination, t.position) else {
            return Trip::Nowhere;
        };
        self.go_to(dest, t, scene, host, now)
    }

    /// Takes the player to `dest`, arriving with the feet at `position`
    /// and the heading of `rotation` (radians, as in `XTEL`), like a load
    /// door (a loaded save's position).
    pub fn travel_to(
        &mut self,
        dest: Destination,
        position: [f32; 3],
        rotation: [f32; 3],
        scene: &mut dyn SceneSink,
        host: Option<&mut ScriptHost>,
        now: Instant,
    ) -> Trip {
        if self.pending.is_some() {
            return Trip::Busy;
        }
        let t = Teleport {
            door: GlobalFormId::NULL,
            destination: GlobalFormId::NULL,
            position,
            rotation,
        };
        self.go_to(dest, t, scene, host, now)
    }

    fn go_to(
        &mut self,
        dest: Destination,
        t: Teleport,
        scene: &mut dyn SceneSink,
        host: Option<&mut ScriptHost>,
        now: Instant,
    ) -> Trip {
        let key = key_of(&dest);
        if key != self.key && self.failed_recently(key, now) {
            // Fading out for a space that just failed would only fail
            // again.
            return Trip::Nowhere;
        }
        if key == self.key {
            // Within the space: only the camera moves.
            return Trip::Arrived(Box::new(Arrival {
                spawn: doors::arrival(t.position, t.rotation),
                space: key,
                lighting: None,
                lights: Vec::new(),
                elapsed: Duration::ZERO,
                prefetched: true,
                switched: false,
            }));
        }
        self.want(dest, now);
        let resident = scene.prefetch_pending() == 0;
        let ready = self.staged.iter().any(|s| {
            s.key == key && matches!(&s.slot, Slot::Ready(sp) if sp.ready(self.cfg.stream.radius))
        });
        if ready
            && resident
            && let Some(a) = self.swap(key, &t, scene, host, now, now, true)
        {
            return Trip::Arrived(Box::new(a));
        }
        self.pending = Some(Pending {
            teleport: t,
            key,
            pressed: now,
        });
        self.fade.out(now);
        Trip::Waiting
    }

    fn finish_trip(
        &mut self,
        scene: &mut dyn SceneSink,
        host: Option<&mut ScriptHost>,
        now: Instant,
    ) -> Option<Arrival> {
        let p = self.pending.as_ref()?;
        let key = p.key;
        let waited = now.saturating_duration_since(p.pressed);
        // Gone (failed): None; else Some(whether ready to swap to).
        let state = self
            .staged
            .iter()
            .find(|s| s.key == key)
            .and_then(|s| match &s.slot {
                Slot::Ready(sp) => Some(Some(sp.ready(1))),
                Slot::Loading(_) => Some(Some(false)),
                Slot::Failed => None,
            });
        match state {
            // Gone (failed): give up and fade back in.
            None => {
                self.pending = None;
                self.fade.back_in(now);
                None
            }
            Some(ready) => {
                let resident = scene.prefetch_pending() == 0 || waited >= self.cfg.cold_cap;
                if ready == Some(true) && resident {
                    let p = self.pending.take()?;
                    let a = self.swap(key, &p.teleport, scene, host, p.pressed, now, false);
                    self.fade.back_in(now);
                    return a;
                }
                if waited >= self.cfg.give_up {
                    // Never leave the player in the dark.
                    self.fail(format!("gave up on {key:?} after {waited:.2?}"));
                    self.pending = None;
                    self.fade.back_in(now);
                }
                None
            }
        }
    }

    /// Makes staged space `key` the current one; the old one is staged.
    #[allow(clippy::too_many_arguments)]
    fn swap(
        &mut self,
        key: SpaceKey,
        t: &Teleport,
        scene: &mut dyn SceneSink,
        mut host: Option<&mut ScriptHost>,
        pressed: Instant,
        now: Instant,
        prefetched: bool,
    ) -> Option<Arrival> {
        let i = self
            .staged
            .iter()
            .position(|s| s.key == key && matches!(s.slot, Slot::Ready(_)))?;
        let staged = self.staged.remove(i);
        let Slot::Ready(mut space) = staged.slot else {
            return None;
        };
        let spawn = doors::arrival(t.position, t.rotation);
        if let Space::Exterior { at, .. } = &mut space {
            *at = spawn.position;
        }
        self.space.hide(scene, host.as_deref_mut(), self.camera);
        space.show(scene, host);
        let old_key = std::mem::replace(&mut self.key, key);
        let old = std::mem::replace(&mut self.space, space);
        if std::mem::replace(&mut self.keep_current, true) {
            self.staged.push(Staged {
                key: old_key,
                slot: Slot::Ready(old),
                wanted: now,
            });
        }
        let (lighting, lights) = match &self.space {
            Space::Interior(d) => (
                Some(d.lighting.clone()),
                if self.cfg.scripted {
                    Vec::new()
                } else {
                    d.lights.clone()
                },
            ),
            Space::Exterior { .. } => (None, Vec::new()),
        };
        Some(Arrival {
            spawn,
            space: key,
            lighting,
            lights,
            elapsed: now.saturating_duration_since(pressed),
            prefetched,
            switched: true,
        })
    }

    /// Instances of the current interior without scripts (for tools).
    pub fn interior_instances(&self) -> &[Instance] {
        match &self.space {
            Space::Interior(d) => &d.instances,
            Space::Exterior { .. } => &[],
        }
    }
}
