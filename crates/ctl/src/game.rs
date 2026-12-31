//! The commands that reach a game, over its socket.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, ErrorKind, Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};

use crate::{Command, default_socket};

/// Longest answer taken: many times the longest the game gives.
const MAX_ANSWER: usize = 16 << 20;
/// A game that answers nothing for this long is given up on.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(600);
/// How often a wait looks again.
const AGAIN: Duration = Duration::from_millis(200);
/// Seconds a `ready` line of a file waits.
const READY_WAIT: u32 = 120;

/// A connection to a game.
struct Game {
    path: PathBuf,
    stream: UnixStream,
}

impl Game {
    fn connect(path: &Path) -> Result<Game> {
        let at = path.display();
        let stream = UnixStream::connect(path).map_err(|e| match e.kind() {
            ErrorKind::NotFound => {
                anyhow::anyhow!("no game at {at}: `skyforge-ctl start` starts one")
            }
            ErrorKind::ConnectionRefused => {
                anyhow::anyhow!("no game at {at}: the socket is a dead one")
            }
            _ => anyhow::anyhow!("connecting to {at}: {e}"),
        })?;
        stream.set_read_timeout(Some(AGAIN))?;
        stream.set_write_timeout(Some(ANSWER_TIMEOUT))?;
        Ok(Game {
            path: path.to_owned(),
            stream,
        })
    }

    /// Sends a request and waits for its answer while `wait` says so:
    /// `Ok` of the game's `ok` text, `Err` of its `err` text.
    fn ask(
        &mut self,
        request: &str,
        wait: &mut dyn FnMut() -> bool,
    ) -> Result<Result<String, String>> {
        ensure!(!request.contains(['\n', '\r']), "a request is one line");
        let gone = "the game ended before it answered";
        self.stream
            .write_all(format!("{request}\n").as_bytes())
            .context(gone)?;
        let mut line = Vec::new();
        let mut chunk = [0; 1 << 16];
        while line.last() != Some(&b'\n') {
            match self.stream.read(&mut chunk) {
                Ok(0) => bail!(gone),
                Ok(n) => line.extend_from_slice(&chunk[..n]),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    ensure!(wait(), "no answer from the game");
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) => return Err(e).context(gone),
            }
            ensure!(line.len() <= MAX_ANSWER, "the answer is too long");
        }
        let line = String::from_utf8_lossy(&line);
        let (word, text) = line
            .trim_end_matches('\n')
            .split_once(' ')
            .unwrap_or_default();
        match word {
            "ok" => Ok(Ok(unescape(text))),
            "err" => Ok(Err(unescape(text))),
            _ => bail!("{} does not answer as a game does", self.path.display()),
        }
    }

    /// The same with the usual patience, a refusal as an error.
    fn request(&mut self, request: &str) -> Result<String> {
        let end = Instant::now() + ANSWER_TIMEOUT;
        self.ask(request, &mut || Instant::now() < end)?
            .map_err(anyhow::Error::msg)
    }

    /// Asks `ready` until the player stands or `seconds` have passed.
    fn ready(&mut self, seconds: u32) -> Result<String> {
        let end = Instant::now() + Duration::from_secs(seconds.into());
        loop {
            let patience = Instant::now() + ANSWER_TIMEOUT;
            match self.ask("ready", &mut || Instant::now() < patience)? {
                Ok(text) => return Ok(text),
                Err(why) => ensure!(Instant::now() < end, "{why} (after {seconds} s)"),
            }
            std::thread::sleep(AGAIN);
        }
    }

    /// Ends the game and waits for it to give up its socket, so that the
    /// next `start` finds the place free.
    fn stop(&mut self) -> Result<String> {
        let text = self.request("stop")?;
        let end = Instant::now() + Duration::from_secs(30);
        while self.path.symlink_metadata().is_ok() {
            ensure!(Instant::now() < end, "the game has not ended");
            std::thread::sleep(AGAIN);
        }
        Ok(text)
    }

    /// One request as a line of a `run` file or of the command line.
    fn line(&mut self, line: &str) -> Result<String> {
        let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
        match (verb, rest.trim()) {
            ("ready", "") => self.ready(READY_WAIT),
            ("state", "") => self.request("console state"),
            ("stop", "") => self.stop(),
            // The game would pass over what follows.
            ("ready" | "state" | "stop", _) => bail!("{verb} takes nothing"),
            ("look", file) if !file.is_empty() => self.look(Path::new(file)),
            _ => self.request(line),
        }
    }

    fn look(&mut self, file: &Path) -> Result<String> {
        let full = std::env::current_dir()?.join(file);
        let full = full.to_str().context("the path is not UTF-8")?;
        self.request(&format!("look {full}"))
    }
}

/// The text of an answer: `\n` is a newline and `\\` a backslash.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.extend(chars.next().map(|n| if n == 'n' { '\n' } else { n })),
            _ => out.push(c),
        }
    }
    out
}

pub(crate) fn run(socket: Option<PathBuf>, command: Command, out: &mut dyn Write) -> Result<()> {
    let socket = socket.map_or_else(default_socket, Ok)?;
    let line = match command {
        Command::Start {
            viewer,
            wait,
            flags,
        } => return start(&socket, viewer, wait, &flags, out),
        Command::Run { file } => return script(&socket, &file, out),
        Command::Replay {
            report,
            correct,
            viewer,
            wait,
            flags,
        } => {
            let flags = crate::replay::viewer_flags(&report, correct, &flags)?;
            start(&socket, viewer, wait, &flags, out)?;
            return follow(&socket, out);
        }
        Command::Ready { wait } => {
            let text = Game::connect(&socket)?.ready(wait)?;
            return Ok(writeln!(out, "{text}")?);
        }
        Command::Look { file } => {
            let text = Game::connect(&socket)?.look(&file)?;
            return Ok(writeln!(out, "{text}")?);
        }
        Command::Console { line } => format!("console {}", line.join(" ")),
        Command::Keys { frames, keys } => format!("keys {frames} {}", keys.join(" ")),
        Command::Wait { frames } => format!("wait {frames}"),
        Command::Turn { dx, dy } => format!("turn {dx} {dy}"),
        Command::Cursor { x, y } => format!("cursor {x} {y}"),
        Command::State => "state".into(),
        Command::Stop => "stop".into(),
        Command::Compare { .. } => bail!("compare needs no game"),
        Command::Report { .. } => bail!("report needs no game"),
    };
    let text = Game::connect(&socket)?.line(&line)?;
    Ok(writeln!(out, "{text}")?)
}

fn script(socket: &Path, file: &Path, out: &mut dyn Write) -> Result<()> {
    let text = if file == Path::new("-") {
        std::io::read_to_string(std::io::stdin())
    } else {
        std::fs::read_to_string(file)
    }
    .with_context(|| format!("reading {}", file.display()))?;
    let mut game = Game::connect(socket)?;
    for (number, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let answer = game
            .line(line)
            .with_context(|| format!("line {}: {line}", number + 1))?;
        writeln!(out, "{answer}")?;
    }
    Ok(())
}

/// Prints what the game's log says of its replay, until it is done.
fn follow(socket: &Path, out: &mut dyn Write) -> Result<()> {
    let mut log_path = socket.as_os_str().to_owned();
    log_path.push(".log");
    let mut log = std::io::BufReader::new(File::open(PathBuf::from(log_path))?);
    let mut line = Vec::new();
    loop {
        // Asked before the log is read: what it wrote as it ended is read.
        let running = UnixStream::connect(socket).is_ok();
        // A line still being written is taken up again where it stopped.
        while log.read_until(b'\n', &mut line)? > 0 && line.ends_with(b"\n") {
            let text = String::from_utf8_lossy(&line);
            if let Some(said) = text.strip_prefix("replay: ") {
                if let Some(why) = said.strip_prefix("failed: ") {
                    bail!("the replay failed: {}", why.trim_end());
                }
                write!(out, "{said}")?;
                if said.starts_with("done: ") {
                    return Ok(());
                }
            }
            line.clear();
        }
        ensure!(running, "the game ended before the replay was done");
        std::thread::sleep(AGAIN);
    }
}

/// The viewer built beside this tool, else the one in `$PATH`.
fn viewer_program() -> PathBuf {
    let name = "skyforge-viewer";
    std::env::current_exe()
        .ok()
        .map(|exe| exe.with_file_name(name))
        .filter(|beside| beside.is_file())
        .unwrap_or_else(|| name.into())
}

fn start(
    socket: &Path,
    viewer: Option<PathBuf>,
    seconds: u32,
    flags: &[String],
    out: &mut dyn Write,
) -> Result<()> {
    ensure!(
        !flags.iter().any(|f| f.starts_with("--console-socket")),
        "the socket is named by --socket, before the viewer's flags"
    );
    // Else `ready` would be answered by that game, not by the new one.
    ensure!(
        UnixStream::connect(socket).is_err(),
        "a game already listens at {}: `skyforge-ctl stop` ends it",
        socket.display()
    );
    let mut log_path = socket.as_os_str().to_owned();
    log_path.push(".log");
    let log_path = PathBuf::from(log_path);
    // Made anew, so that no link left there is written through.
    match std::fs::remove_file(&log_path) {
        Err(e) if e.kind() != ErrorKind::NotFound => return Err(e).context("the old log"),
        _ => {}
    }
    let log = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&log_path)
        .with_context(|| format!("the log {}", log_path.display()))?;
    let program = viewer.unwrap_or_else(viewer_program);
    let mut child = std::process::Command::new(&program)
        .arg("--console-socket")
        .arg(socket)
        .args(flags)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        // A Ctrl-C at this terminal is not the game's.
        .process_group(0)
        .spawn()
        .with_context(|| format!("starting {}", program.display()))?;
    wait_until_ready(&mut child, socket, seconds).with_context(|| {
        format!(
            "the log {} ends:\n{}",
            log_path.display(),
            tail(&log_path, 20)
        )
    })?;
    writeln!(
        out,
        "standing: pid {}, socket {}, log {}",
        child.id(),
        socket.display(),
        log_path.display()
    )?;
    Ok(())
}

/// Returns once `ready` is answered `ok`. A game that never opened its
/// socket cannot be reached, so it is ended when the time is up; one that
/// did is left to `stop`.
fn wait_until_ready(child: &mut Child, socket: &Path, seconds: u32) -> Result<()> {
    let end = Instant::now() + Duration::from_secs(seconds.into());
    let mut game = None;
    let mut listened = false;
    loop {
        let ended = child.try_wait()?;
        if let Some(status) = ended {
            bail!("the game ended ({status}) before it was ready");
        }
        if game.is_none() {
            game = Game::connect(socket).ok();
            listened |= game.is_some();
        }
        if let Some(g) = &mut game {
            let mut wait = || matches!(child.try_wait(), Ok(None)) && Instant::now() < end;
            match g.ask("ready", &mut wait) {
                Ok(Ok(_)) => return Ok(()),
                Ok(Err(_)) => {}
                Err(_) => game = None,
            }
        }
        if Instant::now() >= end {
            if !listened {
                let _ = child.kill();
                let _ = child.wait();
                bail!("the game opened no socket in {seconds} s, and was ended");
            }
            bail!(
                "the game was not ready in {seconds} s and still runs: `skyforge-ctl stop` ends it"
            );
        }
        std::thread::sleep(AGAIN);
    }
}

/// The last `lines` lines of the file's last 64 KiB.
fn tail(path: &Path, lines: usize) -> String {
    let mut bytes = Vec::new();
    if let Ok(mut file) = File::open(path) {
        let from = file
            .metadata()
            .map_or(0, |m| m.len().saturating_sub(1 << 16));
        if file.seek(SeekFrom::Start(from)).is_ok() {
            let _ = file.take(1 << 16).read_to_end(&mut bytes);
        }
    }
    let text = String::from_utf8_lossy(&bytes);
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}
