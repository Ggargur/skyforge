//! Save games in the viewer: quicksave (F5), quickload (F9) and an
//! autosave when the player goes through a load door.
//!
//! Saving takes the runtime's snapshot on the main thread (the runtime
//! lives there) and encodes and writes the file on a worker. Loading
//! reads, decodes and restores a fresh runtime on a worker; the viewer
//! swaps it in ([`crate::scripts::ScriptHost::load_runtime`]) and moves
//! the player when it is ready. Each step is timed ([`SaveTimes`],
//! [`LoadTimes`]). How saves, loads and door trips that overlap are
//! ordered is [`Flow`]'s: one file written at a time (later saves queue),
//! no save while a load is pending, a load that finishes during a door
//! trip swaps in after the arrival, and only real door arrivals autosave.
//!
//! The file is `sky-save`'s format. Besides the runtime, a save holds
//! what the game keeps itself ([`WorldState`]): what each running actor's
//! AI was doing ([`LiveAi::memories`], so it resumes its package
//! procedure), the simulated clutter something moved (pose, velocity,
//! sleep) and the corpses' ragdolls. See `docs/saves.md` for what is not
//! saved.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, channel, sync_channel};
use std::time::{Duration, Instant};

use sky_loadorder::GlobalFormId;
use sky_papyrus::VmLog;
use sky_runtime::Runtime;
use sky_save::{PlayerState, ReadReport, SaveGame, SaveInfo, Screenshot, WorldState};
use sky_vfs::Vfs;
use sky_world::World;

use crate::boot::VfsScripts;
use crate::live::{FeetOf, LiveAi};
use crate::physics::PLAYER_BODY;
use crate::scripts::ScriptHost;

/// The quicksave file in `dir`.
pub fn quicksave_path(dir: &Path) -> PathBuf {
    dir.join("quicksave.skysave")
}

/// The autosave file in `dir`.
pub fn autosave_path(dir: &Path) -> PathBuf {
    dir.join("autosave.skysave")
}

/// How long a save took.
#[derive(Debug, Clone, Copy, Default)]
pub struct SaveTimes {
    /// Snapshot of the runtime, on the main thread (the frame's hitch).
    pub snapshot: Duration,
    /// Encoding and compression, on the worker.
    pub encode: Duration,
    /// Writing the file, on the worker.
    pub write: Duration,
    pub bytes: usize,
}

/// How long a load took (all on the worker).
#[derive(Debug, Clone, Copy, Default)]
pub struct LoadTimes {
    pub read: Duration,
    pub decode: Duration,
    /// A fresh runtime with the snapshot restored (scripts link here).
    pub restore: Duration,
    pub bytes: usize,
}

/// The size of the picture a save keeps, the whole view squeezed into it:
/// what the original's `.ess` saves hold, and its shipped `SkyrimPrefs.ini`
/// asks for on a wide screen (`iSaveGameScreenShotWidthWS`,
/// `iSaveGameScreenShotHeight`; it has 256 for the width of a narrow one,
/// not followed here).
// TODO(unverified): whether the original squeezes a 16:9 view into it or
// cuts the sides off; squeezed here, since the save movies stretch the
// picture into their card's rectangle whatever its size.
pub const PICTURE_SIZE: (u32, u32) = (320, 192);

/// How long a writer waits for its picture: a frame that can be seen may
/// be a loading screen away, and a save never waits on it for good.
const PICTURE_WAIT: Duration = Duration::from_secs(10);

/// Where the picture of a captured save goes. Dropped, the save is written
/// without one.
#[derive(Debug, Clone)]
pub struct Shutter(SyncSender<Screenshot>);

impl Shutter {
    /// The shutter, and what the save's writer waits on.
    pub fn pair() -> (Shutter, Receiver<Screenshot>) {
        let (tx, rx) = sync_channel(1);
        (Shutter(tx), rx)
    }

    /// `rgb`, of [`PICTURE_SIZE`], is the save's picture.
    pub fn take(&self, rgb: Vec<u8>) {
        self.take_sized(PICTURE_SIZE, rgb);
    }

    /// [`Shutter::take`] of a picture of another size.
    pub fn take_sized(&self, (width, height): (u32, u32), rgb: Vec<u8>) {
        let _ = self.0.try_send(Screenshot { width, height, rgb });
    }
}

/// A save written by [`spawn_write`].
#[derive(Debug)]
pub struct Written {
    pub path: PathBuf,
    pub times: SaveTimes,
}

/// A save loaded by [`spawn_load`], ready to swap in.
pub struct Loaded {
    pub path: PathBuf,
    pub runtime: Runtime,
    pub info: SaveInfo,
    pub player: Option<PlayerState>,
    /// The AI's and the simulation's state, for [`apply_world`].
    pub world: WorldState,
    pub report: ReadReport,
    pub restore: sky_runtime::RuntimeRestoreReport,
    pub times: LoadTimes,
}

/// What the AI and the simulation hold, for a save (main thread).
pub fn world_state(
    ai: Option<&LiveAi>,
    collision: Option<&sky_physics::CollisionWorld>,
) -> WorldState {
    let summons = ai.map(LiveAi::summon_states).unwrap_or_default();
    let mut ragdolls = collision.map(|c| c.ragdoll_states()).unwrap_or_default();
    // A summon that died is taken out of the game when the save loads:
    // its ragdoll would be kept for nothing.
    ragdolls.retain(|r| summons.iter().all(|s| s.creature.0 != r.key));
    // The player's body is its death's, which no save holds.
    ragdolls.retain(|r| r.key != PLAYER_BODY);
    WorldState {
        ai: ai.map(LiveAi::memories).unwrap_or_default(),
        flights: ai.map(LiveAi::flight_memories).unwrap_or_default(),
        bodies: collision.map(|c| c.body_states()).unwrap_or_default(),
        ragdolls,
        summons,
        runes: ai
            .map(|a| a.driver.combat.rune_states())
            .unwrap_or_default(),
    }
}

/// Gives a loaded save's [`WorldState`] to the AI (which reads its cells
/// again over the new runtime, see [`LiveAi::loaded`]) and to the
/// simulation (bodies and ragdolls take their saved state as they come
/// into the world).
pub fn apply_world(
    mut world: WorldState,
    ai: Option<&mut LiveAi>,
    collision: Option<&mut sky_physics::CollisionWorld>,
) {
    // One would lie in wait for the player's next death.
    world.ragdolls.retain(|r| r.key != PLAYER_BODY);
    if let Some(ai) = ai {
        ai.loaded(world.ai);
        ai.restore_flights(world.flights);
        ai.restore_summons(world.summons);
        ai.driver.combat.restore_runes(world.runes);
    }
    if let Some(c) = collision {
        c.restore_bodies(world.bodies);
        c.restore_ragdolls(world.ragdolls);
    }
}

/// The statics a save saw physics simulate (a log pushed away) go back to
/// where their records place them.
pub fn put_back_statics(world: &WorldState, runtime: &mut Runtime) {
    for b in &world.bodies {
        runtime.put_back_static(GlobalFormId(b.key));
    }
}

/// A save loaded where no AI runs: the summons it lists cannot come
/// back, and their references (made at play, kept with the runtime's)
/// would stay in every later save, so they are taken out of `runtime`.
pub fn drop_summons_without_ai(world: &WorldState, runtime: &mut Runtime) {
    for s in &world.summons {
        runtime.delete_reference(s.creature);
    }
}

/// Snapshots the host's runtime into a save (main thread), with the
/// game's own state (`world`, [`world_state`]). None while the runtime
/// is still starting.
pub fn capture(
    host: &mut ScriptHost,
    player: Option<PlayerState>,
    mut world: WorldState,
    description: &str,
    feet_of: &FeetOf<'_>,
) -> Option<(SaveGame, Duration)> {
    let t = Instant::now();
    let game_days = host.game_days().unwrap_or(0.0);
    let rt = host.runtime_mut()?;
    let lying = stand_fallen(rt, &mut world.ragdolls, feet_of);
    let before: Vec<_> = lying
        .iter()
        .filter_map(|&(id, ..)| rt.placement(id).map(|p| (id, p)))
        .collect();
    for &(id, feet, angle) in &lying {
        rt.set_reference_placement(id, feet, angle);
    }
    let runtime = rt.snapshot();
    for (id, p) in before {
        rt.set_reference_placement(id, p.position, p.angle);
    }
    let saved_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    Some((
        SaveGame {
            info: SaveInfo {
                description: description.to_owned(),
                game_days,
                saved_at,
                plugins: Vec::new(),
                place: String::new(),
                level: rt.player_level(),
                name: rt.character().name,
                // The session fills these in.
                ..SaveInfo::default()
            },
            player,
            runtime,
            world,
        },
        t.elapsed(),
    ))
}

/// Actors thrown down (see [`Runtime::ragdoll_actor`]) are saved
/// standing where they lie, not as ragdolls: who is down is not part of a
/// save, so a ragdoll kept for a living actor (one thrown down, or one
/// that got up on the frame of the save) would be applied to a standing
/// one. The ragdolls of the living are taken out of `ragdolls`, and the
/// places of those still down become where they would stand up
/// (`feet_of`): `(actor, feet, angle)`. One whose ragdoll is not made yet
/// keeps its place. The runtime is not moved here (a later apply of the
/// live ragdolls would rebuild them at the feet): [`capture`] moves them
/// for the snapshot only.
fn stand_fallen(
    rt: &Runtime,
    ragdolls: &mut Vec<sky_physics::RagdollState>,
    feet_of: &FeetOf<'_>,
) -> Vec<(GlobalFormId, [f32; 3], [f32; 3])> {
    let lying = rt
        .ragdolled()
        .into_iter()
        .filter_map(|id| Some((id, feet_of(id)?.to_array(), rt.placement(id)?.angle)))
        .collect();
    ragdolls.retain(|r| rt.is_dead(GlobalFormId(r.key)));
    lying
}

/// Encodes `save` for `world`'s load order and writes it to `path` on a
/// worker thread (through a temporary file, so a crash never leaves half
/// a save).
pub fn spawn_write(
    save: SaveGame,
    world: Arc<World<'static>>,
    path: PathBuf,
    snapshot: Duration,
    picture: Receiver<Screenshot>,
) -> Receiver<Result<Written, String>> {
    let (tx, rx) = channel();
    let mut save = save;
    std::thread::spawn(move || {
        save.info.screenshot = picture.recv_timeout(PICTURE_WAIT).ok();
        let r = (|| {
            let t = Instant::now();
            let bytes = sky_save::write(&save, world.load_order());
            let encode = t.elapsed();
            let t = Instant::now();
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            }
            let tmp = path.with_extension("tmp");
            write_synced(&tmp, &bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
            std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))?;
            Ok(Written {
                path: path.clone(),
                times: SaveTimes {
                    snapshot,
                    encode,
                    write: t.elapsed(),
                    bytes: bytes.len(),
                },
            })
        })();
        let _ = tx.send(r);
    });
    rx
}

/// Writes `bytes` and flushes them to the disk, so the rename that
/// follows never publishes an empty file after a power loss.
fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::File::create(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// Reads `path` and restores it into a fresh runtime over `world` on a
/// worker thread. `warm` are references the viewer will ask about when it
/// swaps the runtime in (those it shows): they are read here, off the
/// frame.
pub fn spawn_load(
    path: PathBuf,
    world: Arc<World<'static>>,
    vfs: Arc<Vfs>,
    log: impl VmLog + 'static,
    warm: Vec<GlobalFormId>,
) -> Receiver<Result<Loaded, String>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            load(&path, world, vfs, log, &warm)
        }))
        .unwrap_or_else(|_| Err("loading panicked".to_owned()));
        let _ = tx.send(r);
    });
    rx
}

/// [`spawn_load`]'s work, on the calling thread.
pub fn load(
    path: &Path,
    world: Arc<World<'static>>,
    vfs: Arc<Vfs>,
    log: impl VmLog + 'static,
    warm: &[GlobalFormId],
) -> Result<Loaded, String> {
    let t = Instant::now();
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let read = t.elapsed();
    let t = Instant::now();
    let (save, report) = sky_save::read(&bytes, world.load_order())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let decode = t.elapsed();
    let t = Instant::now();
    let mut runtime = Runtime::new(world, VfsScripts(vfs.clone()), log);
    runtime.set_node_source(crate::boot::model_nodes(vfs));
    let restore = runtime.restore(&save.runtime);
    // Reading a reference caches it: the swap then finds it decoded.
    for &id in warm {
        runtime.is_disabled(id);
    }
    Ok(Loaded {
        path: path.to_path_buf(),
        runtime,
        info: save.info,
        player: save.player,
        world: save.world,
        report,
        restore,
        times: LoadTimes {
            read,
            decode,
            restore: t.elapsed(),
            bytes: bytes.len(),
        },
    })
}

/// Whether a save may start now ([`Flow::check_save`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveCheck {
    /// Capture and write it.
    Go,
    /// Capture it now; write it when the save being written is done.
    Queue,
    /// Not now, with why.
    Refuse(&'static str),
}

/// The viewer's rules for saves and loads that overlap each other or a
/// trip through a load door. `S` is a captured save waiting for the
/// writer, `L` a finished load.
///
/// - Saves never race on one file: one is written at a time, the others
///   are captured when asked (so they hold the game as it was then) and
///   written in order.
/// - Nothing is saved while a load is in flight or waiting to be swapped
///   in: it would hold the state the load is about to replace.
/// - A load that finishes while the player goes through a door waits for
///   the arrival, then swaps in whole (runtime and player together).
/// - The arrival of a trip a load started does not autosave; any other
///   arrival does.
#[derive(Debug)]
pub struct Flow<S, L> {
    writing: bool,
    queued: std::collections::VecDeque<S>,
    loading: bool,
    deferred: Option<L>,
    load_trip: bool,
}

impl<S, L> Default for Flow<S, L> {
    fn default() -> Self {
        Flow {
            writing: false,
            queued: std::collections::VecDeque::new(),
            loading: false,
            deferred: None,
            load_trip: false,
        }
    }
}

/// Saves captured while another is written, at most; older ones go first.
pub const MAX_QUEUED_SAVES: usize = 4;

impl<S, L> Flow<S, L> {
    /// A load is in flight or waiting for a trip to end.
    pub fn is_loading(&self) -> bool {
        self.loading || self.deferred.is_some()
    }

    pub fn is_writing(&self) -> bool {
        self.writing
    }

    pub fn check_save(&self) -> SaveCheck {
        if self.is_loading() {
            SaveCheck::Refuse("a load is in progress")
        } else if self.writing {
            SaveCheck::Queue
        } else {
            SaveCheck::Go
        }
    }

    /// The caller started writing a save.
    pub fn writing_started(&mut self) {
        self.writing = true;
    }

    /// The saves waiting for the writer.
    pub fn queued(&self) -> impl Iterator<Item = &S> {
        self.queued.iter()
    }

    /// Keeps a captured save for when the writer is free.
    pub fn queue(&mut self, save: S) {
        if self.queued.len() >= MAX_QUEUED_SAVES {
            self.queued.pop_front();
        }
        self.queued.push_back(save);
    }

    /// The save being written is done: the next one to write, if any
    /// (the caller starts it; the flow counts it as being written).
    pub fn writing_done(&mut self) -> Option<S> {
        let next = self.queued.pop_front();
        self.writing = next.is_some();
        next
    }

    /// Starts a load unless one is already under way.
    pub fn start_load(&mut self) -> bool {
        if self.is_loading() {
            return false;
        }
        self.loading = true;
        true
    }

    /// A load finished (or failed: `None`). It comes back to swap in now
    /// unless the player is `travelling`; then it waits for
    /// [`Flow::ready`].
    pub fn load_done(&mut self, loaded: Option<L>, travelling: bool) -> Option<L> {
        self.loading = false;
        let l = loaded?;
        if travelling {
            self.deferred = Some(l);
            return None;
        }
        Some(l)
    }

    /// A load that waited for a trip, once the player is not travelling.
    pub fn ready(&mut self, travelling: bool) -> Option<L> {
        if travelling {
            return None;
        }
        self.deferred.take()
    }

    /// The swapped-in load sent the player on a trip that arrives later.
    pub fn load_trip_started(&mut self) {
        self.load_trip = true;
    }

    /// No trip is under way: one a load started arrived or was given up.
    pub fn load_trip_over(&mut self) {
        self.load_trip = false;
    }

    /// Whether the trip under way is one a load started.
    pub fn on_load_trip(&self) -> bool {
        self.load_trip
    }

    /// The player arrived somewhere through a door or a load's trip:
    /// whether to autosave.
    pub fn arrived(&mut self) -> bool {
        !std::mem::take(&mut self.load_trip) && !self.is_loading()
    }
}
