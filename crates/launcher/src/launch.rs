//! Starting Skyforge on an instance, and following what it prints.

use std::collections::VecDeque;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::error::{Result, io};
use crate::instance::Instance;

/// Environment variable naming the Skyforge binary to launch when the
/// instance does not set one.
pub const VIEWER_ENV: &str = "SKYFORGE_VIEWER";
/// The Skyforge binary's name without the platform suffix.
pub const VIEWER_NAME: &str = "skyforge-viewer";

/// The program `launch` runs: the instance's `launch.executable`; else
/// [`VIEWER_ENV`]; else `skyforge-viewer` next to `launcher_dir` if it is
/// there; else `skyforge-viewer` from `PATH`.
pub fn viewer_program(instance: &Instance, launcher_dir: Option<&Path>) -> PathBuf {
    if let Some(exe) = &instance.config().launch.executable {
        return exe.clone();
    }
    if let Some(exe) = std::env::var_os(VIEWER_ENV).filter(|v| !v.is_empty()) {
        return PathBuf::from(exe);
    }
    let file = format!("{VIEWER_NAME}{}", std::env::consts::EXE_SUFFIX);
    launcher_dir
        .map(|d| d.join(&file))
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(file))
}

/// The command that starts `program` on `instance` and profile `profile`:
/// `--instance <folder> --profile <profile>`, the instance's launch
/// arguments, then `extra`; the instance's environment variables; run in
/// the instance folder.
pub fn launch_command(
    instance: &Instance,
    profile: &str,
    program: &Path,
    extra: &[String],
) -> Command {
    let opts = &instance.config().launch;
    let mut cmd = Command::new(program);
    cmd.arg("--instance")
        .arg(instance.dir())
        .arg("--profile")
        .arg(profile)
        .args(&opts.args)
        .args(extra)
        .envs(&opts.env)
        .current_dir(instance.dir());
    cmd
}

/// A command as one line, for `--dry-run` and logs.
pub fn describe(cmd: &Command) -> String {
    let quote = |s: &std::ffi::OsStr| {
        let s = s.to_string_lossy();
        if s.is_empty() || s.contains([' ', '"', '\'']) {
            format!("{s:?}")
        } else {
            s.into_owned()
        }
    };
    let mut parts: Vec<String> = cmd
        .get_envs()
        .filter_map(|(k, v)| Some(format!("{}={}", k.to_string_lossy(), quote(v?))))
        .collect();
    parts.push(quote(cmd.get_program()));
    parts.extend(cmd.get_args().map(quote));
    parts.join(" ")
}

/// The command that starts Skyforge on `instance` and `profile`, with the
/// program found as [`viewer_program`] does from the running launcher's
/// folder and made absolute (a bare program name is left to the `PATH`
/// search). The CLI's `launch` and the GUI both start the game with it.
pub fn game_command(instance: &Instance, profile: &str, extra: &[String]) -> Command {
    let here = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf));
    let program = viewer_program(instance, here.as_deref());
    let program = if program.components().count() == 1 && !program.is_absolute() {
        program
    } else {
        crate::fsutil::absolute(&program)
    };
    launch_command(instance, profile, &program, extra)
}

/// Lines a [`RunLog`] keeps; older ones are dropped (and counted).
pub const MAX_LOG_LINES: usize = 100_000;

/// The longest line a [`RunLog`] keeps, in bytes. A longer one (a runaway
/// or binary write with no line break) is split into pieces this long.
pub const MAX_LINE_BYTES: usize = 64 * 1024;

/// Where a line of a [`RunLog`] came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    /// The game's standard output or error (both go to the same file).
    Game,
    /// The launcher itself (the command line, the exit status).
    Launcher,
}

/// One line of a [`RunLog`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    /// Where it came from.
    pub stream: Stream,
    /// The text, without the line ending (invalid UTF-8 replaced).
    pub text: String,
}

/// The output of one run, as it arrives: the last [`MAX_LOG_LINES`] lines.
/// The run's log file keeps everything.
#[derive(Debug, Default)]
pub struct RunLog {
    lines: VecDeque<LogLine>,
    dropped: usize,
}

impl RunLog {
    /// The lines kept, oldest first.
    pub fn lines(&self) -> &VecDeque<LogLine> {
        &self.lines
    }

    /// Lines dropped from the front to stay under [`MAX_LOG_LINES`].
    pub fn dropped(&self) -> usize {
        self.dropped
    }

    /// Every line kept as text, one per line (for copying).
    pub fn text(&self) -> String {
        let mut s = String::new();
        for l in &self.lines {
            s.push_str(&l.text);
            s.push('\n');
        }
        s
    }

    fn push(&mut self, stream: Stream, text: String) {
        if self.lines.len() == MAX_LOG_LINES {
            self.lines.pop_front();
            self.dropped += 1;
        }
        self.lines.push_back(LogLine { stream, text });
    }
}

/// A started game. Its standard output and error go straight to its log
/// file, not through the launcher, so the game never depends on the
/// launcher: closing the launcher leaves the game running and its log
/// complete. A thread follows the file and puts each line into a shared
/// [`RunLog`].
#[derive(Debug)]
pub struct GameRun {
    child: Child,
    log: Arc<Mutex<RunLog>>,
    file: PathBuf,
    stop: Arc<AtomicBool>,
    follower: Option<std::thread::JoinHandle<()>>,
    exited: Option<ExitStatus>,
    finished: bool,
}

/// How often the thread following a run's log file looks for more.
const FOLLOW_EVERY: Duration = Duration::from_millis(50);

impl GameRun {
    /// Starts `cmd` with its standard output and error appended to
    /// `log_file` (created, with its folder, or truncated), whose first
    /// line is the command.
    pub fn spawn(mut cmd: Command, log_file: &Path) -> Result<GameRun> {
        if let Some(parent) = log_file.parent() {
            std::fs::create_dir_all(parent).map_err(io(parent))?;
        }
        let first = format!("running {}", describe(&cmd));
        let mut f = File::create(log_file).map_err(io(log_file))?;
        writeln!(f, "[launcher] {first}").map_err(io(log_file))?;
        let start = f.stream_position().map_err(io(log_file))?;
        drop(f);
        // Appending, so the game's two streams and the launcher's last
        // line never overwrite each other.
        let out = OpenOptions::new()
            .append(true)
            .open(log_file)
            .map_err(io(log_file))?;
        let err = out.try_clone().map_err(io(log_file))?;
        let mut from = File::open(log_file).map_err(io(log_file))?;
        from.seek(SeekFrom::Start(start)).map_err(io(log_file))?;
        let program = PathBuf::from(cmd.get_program());
        let child = cmd
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .spawn()
            .map_err(io(&program))?;
        let mut log = RunLog::default();
        log.push(Stream::Launcher, first);
        let log = Arc::new(Mutex::new(log));
        let stop = Arc::new(AtomicBool::new(false));
        let follower = follow(from, Arc::clone(&stop), Arc::clone(&log));
        Ok(GameRun {
            child,
            log,
            file: log_file.to_path_buf(),
            stop,
            follower: Some(follower),
            exited: None,
            finished: false,
        })
    }

    /// The run's log, shared with the thread that fills it.
    pub fn log(&self) -> &Arc<Mutex<RunLog>> {
        &self.log
    }

    /// The process id.
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Checks on the game without blocking. Returns its exit status once
    /// it has exited and the rest of its log file has been read; the exit
    /// is then noted as the last line of the log and of the file.
    pub fn poll(&mut self) -> Option<ExitStatus> {
        if self.exited.is_none()
            && let Ok(Some(status)) = self.child.try_wait()
        {
            self.exited = Some(status);
            self.stop.store(true, Ordering::Release);
        }
        let status = self.exited?;
        if !self.finished {
            if self.follower.as_ref().is_some_and(|f| !f.is_finished()) {
                return None;
            }
            self.finish(status);
        }
        Some(status)
    }

    /// Whether the game is still running (its exit not yet noted by
    /// [`poll`](Self::poll)).
    pub fn running(&mut self) -> bool {
        self.poll().is_none()
    }

    /// Stops the game.
    pub fn kill(&mut self) -> Result<()> {
        if self.exited.is_some() {
            return Ok(());
        }
        let program = PathBuf::from(format!("process {}", self.child.id()));
        self.child.kill().map_err(io(&program))
    }

    /// Waits for the game to exit and its output to be read.
    pub fn wait(&mut self) -> Result<ExitStatus> {
        let program = PathBuf::from(format!("process {}", self.child.id()));
        let status = self.child.wait().map_err(io(&program))?;
        let status = *self.exited.get_or_insert(status);
        self.stop.store(true, Ordering::Release);
        if !self.finished {
            self.finish(status);
        }
        Ok(status)
    }

    fn finish(&mut self, status: ExitStatus) {
        if let Some(f) = self.follower.take() {
            let _ = f.join();
        }
        self.finished = true;
        let text = exit_text(status);
        // A full disk must not stop the exit from showing.
        if let Ok(mut f) = OpenOptions::new().append(true).open(&self.file) {
            let _ = writeln!(f, "[launcher] {text}");
        }
        lock_log(&self.log).push(Stream::Launcher, text);
    }
}

impl Drop for GameRun {
    /// Stops following the log file; the game itself keeps running.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

/// Locks a run's log; a thread that panicked leaves it usable.
pub fn lock_log(log: &Mutex<RunLog>) -> std::sync::MutexGuard<'_, RunLog> {
    log.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn exit_text(status: ExitStatus) -> String {
    match status.code() {
        Some(c) => format!("exited with code {c}"),
        None => format!("ended: {status}"),
    }
}

/// Reads `from` as it grows into `log`, until `stop` is set and the file
/// has been read to its end.
fn follow(
    mut from: File,
    stop: Arc<AtomicBool>,
    log: Arc<Mutex<RunLog>>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut lines = Lines::default();
        let mut buf = vec![0; MAX_LINE_BYTES];
        let mut done = Vec::new();
        loop {
            // Read before the end is checked, so that the last pass, after
            // the game has exited, sees everything it wrote.
            let last = stop.load(Ordering::Acquire);
            while let Ok(n @ 1..) = from.read(&mut buf) {
                lines.feed(&buf[..n], &mut done);
                if !done.is_empty() {
                    let mut log = lock_log(&log);
                    for t in done.drain(..) {
                        log.push(Stream::Game, t);
                    }
                }
            }
            if last {
                if let Some(t) = lines.rest() {
                    lock_log(&log).push(Stream::Game, t);
                }
                return;
            }
            std::thread::sleep(FOLLOW_EVERY);
        }
    })
}

/// Splits bytes into lines of at most [`MAX_LINE_BYTES`], keeping a line
/// that has not ended yet for the next bytes.
#[derive(Debug, Default)]
struct Lines {
    pending: Vec<u8>,
}

impl Lines {
    /// Adds `bytes`, appending each line they complete to `out`.
    fn feed(&mut self, mut bytes: &[u8], out: &mut Vec<String>) {
        while !bytes.is_empty() {
            let room = MAX_LINE_BYTES - self.pending.len();
            let head = &bytes[..room.min(bytes.len())];
            if let Some(i) = head.iter().position(|&b| b == b'\n') {
                self.pending.extend_from_slice(&head[..i]);
                bytes = &bytes[i + 1..];
                out.push(self.take(self.pending.len()));
            } else {
                self.pending.extend_from_slice(head);
                bytes = &bytes[head.len()..];
                if self.pending.len() == MAX_LINE_BYTES {
                    // Split before a character cut in two, if there is one.
                    let at = match std::str::from_utf8(&self.pending) {
                        Err(e) if e.error_len().is_none() && e.valid_up_to() > 0 => e.valid_up_to(),
                        _ => self.pending.len(),
                    };
                    out.push(self.take(at));
                }
            }
        }
    }

    /// The unfinished last line, if any.
    fn rest(&mut self) -> Option<String> {
        (!self.pending.is_empty()).then(|| self.take(self.pending.len()))
    }

    /// The first `n` pending bytes as a line, without its `\r` ending.
    fn take(&mut self, n: usize) -> String {
        let mut line: Vec<u8> = self.pending.drain(..n).collect();
        while line.last() == Some(&b'\r') {
            line.pop();
        }
        String::from_utf8_lossy(&line).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(chunks: &[&[u8]]) -> (Vec<String>, Option<String>) {
        let mut l = Lines::default();
        let mut out = Vec::new();
        for c in chunks {
            l.feed(c, &mut out);
        }
        (out, l.rest())
    }

    #[test]
    fn lines_end_at_line_breaks_across_reads() {
        let (out, rest) = split(&[b"one\r\ntw", b"o\n\nthr", b"ee"]);
        assert_eq!(out, ["one", "two", ""]);
        assert_eq!(rest.as_deref(), Some("three"));
        assert_eq!(split(&[b"done\n"]).1, None);
    }

    #[test]
    fn a_line_with_no_break_is_split_at_the_cap() {
        let long = vec![b'x'; MAX_LINE_BYTES * 2 + 5];
        let (out, rest) = split(&[&long[..1000], &long[1000..], b"\nnext\n"]);
        assert_eq!(out.len(), 4);
        assert!(out[..2].iter().all(|l| l.len() == MAX_LINE_BYTES));
        assert_eq!((out[2].as_str(), out[3].as_str()), ("xxxxx", "next"));
        assert_eq!(rest, None);
    }

    #[test]
    fn a_split_does_not_cut_a_character_in_two() {
        let mut long = vec![b'x'; MAX_LINE_BYTES - 1];
        long.extend_from_slice("é".as_bytes());
        long.push(b'\n');
        let (out, _) = split(&[&long]);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].len(), MAX_LINE_BYTES - 1);
        assert_eq!(out[1], "é");
    }
}
