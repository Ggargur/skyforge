//! Starting Skyforge on an instance, and capturing what it prints.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{BufRead, BufReader, LineWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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

/// Where a line of a [`RunLog`] came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    /// The game's standard output.
    Out,
    /// The game's standard error.
    Err,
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

/// The output of one run, as it arrives: the last [`MAX_LOG_LINES`] lines,
/// also written to a log file when one was given.
#[derive(Debug, Default)]
pub struct RunLog {
    lines: VecDeque<LogLine>,
    dropped: usize,
    file: Option<LineWriter<File>>,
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
        if let Some(f) = &mut self.file {
            // A full disk must not stop the game's output from showing.
            let _ = match stream {
                Stream::Launcher => writeln!(f, "[launcher] {text}"),
                _ => writeln!(f, "{text}"),
            };
        }
        if self.lines.len() == MAX_LOG_LINES {
            self.lines.pop_front();
            self.dropped += 1;
        }
        self.lines.push_back(LogLine { stream, text });
    }
}

/// A started game whose standard output and error are captured, line by
/// line, into a shared [`RunLog`].
#[derive(Debug)]
pub struct GameRun {
    child: Child,
    log: Arc<Mutex<RunLog>>,
    readers: Vec<std::thread::JoinHandle<()>>,
    exited: Option<(ExitStatus, Instant)>,
    finished: bool,
}

/// How long [`GameRun::poll`] waits, after the game exits, for the rest of
/// its output before it notes the exit (a child the game started may
/// hold the pipes open).
const DRAIN_WAIT: Duration = Duration::from_millis(500);

impl GameRun {
    /// Starts `cmd` with piped standard output and error. Each line goes
    /// to the run's [`RunLog`], and to `log_file` (created, with its
    /// folder, or truncated) when given. The first line is the command.
    pub fn spawn(mut cmd: Command, log_file: Option<&Path>) -> Result<GameRun> {
        let mut log = RunLog::default();
        if let Some(p) = log_file {
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent).map_err(io(parent))?;
            }
            log.file = Some(LineWriter::new(File::create(p).map_err(io(p))?));
        }
        log.push(Stream::Launcher, format!("running {}", describe(&cmd)));
        let program = PathBuf::from(cmd.get_program());
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(io(&program))?;
        let log = Arc::new(Mutex::new(log));
        let mut readers = Vec::new();
        if let Some(out) = child.stdout.take() {
            readers.push(reader(out, Stream::Out, Arc::clone(&log)));
        }
        if let Some(err) = child.stderr.take() {
            readers.push(reader(err, Stream::Err, Arc::clone(&log)));
        }
        Ok(GameRun {
            child,
            log,
            readers,
            exited: None,
            finished: false,
        })
    }

    /// The run's log, shared with the threads that fill it.
    pub fn log(&self) -> &Arc<Mutex<RunLog>> {
        &self.log
    }

    /// The process id.
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Checks on the game without blocking. Returns its exit status once
    /// it has exited and its output has been read (or [`DRAIN_WAIT`] has
    /// passed); the exit is then noted as the log's last line.
    pub fn poll(&mut self) -> Option<ExitStatus> {
        if self.exited.is_none()
            && let Ok(Some(status)) = self.child.try_wait()
        {
            self.exited = Some((status, Instant::now()));
        }
        let (status, at) = self.exited?;
        if !self.finished {
            let drained = self
                .readers
                .iter()
                .all(std::thread::JoinHandle::is_finished);
            if !drained && at.elapsed() < DRAIN_WAIT {
                return None;
            }
            self.finished = true;
            lock_log(&self.log).push(Stream::Launcher, exit_text(status));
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
        self.exited.get_or_insert((status, Instant::now()));
        for r in self.readers.drain(..) {
            let _ = r.join();
        }
        if !self.finished {
            self.finished = true;
            lock_log(&self.log).push(Stream::Launcher, exit_text(status));
        }
        Ok(status)
    }
}

/// Locks a run's log; a reader thread that panicked leaves it usable.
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

fn reader(
    from: impl Read + Send + 'static,
    stream: Stream,
    log: Arc<Mutex<RunLog>>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut from = BufReader::new(from);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match from.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    while buf.last().is_some_and(|b| matches!(b, b'\n' | b'\r')) {
                        buf.pop();
                    }
                    let text = String::from_utf8_lossy(&buf).into_owned();
                    lock_log(&log).push(stream, text);
                }
            }
        }
    })
}
