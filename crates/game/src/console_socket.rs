//! A Unix socket that drives a running game (`--console-socket`), for a
//! program in place of a player. Whoever reaches it has the player's game
//! and saves, so it is off unless asked for, never a network port, and in a
//! folder only its owner can enter.
//!
//! One request a line, one answer a line: `ok TEXT` or `err TEXT`, with a
//! newline in the text written `\n` and a backslash `\\`.
//!
//! | Request | Does |
//! |---|---|
//! | `ready` | `ok` while the player stands, with no load or trip under way |
//! | `console LINE` | runs the line ([`Session::console`](crate::session::Session::console)); `err` if refused |
//! | `keys FRAMES KEY...` | holds the keys (`lmb`, `rmb`: mouse buttons), answers once they are up |
//! | `wait FRAMES` | answers after that many frames of the game |
//! | `turn DX DY` | moves the mouse by so many counts |
//! | `look PATH` | writes the next presented frame as a PNG to PATH |
//! | `stop` | ends the game, as closing its window does |
//!
//! Threads of the socket only read and write. A request is taken up on the
//! game's thread between two frames ([`ConsoleSocket::drive`]), so a client
//! that is slow or gone never holds a frame.

#[cfg(unix)]
pub use unix::{ConsoleSocket, Look};

#[cfg(not(unix))]
pub use other::{ConsoleSocket, Look};

#[cfg(unix)]
mod unix {
    use std::fs::OpenOptions;
    use std::io::{BufRead, BufReader, BufWriter, ErrorKind, Write};
    use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
    use std::time::{Duration, Instant};

    use anyhow::{Context, Result, bail, ensure};
    use winit::keyboard::KeyCode;

    use crate::audio::AudioOut;
    use crate::session::{Input, Pointer, PointerButton, Session};

    /// Bytes of a request: the longest is `look` and a path as long as
    /// Linux takes (`PATH_MAX`, 4096).
    const MAX_REQUEST: usize = 4096 + 64;
    const MAX_CLIENTS: usize = 8;
    /// Requests taken up in one frame.
    const PER_FRAME: usize = 8;
    /// The longest hold: a minute at 60 frames a second.
    const MAX_FRAMES: u32 = 3600;
    const MAX_KEYS: usize = 8;
    const MAX_TURN: f32 = 100_000.0;
    /// The farthest a `cursor` request puts the pointer.
    const MAX_PIXEL: f64 = 16_384.0;
    /// A client that reads nothing for this long is dropped.
    const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
    /// A window that shows nothing presents no frame to look at.
    const LOOK_TIMEOUT: Duration = Duration::from_secs(10);

    type Answer = Result<String, String>;

    #[derive(Debug)]
    /// The answer on its way to a client.
    struct Reply(SyncSender<(Answer, Option<SyncSender<()>>)>);

    impl Reply {
        fn send(self, answer: Answer) {
            // A client that left does not hear it.
            let _ = self.0.send((answer, None));
        }
    }

    #[derive(Debug)]
    struct Request {
        line: String,
        reply: Reply,
    }

    #[derive(Debug)]
    /// What is being held for a client; nothing for `wait`.
    struct Hold {
        keys: Vec<Held>,
        /// Frames still to go once the keys are down.
        left: u32,
        frames: u32,
        down: bool,
        reply: Reply,
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Held {
        Key(KeyCode),
        /// A mouse button, on the window's own path ([`Pointer::Button`]).
        Button(PointerButton),
    }

    impl Held {
        /// Puts its press, or its release, in the frame's input.
        fn put(self, pressed: bool, input: &mut Input) {
            match self {
                Held::Button(button) => {
                    input.pointer.push(Pointer::Button { button, pressed });
                }
                Held::Key(key) if pressed => {
                    let mut press = Input::press(key);
                    // What the key types on a US layout.
                    for k in &mut press.keys {
                        k.text = key_text(key);
                    }
                    input.merge(press);
                }
                Held::Key(key) => input.merge(Input::release(key)),
            }
        }
    }

    #[derive(Debug)]
    /// A picture asked for, to be given the next presented frame.
    pub struct Look {
        path: PathBuf,
        since: Instant,
        reply: Reply,
    }

    impl Look {
        /// Writes the RGBA frame as a PNG on a thread of its own, and then
        /// answers. No file that is there is written over.
        pub fn save(self, width: u32, height: u32, rgba: Vec<u8>) {
            let Look { path, reply, .. } = self;
            std::thread::spawn(move || {
                let answer = write_new(&path, width, height, &rgba)
                    .map(|()| format!("{width}x{height} {}", path.display()))
                    .map_err(|e| format!("{e:#}"));
                reply.send(answer);
            });
        }

        /// The frame could not be had.
        pub fn fail(self, why: String) {
            self.reply.send(Err(why));
        }
    }

    fn write_new(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<()> {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .with_context(|| format!("creating {}", path.display()))?;
        super::write_png(BufWriter::new(file), width, height, rgba).inspect_err(|_| {
            let _ = std::fs::remove_file(path);
        })
    }

    #[derive(Debug)]
    /// The listening socket and what its clients are waiting for.
    pub struct ConsoleSocket {
        path: PathBuf,
        /// Device and inode of the file made, to remove only that.
        file: (u64, u64),
        requests: Receiver<Request>,
        holds: Vec<Hold>,
        looks: Vec<Look>,
        /// Set by `stop`; gives a message once its answer is written.
        stop: Option<Receiver<()>>,
    }

    impl ConsoleSocket {
        /// Listens at `path`, in a folder only its owner can enter. A dead
        /// socket of an earlier run is replaced; any other file stays, and
        /// is an error.
        pub fn open(path: &Path) -> Result<ConsoleSocket> {
            let folder = match path.parent() {
                Some(p) if !p.as_os_str().is_empty() => p,
                _ => Path::new("."),
            };
            let owner = std::fs::metadata(folder)
                .with_context(|| format!("the socket's folder {}", folder.display()))?;
            ensure!(
                owner.is_dir() && owner.mode() & 0o077 == 0,
                "others can enter {}: put the socket in a folder of yours alone, \
                 such as $XDG_RUNTIME_DIR",
                folder.display()
            );
            match std::fs::symlink_metadata(path) {
                Ok(there) => {
                    ensure!(
                        there.file_type().is_socket() && there.uid() == owner.uid(),
                        "{} is there and is not a socket of yours",
                        path.display()
                    );
                    match UnixStream::connect(path) {
                        Ok(_) => bail!("a game already listens at {}", path.display()),
                        Err(e) if e.kind() == ErrorKind::ConnectionRefused => {
                            std::fs::remove_file(path)?;
                        }
                        Err(e) => return Err(e).context("trying the socket that is there"),
                    }
                }
                Err(e) if e.kind() == ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
            let listener = UnixListener::bind(path)
                .with_context(|| format!("listening at {}", path.display()))?;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
            let made = std::fs::symlink_metadata(path)?;
            let (sender, requests) = sync_channel(MAX_CLIENTS);
            let socket = ConsoleSocket {
                path: path.to_owned(),
                file: (made.dev(), made.ino()),
                requests,
                holds: Vec::new(),
                looks: Vec::new(),
                stop: None,
            };
            // Dropping `socket` removes the file again.
            ensure!(
                made.uid() == owner.uid(),
                "{} is not your folder",
                folder.display()
            );
            std::thread::spawn(move || accept(&listener, &sender));
            eprintln!("console: listening at {}", path.display());
            Ok(socket)
        }

        /// Between two frames: takes up what clients asked, and returns what
        /// the keys and the mouse do in the frame to come. `session` is
        /// `None` while there is no game.
        pub fn drive<A: AudioOut>(&mut self, mut session: Option<&mut Session<A>>) -> Input {
            let mut input = Input::default();
            for _ in 0..PER_FRAME {
                let Ok(request) = self.requests.try_recv() else {
                    break;
                };
                self.take(request, session.as_deref_mut(), &mut input);
            }
            match session {
                // Under the loading screen a press does nothing.
                Some(s) => self.hold(s.loading_screen_up() && !s.console_is_open(), &mut input),
                None => {
                    for hold in self.holds.drain(..) {
                        hold.reply.send(Err("the game is gone".into()));
                    }
                }
            }
            while self
                .looks
                .first()
                .is_some_and(|l| l.since.elapsed() > LOOK_TIMEOUT)
            {
                self.looks
                    .remove(0)
                    .fail("no frame was presented: is the window hidden?".into());
            }
            input
        }

        fn take<A: AudioOut>(
            &mut self,
            request: Request,
            session: Option<&mut Session<A>>,
            input: &mut Input,
        ) {
            let Request { line, reply } = request;
            let (verb, rest) = line.split_once(' ').unwrap_or((&line, ""));
            let words: Vec<&str> = rest.split_whitespace().collect();
            let no_game = || "the game is not up".to_owned();
            let answer = match verb {
                "stop" => {
                    let (written, wait) = sync_channel(1);
                    self.stop = Some(wait);
                    let _ = reply.0.send((Ok("stopping".into()), Some(written)));
                    return;
                }
                "look" => {
                    let path = PathBuf::from(rest.trim());
                    if path.is_absolute() {
                        self.looks.push(Look {
                            path,
                            since: Instant::now(),
                            reply,
                        });
                        return;
                    }
                    Err("look takes a full path".into())
                }
                "ready" => match session {
                    Some(s) if s.runtime().is_some() && s.stands() && !s.changing_place() => {
                        Ok("standing".into())
                    }
                    _ => Err("the player does not stand yet".into()),
                },
                "console" => session
                    .ok_or_else(no_game)
                    .and_then(|s| s.console_checked(rest)),
                "keys" | "wait" => match (session, parse_hold(verb, &words)) {
                    (None, _) => Err(no_game()),
                    (_, Err(e)) => Err(e),
                    (Some(_), Ok((frames, keys))) => {
                        self.holds.push(Hold {
                            keys,
                            left: frames,
                            frames,
                            down: false,
                            reply,
                        });
                        return;
                    }
                },
                "turn" => match (session, parse_turn(&words)) {
                    (None, _) => Err(no_game()),
                    (_, Err(e)) => Err(e),
                    (Some(_), Ok((dx, dy))) => {
                        input.pointer.push(Pointer::Motion { dx, dy });
                        Ok("turned".into())
                    }
                },
                "cursor" => match (session, parse_cursor(&words)) {
                    (None, _) => Err(no_game()),
                    (_, Err(e)) => Err(e),
                    (Some(_), Ok((x, y))) => {
                        input.pointer.push(Pointer::Cursor { x, y });
                        Ok("moved".into())
                    }
                },
                _ => Err(
                    "a request is ready, console, keys, wait, turn, cursor, look or stop".into(),
                ),
            };
            reply.send(answer);
        }

        /// A frame of the holds: their keys go down, or come up once their
        /// frames are over. A key two clients hold stays down for both.
        fn hold(&mut self, loading: bool, input: &mut Input) {
            let held = |holds: &[Hold], key| holds.iter().any(|h| h.down && h.keys.contains(&key));
            let mut i = 0;
            while i < self.holds.len() {
                if !self.holds[i].down {
                    // A wait has no press the loading screen would take.
                    if !loading || self.holds[i].keys.is_empty() {
                        for &key in &self.holds[i].keys {
                            if !held(&self.holds, key) {
                                key.put(true, input);
                            }
                        }
                        self.holds[i].down = true;
                    }
                    i += 1;
                    continue;
                }
                self.holds[i].left -= 1;
                if self.holds[i].left > 0 {
                    i += 1;
                    continue;
                }
                let done = self.holds.remove(i);
                let waited = done.keys.is_empty();
                for key in done.keys {
                    if !held(&self.holds, key) {
                        key.put(false, input);
                    }
                }
                let how = if waited { "waited" } else { "held" };
                done.reply.send(Ok(format!("{how} {} frames", done.frames)));
            }
        }

        /// The oldest picture asked for, to be given this frame.
        pub fn take_look(&mut self) -> Option<Look> {
            (!self.looks.is_empty()).then(|| self.looks.remove(0))
        }

        /// A client asked the game to end.
        pub fn stopping(&self) -> bool {
            self.stop.is_some()
        }
    }

    impl Drop for ConsoleSocket {
        fn drop(&mut self) {
            // The answer to `stop` is out before the process ends.
            if let Some(written) = &self.stop {
                let _ = written.recv_timeout(Duration::from_secs(1));
            }
            let ours = std::fs::symlink_metadata(&self.path)
                .is_ok_and(|m| (m.dev(), m.ino()) == self.file);
            if ours {
                let _ = std::fs::remove_file(&self.path);
            }
        }
    }

    /// The frames and keys of `keys`, or the frames of `wait`.
    fn parse_hold(verb: &str, words: &[&str]) -> Result<(u32, Vec<Held>), String> {
        let (frames, names) = words
            .split_first()
            .ok_or("keys FRAMES KEY... or wait FRAMES")?;
        let frames = frames
            .parse()
            .ok()
            .filter(|f| (1..=MAX_FRAMES).contains(f))
            .ok_or(format!("frames are 1 to {MAX_FRAMES}"))?;
        if verb == "wait" {
            return match names {
                [] => Ok((frames, Vec::new())),
                _ => Err("wait takes a number of frames alone".into()),
            };
        }
        if names.is_empty() || names.len() > MAX_KEYS {
            return Err(format!("name 1 to {MAX_KEYS} keys"));
        }
        let mut keys = Vec::new();
        for name in names {
            let key = match name.to_ascii_lowercase().as_str() {
                "lmb" => Held::Button(PointerButton::Left),
                "rmb" => Held::Button(PointerButton::Right),
                _ => Held::Key(key_code(name).ok_or_else(|| format!("no key {name}"))?),
            };
            // Named twice, it is still one key.
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        Ok((frames, keys))
    }

    fn parse_turn(words: &[&str]) -> Result<(f32, f32), String> {
        let number = |w: &str| w.parse::<f32>().ok().filter(|v| v.abs() <= MAX_TURN);
        match words {
            [x, y] => number(x).zip(number(y)),
            _ => None,
        }
        .ok_or(format!("turn DX DY, each to {MAX_TURN}"))
    }

    fn parse_cursor(words: &[&str]) -> Result<(f64, f64), String> {
        let number = |w: &str| {
            w.parse::<f64>()
                .ok()
                .filter(|v| (0.0..=MAX_PIXEL).contains(v))
        };
        match words {
            [x, y] => number(x).zip(number(y)),
            _ => None,
        }
        .ok_or(format!("cursor X Y, window pixels up to {MAX_PIXEL}"))
    }

    fn key_code(name: &str) -> Option<KeyCode> {
        use KeyCode as K;
        #[rustfmt::skip]
        const LETTERS: [KeyCode; 26] = [
            K::KeyA, K::KeyB, K::KeyC, K::KeyD, K::KeyE, K::KeyF, K::KeyG, K::KeyH, K::KeyI,
            K::KeyJ, K::KeyK, K::KeyL, K::KeyM, K::KeyN, K::KeyO, K::KeyP, K::KeyQ, K::KeyR,
            K::KeyS, K::KeyT, K::KeyU, K::KeyV, K::KeyW, K::KeyX, K::KeyY, K::KeyZ,
        ];
        #[rustfmt::skip]
        const DIGITS: [KeyCode; 10] = [
            K::Digit0, K::Digit1, K::Digit2, K::Digit3, K::Digit4, K::Digit5, K::Digit6, K::Digit7, K::Digit8, K::Digit9,
        ];
        let name = name.to_ascii_lowercase();
        if let [c] = name.as_bytes() {
            return match c {
                b'a'..=b'z' => LETTERS.get(usize::from(c - b'a')).copied(),
                b'0'..=b'9' => DIGITS.get(usize::from(c - b'0')).copied(),
                _ => None,
            };
        }
        Some(match name.as_str() {
            "space" => K::Space,
            "tab" => K::Tab,
            "esc" | "escape" => K::Escape,
            "enter" => K::Enter,
            "shift" => K::ShiftLeft,
            "ctrl" => K::ControlLeft,
            "alt" => K::AltLeft,
            "up" => K::ArrowUp,
            "down" => K::ArrowDown,
            "left" => K::ArrowLeft,
            "right" => K::ArrowRight,
            "f1" => K::F1,
            "f5" => K::F5,
            "f9" => K::F9,
            "f10" => K::F10,
            "tilde" | "`" => K::Backquote,
            "backspace" => K::Backspace,
            "pageup" => K::PageUp,
            "pagedown" => K::PageDown,
            _ => return None,
        })
    }

    /// The character a key of [`key_code`] types.
    fn key_text(key: KeyCode) -> Option<char> {
        if key == KeyCode::Space {
            return Some(' ');
        }
        let name = format!("{key:?}");
        let c = (name.strip_prefix("Key")).or_else(|| name.strip_prefix("Digit"))?;
        c.chars().next().map(|c| c.to_ascii_lowercase())
    }

    fn accept(listener: &UnixListener, requests: &SyncSender<Request>) {
        let clients = Arc::new(AtomicUsize::new(0));
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            if stream.set_write_timeout(Some(WRITE_TIMEOUT)).is_err() {
                continue;
            }
            if clients.load(Ordering::SeqCst) >= MAX_CLIENTS {
                let _ = stream.write_all(b"err too many clients\n");
                continue;
            }
            clients.fetch_add(1, Ordering::SeqCst);
            let (clients, requests) = (Arc::clone(&clients), requests.clone());
            std::thread::spawn(move || {
                serve(stream, &requests);
                clients.fetch_sub(1, Ordering::SeqCst);
            });
        }
    }

    /// One client, a request at a time, until it leaves.
    fn serve(stream: UnixStream, requests: &SyncSender<Request>) {
        let Ok(mut out) = stream.try_clone() else {
            return;
        };
        let mut input = BufReader::new(stream);
        while let Some(line) = read_line(&mut input) {
            let (answer, written) = match line {
                Err(why) => (Err(why.to_owned()), None),
                Ok(line) => {
                    let (reply, answer) = sync_channel(1);
                    let request = Request {
                        line,
                        reply: Reply(reply),
                    };
                    let gone = || (Err("the game is closing".to_owned()), None);
                    match requests.send(request) {
                        Ok(()) => answer.recv().unwrap_or_else(|_| gone()),
                        Err(_) => gone(),
                    }
                }
            };
            let (word, text) = match &answer {
                Ok(t) => ("ok", t),
                Err(t) => ("err", t),
            };
            let text = text
                .replace('\\', "\\\\")
                .replace('\n', "\\n")
                .replace('\r', "");
            let sent = out.write_all(format!("{word} {text}\n").as_bytes());
            if let Some(written) = written {
                let _ = written.send(());
            }
            if sent.is_err() {
                return;
            }
        }
    }

    /// The next whole line; `None` once the client is gone, a half line
    /// with it. A line too long is read to its end and refused, holding
    /// no more than the limit of it.
    fn read_line(input: &mut impl BufRead) -> Option<Result<String, &'static str>> {
        let mut line = Vec::new();
        let mut long = false;
        loop {
            let chunk = match input.fill_buf() {
                Ok([]) => return None,
                Ok(chunk) => chunk,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => return None,
            };
            let end = chunk.iter().position(|&b| b == b'\n');
            let part = &chunk[..end.unwrap_or(chunk.len())];
            long |= line.len() + part.len() > MAX_REQUEST;
            if !long {
                line.extend_from_slice(part);
            }
            let used = end.map_or(chunk.len(), |i| i + 1);
            input.consume(used);
            if end.is_some() {
                break;
            }
        }
        if long {
            return Some(Err("the line is too long"));
        }
        Some(
            String::from_utf8(line)
                .map(|l| l.trim().to_owned())
                .map_err(|_| "the line is not UTF-8"),
        )
    }

    #[cfg(test)]
    mod tests {
        use std::io::Read;

        use super::*;

        /// A letter, digit or space held by a client types as a player's
        /// key does; the console's own keys type nothing.
        #[test]
        fn a_held_key_types_what_it_does_on_a_us_layout() {
            let typed = |name| key_code(name).and_then(key_text);
            assert_eq!((typed("w"), typed("1")), (Some('w'), Some('1')));
            assert_eq!(typed("space"), Some(' '));
            for name in ["tilde", "enter", "backspace", "pageup", "escape"] {
                assert!(key_code(name).is_some() && typed(name).is_none(), "{name}");
            }
        }

        /// A list of references or a report of frames is one line of some
        /// 100 KB: all of it goes out.
        #[test]
        fn a_long_answer_is_one_whole_line() {
            let (mut client, server) = UnixStream::pair().expect("pair");
            let (requests, taken) = sync_channel::<Request>(1);
            let served = std::thread::spawn(move || serve(server, &requests));
            client.write_all(b"console help\n").expect("send");
            let answer = "0001A2B3\n".repeat(20_000);
            let request = taken.recv().expect("request");
            request.reply.send(Ok(answer.clone()));
            let mut line = String::new();
            BufReader::new(&mut client)
                .read_line(&mut line)
                .expect("line");
            assert_eq!(line, format!("ok {}\n", answer.replace('\n', "\\n")));
            client.shutdown(std::net::Shutdown::Both).expect("shutdown");
            assert_eq!(client.read(&mut [0]).expect("end"), 0);
            served.join().expect("served");
        }
    }
}

/// Where there are no Unix sockets the flag is refused.
#[cfg(not(unix))]
mod other {
    use std::convert::Infallible;
    use std::path::Path;

    use crate::audio::AudioOut;
    use crate::session::{Input, Session};

    #[derive(Debug)]
    pub struct ConsoleSocket(Infallible);

    pub struct Look(Infallible);

    impl ConsoleSocket {
        pub fn open(_: &Path) -> anyhow::Result<ConsoleSocket> {
            anyhow::bail!("--console-socket needs Unix sockets")
        }

        pub fn drive<A: AudioOut>(&mut self, _: Option<&mut Session<A>>) -> Input {
            match self.0 {}
        }

        pub fn take_look(&mut self) -> Option<Look> {
            match self.0 {}
        }

        pub fn stopping(&self) -> bool {
            match self.0 {}
        }
    }

    impl Look {
        pub fn save(self, _: u32, _: u32, _: Vec<u8>) {
            match self.0 {}
        }

        pub fn fail(self, _: String) {
            match self.0 {}
        }
    }
}

/// Writes `rgba`, rows of `width` pixels, as a PNG. An error if any of it
/// could not be written, what a buffer still held included.
pub fn write_png(
    mut out: impl std::io::Write,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> anyhow::Result<()> {
    let mut e = png::Encoder::new(&mut out, width, height);
    e.set_color(png::ColorType::Rgba);
    let mut writer = e.write_header()?;
    writer.write_image_data(rgba)?;
    writer.finish()?;
    out.flush()?;
    Ok(())
}
