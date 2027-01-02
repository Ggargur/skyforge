//! The console's socket ([`sky_game::console_socket`]) over a headless
//! session: its file, its requests and the clients it must survive.

use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use sky_game::console_socket::ConsoleSocket;
use sky_game::session::{Input, Pointer, PointerButton};
use tempfile::TempDir;
use winit::keyboard::KeyCode;

use crate::common::{Headless, boot};

/// A folder only its owner can enter, and a socket path in it.
fn place() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("temp dir");
    set_mode(dir.path(), 0o700);
    let path = dir.path().join("console.sock");
    (dir, path)
}

fn set_mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("chmod");
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path)
        .expect("metadata")
        .permissions()
        .mode()
        & 0o777
}

struct Client(BufReader<UnixStream>);

impl Client {
    fn new(path: &Path) -> Client {
        let stream = UnixStream::connect(path).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_millis(1)))
            .expect("timeout");
        Client(BufReader::new(stream))
    }

    fn send(&mut self, bytes: &[u8]) {
        self.0.get_mut().write_all(bytes).expect("send");
    }

    /// Runs the game, as the viewer does, until the answer is in.
    fn answer(&mut self, r: &mut Headless, socket: &mut ConsoleSocket) -> String {
        let end = Instant::now() + Duration::from_secs(60);
        let mut line = String::new();
        while Instant::now() < end {
            frame(r, socket);
            match self.0.read_line(&mut line) {
                Ok(_) if line.ends_with('\n') => return line.trim_end().to_owned(),
                Ok(0) => panic!("the socket closed: {line:?}"),
                Ok(_) => {}
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
                Err(e) => panic!("{e}"),
            }
        }
        panic!("no answer");
    }

    fn ask(&mut self, r: &mut Headless, socket: &mut ConsoleSocket, request: &str) -> String {
        self.send(format!("{request}\n").as_bytes());
        self.answer(r, socket)
    }
}

fn frame(r: &mut Headless, socket: &mut ConsoleSocket) {
    let input = socket.drive(Some(&mut r.session));
    r.step(&input);
}

#[test]
fn the_socket_is_its_owners_and_touches_no_file_of_another_kind() {
    let (dir, path) = place();
    let socket = ConsoleSocket::open(&path).expect("open");
    assert_eq!(mode(&path), 0o600);
    // A game listening there is not pushed aside.
    let taken = ConsoleSocket::open(&path).expect_err("taken");
    assert!(taken.to_string().contains("already"), "{taken}");
    drop(socket);
    assert!(!path.exists(), "removed at the end");

    // A dead socket of an earlier run is replaced.
    drop(UnixListener::bind(&path).expect("bind"));
    assert!(path.exists());
    drop(ConsoleSocket::open(&path).expect("over a dead socket"));

    // Anything else stays.
    std::fs::write(&path, "kept").expect("write");
    let refused = ConsoleSocket::open(&path).expect_err("a file");
    assert!(refused.to_string().contains("not a socket"), "{refused}");
    assert_eq!(std::fs::read_to_string(&path).expect("read"), "kept");
    std::fs::remove_file(&path).expect("remove");
    let link = dir.path().join("link");
    std::os::unix::fs::symlink("nowhere", &link).expect("symlink");
    ConsoleSocket::open(&link).expect_err("a link");
    assert!(link.symlink_metadata().is_ok());

    // A folder others can enter is refused, and nothing is made in it.
    set_mode(dir.path(), 0o755);
    let open = ConsoleSocket::open(&path).expect_err("an open folder");
    assert!(open.to_string().contains("others"), "{open}");
    assert!(!path.exists());
}

/// The mouse buttons go down and up as a player's do, together with keys,
/// and one two clients hold stays down for the longer of them.
#[test]
fn mouse_buttons_are_held_as_keys_are() {
    let (_dir, path) = place();
    let mut socket = ConsoleSocket::open(&path).expect("open");
    let mut r = boot();
    r.until("the scripts", 60, |s, _| s.runtime().is_some());
    r.let_the_player_go();
    let mut c = Client::new(&path);
    let mut second = Client::new(&path);
    c.send(b"keys 6 lmb w RMB lmb\n");
    second.send(b"keys 2 lmb\n");
    let (mut down, mut up, mut keys) = (Vec::new(), Vec::new(), 0);
    for frame in 0..2000 {
        let input = socket.drive(Some(&mut r.session));
        for p in &input.pointer {
            if let Pointer::Button { button, pressed } = *p {
                let list = if pressed { &mut down } else { &mut up };
                list.push((frame, button));
            }
        }
        keys += input.keys.len();
        r.step(&input);
        if up.len() == 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    let buttons = |of: &[(i32, PointerButton)]| of.iter().map(|&(_, b)| b).collect::<Vec<_>>();
    assert_eq!(buttons(&down), [PointerButton::Left, PointerButton::Right]);
    assert_eq!(buttons(&up), [PointerButton::Left, PointerButton::Right]);
    assert!(up[0].0 >= down[0].0 + 6, "{down:?} {up:?}");
    assert_eq!(keys, 2, "w down and up");
    assert_eq!(c.answer(&mut r, &mut socket), "ok held 6 frames");
}

#[test]
fn requests_are_run_between_frames() {
    let (dir, path) = place();
    let mut socket = ConsoleSocket::open(&path).expect("open");
    let mut r = boot();
    r.until("the scripts", 60, |s, _| s.runtime().is_some());
    r.let_the_player_go();
    let mut c = Client::new(&path);
    let s = &mut socket;
    // The fixture's inn has no floor to stand on.
    assert_eq!(
        c.ask(&mut r, s, "ready"),
        "err the player does not stand yet"
    );
    // A refused line is an `err`, with the console's words.
    for (line, answer) in [
        ("console tim", "err tim: not done yet"),
        ("console nosuch", "err unknown command: nosuch"),
        ("console getstage Nothing", "err getstage: no quest Nothing"),
    ] {
        assert_eq!(c.ask(&mut r, s, line), answer);
    }
    let long = format!("console {}", "a".repeat(600));
    assert_eq!(c.ask(&mut r, s, &long), "err the line is too long");
    // Frames of the game, with no key.
    let from = r.session.frame();
    assert_eq!(c.ask(&mut r, s, "wait 20"), "ok waited 20 frames");
    assert!(r.session.frame() >= from + 20);
    let state = c.ask(&mut r, s, "console state");
    assert!(state.starts_with("ok frame "), "{state}");
    assert!(state.contains("place interior Inn"), "{state}");
    assert!(!state.contains('\n'));

    // Keys held: the player walks, and the answer comes once they are up.
    let before = r.feet();
    let frames = r.session.frame();
    assert_eq!(c.ask(&mut r, s, "keys 30 w"), "ok held 30 frames");
    assert!(r.session.frame() >= frames + 30);
    let walked = r.feet().truncate().distance(before.truncate());
    assert!(walked > 20.0, "{walked}");
    r.wait(30);
    let stopped = r.feet();
    r.wait(10);
    let after = r.feet().truncate().distance(stopped.truncate());
    assert!(after < 1.0, "the key is up: {after}");

    // A key two clients hold stays down until the longer hold ends.
    let mut second = Client::new(&path);
    c.send(b"keys 60 w\n");
    assert_eq!(second.ask(&mut r, s, "keys 2 w"), "ok held 2 frames");
    let still = r.feet();
    for _ in 0..20 {
        frame(&mut r, s);
    }
    assert!(r.feet().truncate().distance(still.truncate()) > 10.0);
    assert_eq!(c.answer(&mut r, s), "ok held 60 frames");

    // What `ready` waits out: a save being read in the background.
    r.quicksave();
    assert!(!r.session.changing_place());
    r.step(&Input::press(KeyCode::F9));
    assert!(r.session.changing_place());
    r.until("the load", 60, |s, _| !s.changing_place());

    let yaw = r.session.camera().yaw;
    assert_eq!(c.ask(&mut r, s, "turn 100 0"), "ok turned");
    assert_eq!(c.ask(&mut r, s, "cursor 300 240"), "ok moved");
    for bad in ["cursor 1", "cursor -1 0", "cursor NaN 0", "cursor 1e30 0"] {
        assert!(c.ask(&mut r, s, bad).starts_with("err "), "{bad}");
    }
    assert!((r.session.camera().yaw - yaw).abs() > 0.01);

    for bad in [
        "",
        "nonsense",
        "keys",
        "keys 0 w",
        "keys -1 w",
        "keys 999999999999 w",
        "keys 5",
        "keys 5 nosuchkey",
        "wait",
        "wait 0",
        "wait 3601",
        "wait 5 w",
        "turn 1",
        "turn NaN 0",
        "turn 1e30 0",
        "turn inf 0",
        "look relative.png",
        "look",
    ] {
        let reply = c.ask(&mut r, s, bad);
        assert!(reply.starts_with("err "), "{bad}: {reply}");
    }
    c.send(b"\xff\xfe\n");
    assert!(c.answer(&mut r, s).starts_with("err "));

    // A picture: the request waits for the frame to be presented, and no
    // file that is there is written over.
    let png = dir.path().join("look.png");
    c.send(format!("look {}\n", png.display()).as_bytes());
    let look = loop {
        frame(&mut r, s);
        if let Some(look) = s.take_look() {
            break look;
        }
    };
    look.save(2, 1, vec![255; 8]);
    assert!(c.answer(&mut r, s).starts_with("ok "), "saved");
    assert_eq!(mode(&png), 0o600);
    let bytes = std::fs::read(&png).expect("png");
    assert_eq!(&bytes[1..4], b"PNG");
    c.send(format!("look {}\n", png.display()).as_bytes());
    let look = loop {
        frame(&mut r, s);
        if let Some(look) = s.take_look() {
            break look;
        }
    };
    look.save(1, 1, vec![0; 4]);
    assert!(c.answer(&mut r, s).starts_with("err "));
    assert_eq!(std::fs::read(&png).expect("png"), bytes);

    assert!(!s.stopping());
    assert_eq!(c.ask(&mut r, s, "stop"), "ok stopping");
    assert!(s.stopping());
}

#[test]
fn a_bad_client_neither_stops_nor_stalls_the_game() {
    let (_dir, path) = place();
    let mut socket = ConsoleSocket::open(&path).expect("open");
    let mut r = boot();
    r.until("the scripts", 60, |s, _| s.runtime().is_some());
    // Half a line, and silence: it is never run.
    let mut half = Client::new(&path);
    half.send(b"stop");
    // A line without end, from a client that reads nothing.
    let mut huge = Client::new(&path);
    huge.send(&vec![b'a'; 100_000]);
    huge.send(b"\n");
    // Gone before the answer.
    let mut gone = Client::new(&path);
    gone.send(b"console help\nkeys 10 w\n");
    drop(gone);
    let mut c = Client::new(&path);
    assert!(
        c.ask(&mut r, &mut socket, "console help")
            .starts_with("ok ")
    );
    assert!(huge.answer(&mut r, &mut socket).contains("too long"));
    assert!(
        huge.ask(&mut r, &mut socket, "console help")
            .starts_with("ok ")
    );
    // Two at once: one holds keys, the other is answered meanwhile.
    c.send(b"keys 600 w\n");
    let mut other = Client::new(&path);
    let frames = r.session.frame();
    assert!(
        other
            .ask(&mut r, &mut socket, "console state")
            .starts_with("ok ")
    );
    assert!(r.session.frame() < frames + 600);
    assert_eq!(c.answer(&mut r, &mut socket), "ok held 600 frames");
    drop(half);
    assert!(!socket.stopping());

    // Too many at once are turned away, and places come back.
    let many: Vec<Client> = (0..20).map(|_| Client::new(&path)).collect();
    let mut last = Client::new(&path);
    assert!(last.answer(&mut r, &mut socket).contains("too many"));
    drop((many, c, other, huge));
    let end = Instant::now() + Duration::from_secs(60);
    loop {
        let mut c = Client::new(&path);
        if c.ask(&mut r, &mut socket, "console help")
            .starts_with("ok ")
        {
            break;
        }
        assert!(Instant::now() < end, "no place came back");
    }
}

#[test]
fn without_a_game_only_stop_and_look_are_taken() {
    let (_dir, path) = place();
    let mut socket = ConsoleSocket::open(&path).expect("open");
    let mut c = Client::new(&path);
    for (request, start) in [
        ("console state", "err the game is not up"),
        ("keys 1 w", "err the game is not up"),
        ("wait 1", "err the game is not up"),
        ("ready", "err "),
        ("stop", "ok "),
    ] {
        c.send(format!("{request}\n").as_bytes());
        let mut line = String::new();
        let end = Instant::now() + Duration::from_secs(60);
        while !line.ends_with('\n') {
            assert!(Instant::now() < end, "no answer");
            let input = socket.drive::<sky_game::audio::fake::FakeAudio>(None);
            assert!(input.keys.is_empty());
            let _ = c.0.read_line(&mut line);
        }
        assert!(line.starts_with(start), "{request}: {line}");
    }
}

#[test]
fn what_the_review_of_the_socket_found_stays_mended() {
    let (dir, path) = place();
    let mut socket = ConsoleSocket::open(&path).expect("open");
    let mut r = boot();
    r.until("the scripts", 60, |s, _| s.runtime().is_some());
    r.let_the_player_go();
    // A trip asked for and not begun: `ready` waits it out too.
    assert!(!r.session.changing_place());
    r.session.take_trip(sky_runtime::Teleport {
        door: sky_loadorder::GlobalFormId::NULL,
        destination: sky_loadorder::GlobalFormId::NULL,
        position: [0.0; 3],
        rotation: [0.0; 3],
    });
    assert!(r.session.changing_place());
    r.until("the trip", 60, |s, _| !s.changing_place());

    // A key named twice is pressed once, and let go once.
    let mut c = Client::new(&path);
    c.send(b"keys 3 w W\n");
    let mut seen = Vec::new();
    let mut line = String::new();
    let end = Instant::now() + Duration::from_secs(60);
    while !line.ends_with('\n') {
        assert!(Instant::now() < end, "no answer");
        let input = socket.drive(Some(&mut r.session));
        seen.extend(input.keys.iter().map(|k| k.pressed));
        r.step(&input);
        let _ = c.0.read_line(&mut line);
    }
    assert_eq!(seen, [true, false]);

    // A path longer than a console line may be.
    let deep = ["d"; 3]
        .iter()
        .fold(dir.path().to_path_buf(), |p, d| p.join(d.repeat(250)));
    std::fs::create_dir_all(&deep).expect("folders");
    c.send(format!("look {}\n", deep.join("look.png").display()).as_bytes());
    let look = loop {
        frame(&mut r, &mut socket);
        if let Some(look) = socket.take_look() {
            break look;
        }
    };
    look.save(1, 1, vec![0; 4]);
    assert!(c.answer(&mut r, &mut socket).starts_with("ok "));
}

/// A disk that takes the bytes and fails to keep them.
struct FullDisk;

impl Write for FullDisk {
    fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
        Err(ErrorKind::StorageFull.into())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_picture_that_was_not_written_whole_is_an_error() {
    let out = std::io::BufWriter::new(FullDisk);
    sky_game::console_socket::write_png(out, 1, 1, &[0; 4]).expect_err("cut");
}
