//! Starting the script runtime next to the viewer: where scripts come
//! from, where the Papyrus log goes, and the worker thread that runs the
//! new-game startup so the first frame never waits for it.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use sky_papyrus::{LogEntry, ScriptSource, VmLog};
use sky_runtime::{LogSummary, Runtime, StartupReport, summarize_log};
use sky_vfs::Vfs;
use sky_world::World;

use crate::scripts::ScriptHost;

/// Distinct error messages the tally keeps; later new ones are counted
/// under one overflow key, so a script that errors with ever-changing text
/// cannot grow memory without bound.
pub const MAX_MESSAGE_KINDS: usize = 4096;
/// Key the overflowing messages are counted under.
pub const OVERFLOW_KEY: &str = "(other messages)";

/// Compiled scripts from the VFS (`scripts/<name>.pex`, loose files over
/// archives). A namespaced script `Ns:Name` lives in `scripts/ns/name.pex`.
pub struct VfsScripts(pub Arc<Vfs>);

/// The VFS path of script `name`.
pub fn script_path(name: &str) -> String {
    format!(
        "scripts/{}.pex",
        name.to_ascii_lowercase().replace(':', "/")
    )
}

impl ScriptSource for VfsScripts {
    fn load(&mut self, name: &str) -> Option<Vec<u8>> {
        self.0.read(&script_path(name)).ok().map(|d| d.into_owned())
    }
}

struct LogState {
    summary: LogSummary,
    file: Option<BufWriter<File>>,
    /// Set once writing to the file failed; it is not retried.
    file_error: Option<String>,
}

/// The VM's log: counts errors as they come (the entries themselves are
/// not kept) and optionally writes every entry to a file, one rendered
/// entry per block, like the original's Papyrus log.
#[derive(Clone)]
pub struct GameLog(Arc<Mutex<LogState>>);

impl GameLog {
    /// A log that only counts; with `path` it also writes there.
    pub fn new(path: Option<&Path>) -> std::io::Result<GameLog> {
        let file = path
            .map(|p| File::create(p).map(BufWriter::new))
            .transpose()?;
        Ok(GameLog(Arc::new(Mutex::new(LogState {
            summary: LogSummary::default(),
            file,
            file_error: None,
        }))))
    }

    fn state(&self) -> std::sync::MutexGuard<'_, LogState> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What was logged so far.
    pub fn summary(&self) -> LogSummary {
        self.state().summary.clone()
    }

    /// Writes buffered output to the file; the error of a failed write,
    /// if any.
    pub fn flush(&self) -> Option<String> {
        let mut st = self.state();
        if let Some(f) = st.file.as_mut()
            && let Err(e) = f.flush()
            && st.file_error.is_none()
        {
            st.file_error = Some(e.to_string());
        }
        st.file_error.clone()
    }
}

fn merge(into: &mut BTreeMap<String, usize>, from: BTreeMap<String, usize>, cap: usize) {
    for (k, n) in from {
        let key = if into.contains_key(&k) || into.len() < cap {
            k
        } else {
            OVERFLOW_KEY.to_owned()
        };
        *into.entry(key).or_default() += n;
    }
}

impl VmLog for GameLog {
    fn log(&mut self, entry: LogEntry) {
        let one = summarize_log(std::slice::from_ref(&entry));
        let mut st = self.state();
        let s = &mut st.summary;
        s.errors += one.errors;
        s.warnings += one.warnings;
        merge(
            &mut s.unbound_natives,
            one.unbound_natives,
            MAX_MESSAGE_KINDS,
        );
        merge(&mut s.by_message, one.by_message, MAX_MESSAGE_KINDS);
        if st.file_error.is_none()
            && let Some(f) = st.file.as_mut()
            && let Err(e) = writeln!(f, "{}", entry.render())
        {
            st.file_error = Some(e.to_string());
        }
    }
}

/// A started runtime.
pub struct Booted {
    pub runtime: Runtime,
    pub report: StartupReport,
    /// Building the runtime and the new-game startup.
    pub elapsed: Duration,
}

/// Builds the runtime over `world`, loading scripts from `vfs`, and runs
/// the new-game startup. Scripts run on later [`Runtime::update`] calls.
pub fn boot(world: Arc<World<'static>>, vfs: Arc<Vfs>, log: GameLog) -> Result<Booted, String> {
    let t0 = Instant::now();
    let mut runtime = Runtime::new(world, VfsScripts(vfs.clone()), log);
    runtime.set_node_source(model_nodes(vfs));
    let report = runtime.start_new_game().map_err(|e| e.to_string())?;
    // Containers' leveled lists roll differently in each game, the same
    // in its saves.
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    runtime.set_item_seed(seed);
    Ok(Booted {
        runtime,
        report,
        elapsed: t0.elapsed(),
    })
}

thread_local! {
    /// How long the next [`spawn_boot`] of this thread waits before it
    /// starts, so that a test can act on a session whose scripts are not
    /// up yet.
    #[doc(hidden)]
    pub static TEST_DELAY_MS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// [`boot`] on a worker thread; the receiver gets the result (and sees a
/// disconnect if the thread dies).
pub fn spawn_boot(
    world: Arc<World<'static>>,
    vfs: Arc<Vfs>,
    log: GameLog,
) -> Receiver<Result<Booted, String>> {
    let (tx, rx) = channel();
    let delay = std::time::Duration::from_millis(TEST_DELAY_MS.take());
    std::thread::spawn(move || {
        std::thread::sleep(delay);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| boot(world, vfs, log)))
            .unwrap_or_else(|_| Err("script startup panicked".to_owned()));
        let _ = tx.send(r);
    });
    rx
}

fn top(m: &BTreeMap<String, usize>, n: usize) -> Vec<(&String, &usize)> {
    let mut v: Vec<_> = m.iter().collect();
    v.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
    v.truncate(n);
    v
}

/// The summary printed when the viewer exits: what the host did, script
/// time per frame, and what the VM logged (errors, unbound natives).
pub fn report(host: &ScriptHost, log: &GameLog) -> String {
    let st = host.stats();
    let mut out = String::new();
    out.push_str(&format!(
        "scripts: {}; {} frames, {} cells loaded / {} unloaded, {} refs loaded / {} unloaded\n",
        if host.is_running() {
            "running"
        } else {
            "never started"
        },
        st.frames,
        st.cells_loaded,
        st.cells_unloaded,
        st.refs_loaded,
        st.refs_unloaded,
    ));
    out.push_str(&format!(
        "  {} refs with scripts, {} scripts attached, {} load/unload handlers, {} shown differently from the record at load, {} script changes shown, {} activations\n",
        st.scripted_refs,
        st.scripts_attached,
        st.handlers,
        st.load_corrections,
        st.script_changes,
        st.activations
    ));
    if st.held_timeouts > 0 {
        out.push_str(&format!(
            "  warning: {} actors shown after being held for the AI past the timeout\n",
            st.held_timeouts
        ));
    }
    if let Some((p50, p99, max)) = host.frame_percentiles() {
        out.push_str(&format!(
            "  script time per frame: p50 {p50:.2?}, p99 {p99:.2?}, max {max:.2?}; {} VM instructions\n",
            st.vm_ops
        ));
    }
    if let Some(rt) = host.runtime() {
        let c = rt.enable_changes();
        let rs = rt.stats();
        out.push_str(&format!(
            "  scripts changed enable state {} times on {} references; {} scripts missing ({} distinct)\n",
            c.flips,
            c.references,
            rs.missing_scripts.values().sum::<usize>(),
            rs.missing_scripts.len()
        ));
    }
    let sum = log.summary();
    let unbound: usize = sum.unbound_natives.values().sum();
    out.push_str(&format!(
        "papyrus log: {} errors ({} unbound-native calls over {} natives), {} warnings\n",
        sum.errors,
        unbound,
        sum.unbound_natives.len(),
        sum.warnings
    ));
    for (name, n) in top(&sum.unbound_natives, 10) {
        out.push_str(&format!("  unbound {n:>6} {name}\n"));
    }
    for (msg, n) in top(&sum.by_message, 5) {
        out.push_str(&format!("  error   {n:>6} {msg}\n"));
    }
    out
}

/// The named nodes of the models scripts ask about (`HasNode`,
/// `MoveToNode`), read from `vfs`. One that cannot be read has none.
pub fn model_nodes(vfs: Arc<Vfs>) -> sky_runtime::NodeSource {
    Arc::new(move |model: &str| {
        let path = sky_vfs::normalize_path(&format!("meshes/{model}"));
        let Some(nif) = (vfs.read(&path).ok()).and_then(|b| sky_nif::Nif::parse(&b).ok()) else {
            return Vec::new();
        };
        nif.walk()
            .filter_map(|v| match v.block {
                sky_nif::Block::Node(n) => Some(sky_runtime::ModelNode {
                    name: n.av.net.name.clone()?,
                    position: v.transform.translation,
                    rotation: v.transform.rotation,
                }),
                _ => None,
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_papyrus::Severity;

    fn entry(severity: Severity, message: &str, stack: &[&str]) -> LogEntry {
        LogEntry {
            severity,
            message: message.to_owned(),
            stack: stack.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    #[test]
    fn script_paths_are_lowercase_and_namespaces_are_folders() {
        assert_eq!(script_path("QF_MQ101_0007"), "scripts/qf_mq101_0007.pex");
        assert_eq!(script_path("Ns:Name"), "scripts/ns/name.pex");
    }

    #[test]
    fn the_log_counts_errors_and_unbound_natives_without_keeping_entries() {
        let mut log = GameLog::new(None).expect("log");
        log.log(entry(Severity::Warning, "w", &[]));
        log.log(entry(Severity::Error, "boom 1", &[]));
        log.log(entry(Severity::Error, "boom 2", &[]));
        log.log(entry(
            Severity::Error,
            "Unbound native function Foo",
            &["<obj>.Actor.Fly() - \"<native>\" Line ?"],
        ));
        let s = log.summary();
        assert_eq!((s.errors, s.warnings), (3, 1));
        assert_eq!(s.unbound_natives.get("Actor.Fly"), Some(&1));
        // Digits are masked, so the two booms are one kind.
        assert_eq!(s.by_message.get("boom #"), Some(&2));
    }

    #[test]
    fn distinct_messages_are_capped() {
        let mut log = GameLog::new(None).expect("log");
        for i in 0..MAX_MESSAGE_KINDS + 50 {
            log.log(entry(
                Severity::Error,
                &format!("m{}x", "a".repeat(i % 40)),
                &[],
            ));
            log.log(entry(
                Severity::Error,
                &format!("kind{}", "z".repeat(i)),
                &[],
            ));
        }
        let s = log.summary();
        assert!(s.by_message.len() <= MAX_MESSAGE_KINDS + 1);
        assert!(s.by_message.contains_key(OVERFLOW_KEY));
        assert_eq!(s.errors, 2 * (MAX_MESSAGE_KINDS + 50));
    }

    #[test]
    fn the_report_names_errors_and_unbound_natives() {
        let mut log = GameLog::new(None).expect("log");
        for _ in 0..3 {
            log.log(entry(
                Severity::Error,
                "Unbound native function Foo",
                &["<obj>.Actor.Fly() - \"<native>\" Line ?"],
            ));
        }
        log.log(entry(Severity::Error, "bad cast 4", &[]));
        let host = ScriptHost::new(crate::scripts::HostConfig::default());
        let text = report(&host, &log);
        assert!(text.contains("never started"), "{text}");
        assert!(
            text.contains("4 errors (3 unbound-native calls over 1 natives)"),
            "{text}"
        );
        assert!(text.contains("3 Actor.Fly"), "{text}");
        assert!(text.contains("bad cast #"), "{text}");
    }

    #[test]
    fn the_log_file_gets_every_entry() {
        let path =
            std::env::temp_dir().join(format!("skyforge-papyrus-{}.log", std::process::id()));
        let mut log = GameLog::new(Some(&path)).expect("log");
        log.log(entry(Severity::Error, "first", &["a", "b"]));
        log.log(entry(Severity::Warning, "second", &[]));
        assert_eq!(log.flush(), None);
        let text = std::fs::read_to_string(&path).expect("file");
        let _ = std::fs::remove_file(&path);
        assert_eq!(text, "error: first\nstack:\n\ta\n\tb\nwarning: second\n");
        // An unwritable path is reported when opening.
        assert!(GameLog::new(Some(Path::new("/nonexistent-dir/x.log"))).is_err());
    }
}
