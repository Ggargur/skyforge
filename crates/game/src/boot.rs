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
    let mut runtime = Runtime::new(world, VfsScripts(vfs), log);
    let report = runtime.start_new_game().map_err(|e| e.to_string())?;
    Ok(Booted {
        runtime,
        report,
        elapsed: t0.elapsed(),
    })
}

/// [`boot`] on a worker thread; the receiver gets the result (and sees a
/// disconnect if the thread dies).
pub fn spawn_boot(
    world: Arc<World<'static>>,
    vfs: Arc<Vfs>,
    log: GameLog,
) -> Receiver<Result<Booted, String>> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| boot(world, vfs, log)))
            .unwrap_or_else(|_| Err("script startup panicked".to_owned()));
        let _ = tx.send(r);
    });
    rx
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
