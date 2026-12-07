//! Save games in the viewer: quicksave (F5), quickload (F9) and an
//! autosave when the player goes through a load door.
//!
//! Saving takes the runtime's snapshot on the main thread (the runtime
//! lives there) and encodes and writes the file on a worker. Loading
//! reads, decodes and restores a fresh runtime on a worker; the viewer
//! swaps it in ([`crate::scripts::ScriptHost::load_runtime`]) and moves
//! the player when it is ready. Each step is timed ([`SaveTimes`],
//! [`LoadTimes`]).
//!
//! The file is `sky-save`'s format. What is not saved yet: the AI's own
//! state (where an actor is along its path or in its package; the runtime
//! keeps each actor's position, cell and current package), the physics'
//! velocities (resting positions of moved clutter are kept), sounds that
//! were playing, and anything the original keeps that this engine does
//! not model yet (inventories, actor values, ownership).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use sky_papyrus::VmLog;
use sky_runtime::Runtime;
use sky_save::{PlayerState, ReadReport, SaveGame, SaveInfo};
use sky_vfs::Vfs;
use sky_world::World;

use crate::boot::VfsScripts;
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
    pub report: ReadReport,
    pub restore: sky_runtime::RuntimeRestoreReport,
    pub times: LoadTimes,
}

/// Snapshots the host's runtime into a save (main thread). None while
/// the runtime is still starting.
pub fn capture(
    host: &mut ScriptHost,
    player: Option<PlayerState>,
    description: &str,
) -> Option<(SaveGame, Duration)> {
    let t = Instant::now();
    let game_days = host.game_days().unwrap_or(0.0);
    let runtime = host.runtime_mut()?.snapshot();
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
            },
            player,
            runtime,
        },
        t.elapsed(),
    ))
}

/// Encodes `save` for `world`'s load order and writes it to `path` on a
/// worker thread (through a temporary file, so a crash never leaves half
/// a save).
pub fn spawn_write(
    save: SaveGame,
    world: Arc<World<'static>>,
    path: PathBuf,
    snapshot: Duration,
) -> Receiver<Result<Written, String>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let r = (|| {
            let t = Instant::now();
            let bytes = sky_save::write(&save, world.load_order());
            let encode = t.elapsed();
            let t = Instant::now();
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            }
            let tmp = path.with_extension("tmp");
            std::fs::write(&tmp, &bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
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

/// Reads `path` and restores it into a fresh runtime over `world` on a
/// worker thread.
pub fn spawn_load(
    path: PathBuf,
    world: Arc<World<'static>>,
    vfs: Arc<Vfs>,
    log: impl VmLog + 'static,
) -> Receiver<Result<Loaded, String>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            load(&path, world, vfs, log)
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
) -> Result<Loaded, String> {
    let t = Instant::now();
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let read = t.elapsed();
    let t = Instant::now();
    let (save, report) = sky_save::read(&bytes, world.load_order())
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let decode = t.elapsed();
    let t = Instant::now();
    let mut runtime = Runtime::new(world, VfsScripts(vfs), log);
    let restore = runtime.restore(&save.runtime);
    Ok(Loaded {
        path: path.to_path_buf(),
        runtime,
        info: save.info,
        player: save.player,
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
