//! `skyforge-ctl` as a program, against what may be wrong on the other side:
//! no game, a dead one, one that ends in a request, a viewer that does not
//! start, and pictures that cannot be compared. What each command does to a
//! game is tested in `sky-game` (`tests/it/ctl.rs`).

#![cfg(unix)]

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::process::{Command, Output};

fn ctl(socket: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_skyforge-ctl"))
        .arg("--socket")
        .arg(socket)
        .args(args)
        .output()
        .expect("skyforge-ctl runs")
}

/// The exit code and both outputs.
fn said(out: &Output) -> (i32, String, String) {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (
        out.status.code().unwrap_or(-1),
        text(&out.stdout),
        text(&out.stderr),
    )
}

/// A game that gives the next request of one client `answer`, as it is, and
/// ends. The request comes back.
fn fake(socket: &Path, answer: Vec<u8>) -> std::thread::JoinHandle<String> {
    let _ = std::fs::remove_file(socket);
    let listener = UnixListener::bind(socket).expect("bind");
    std::thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        let mut request = String::new();
        let mut input = BufReader::new(stream);
        input.read_line(&mut request).expect("request");
        input.get_mut().write_all(&answer).expect("answer");
        request
    })
}

#[test]
fn a_game_that_is_not_there_or_ends_is_said_and_fails() {
    let dir = tempfile::tempdir().expect("temp dir");
    let socket = dir.path().join("s");
    let (code, _, err) = said(&ctl(&socket, &["state"]));
    assert!(code == 1 && err.contains("no game at"), "{err}");
    drop(UnixListener::bind(&socket).expect("bind"));
    let (code, _, err) = said(&ctl(&socket, &["state"]));
    assert!(code == 1 && err.contains("dead"), "{err}");

    // It ends before the answer, or in the middle of it.
    for half in [&b""[..], b"ok half a line"] {
        let game = fake(&socket, half.to_vec());
        let (code, out, err) = said(&ctl(&socket, &["state"]));
        assert!(code == 1 && out.is_empty(), "{out}");
        assert!(err.contains("ended before it answered"), "{err}");
        assert_eq!(game.join().expect("fake"), "console state\n");
    }
    let game = fake(&socket, b"hello\n".to_vec());
    let (code, _, err) = said(&ctl(&socket, &["state"]));
    assert!(code == 1 && err.contains("does not answer as"), "{err}");
    game.join().expect("fake");

    // A long answer comes out whole, its newlines and backslashes back.
    let long = format!("ok {}a\\\\b\n", "0001A2B3\\n".repeat(20_000));
    let game = fake(&socket, long.into_bytes());
    let (code, out, _) = said(&ctl(&socket, &["console", "player.showinventory"]));
    assert_eq!(code, 0);
    assert_eq!(out, format!("{}a\\b\n", "0001A2B3\n".repeat(20_000)));
    assert_eq!(game.join().expect("fake"), "console player.showinventory\n");

    // One argument cannot smuggle a second request in.
    let game = fake(&socket, b"ok\n".to_vec());
    let (code, _, err) = said(&ctl(&socket, &["console", "help\nstop"]));
    assert!(code == 1 && err.contains("one line"), "{err}");
    drop(game);
}

#[test]
fn a_viewer_that_does_not_get_ready_is_said_with_its_log() {
    let dir = tempfile::tempdir().expect("temp dir");
    let socket = dir.path().join("s");
    let viewer = dir.path().join("viewer");
    let script = |text: &str| {
        std::fs::write(&viewer, format!("#!/bin/sh\n{text}\n")).expect("script");
        std::fs::set_permissions(&viewer, std::fs::Permissions::from_mode(0o700)).expect("chmod");
    };
    let path = viewer.to_str().expect("path");

    script("echo \"got $*\"\necho 'error: no such cell' >&2\nexit 3");
    let out = ctl(&socket, &["start", "--viewer", path, "--cell", "Nowhere"]);
    let (code, _, err) = said(&out);
    assert_eq!(code, 1);
    assert!(err.contains("ended (exit status: 3)"), "{err}");
    assert!(err.contains("error: no such cell"), "{err}");
    let flags = format!("got --console-socket {} --cell Nowhere", socket.display());
    assert!(err.contains(&flags), "{err}");

    // One that opens no socket cannot be stopped, so it is ended.
    script("echo waiting\nexec sleep 600");
    let out = ctl(&socket, &["start", "--viewer", path, "--wait", "1"]);
    let (code, _, err) = said(&out);
    assert!(code == 1 && err.contains("was ended"), "{err}");
    assert!(err.contains("waiting"), "{err}");

    // Another game's socket is not taken for the new one's.
    let listener = UnixListener::bind(&socket).expect("bind");
    let (code, _, err) = said(&ctl(&socket, &["start", "--viewer", path]));
    assert!(code == 1 && err.contains("already listens"), "{err}");
    drop(listener);
    let out = ctl(&socket, &["start", "--viewer", path, "--console-socket=x"]);
    assert!(said(&out).2.contains("--socket"));
}

/// A PNG of one grey, with `changed` pixels of another.
fn picture(path: &Path, (width, height): (u32, u32), changed: &[(u32, u32)]) {
    let mut grey = vec![100u8; (width * height * 3) as usize];
    for &(x, y) in changed {
        grey[((y * width + x) * 3) as usize] = 130;
    }
    let mut encoder = png::Encoder::new(std::fs::File::create(path).expect("file"), width, height);
    encoder.set_color(png::ColorType::Rgb);
    let mut writer = encoder.write_header().expect("header");
    writer.write_image_data(&grey).expect("data");
}

#[test]
fn compare_says_how_two_pictures_differ_and_refuses_what_it_cannot() {
    let dir = tempfile::tempdir().expect("temp dir");
    let file = |name: &str| dir.path().join(name).to_str().expect("path").to_owned();
    let compare = |args: &[&str]| {
        let mut all = vec!["compare"];
        all.extend(args);
        said(&ctl(&dir.path().join("none"), &all))
    };
    let (a, b, d) = (file("a.png"), file("b.png"), file("d.png"));
    picture(Path::new(&a), (10, 8), &[]);
    picture(Path::new(&b), (10, 8), &[(2, 3), (5, 4)]);
    let (code, out, _) = compare(&[&a, &a]);
    assert_eq!(
        (code, out.as_str()),
        (0, "the same: 0 of 80 pixels differ (10x8)\n")
    );
    let (code, out, err) = compare(&[&a, &b, &d]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(
        out,
        "2 of 80 pixels differ (2.50%), by at most 30 and 30.0 on average, within 4x2 at 2,3\n"
    );
    // The difference is a picture: red where they differ, dim elsewhere.
    let (_, out, _) = compare(&[&a, &d]);
    assert!(out.starts_with("80 of 80 "), "{out}");
    let (code, _, err) = compare(&[&a, &b, &d]);
    assert!(code == 1 && err.contains("writing the difference"), "{err}");

    let (other, text, cut) = (file("other.png"), file("text.png"), file("cut.png"));
    picture(Path::new(&other), (8, 10), &[]);
    std::fs::write(&text, "not a picture").expect("write");
    let whole = std::fs::read(&a).expect("read");
    std::fs::write(&cut, &whole[..40]).expect("write");
    for (with, why) in [
        (&other, "10x8 and 8x10"),
        (&text, "not a whole PNG"),
        (&cut, "not a whole PNG"),
        (&file("missing.png"), "opening"),
    ] {
        let (code, _, err) = compare(&[&a, with]);
        assert!(code == 1 && err.contains(why), "{with}: {err}");
    }
}

#[test]
fn the_help_shows_an_example_of_each_command() {
    let help = |args: &[&str]| said(&ctl(Path::new("none"), args)).1;
    let all = help(&["--help"]);
    for command in [
        "start", "console", "keys", "wait", "turn", "look", "ready", "state", "stop", "run",
        "compare",
    ] {
        assert!(all.contains(command), "{command}: {all}");
        let own = help(&[command, "--help"]);
        assert!(own.contains(&format!("skyforge-ctl {command}")), "{own}");
    }
    assert_eq!(said(&ctl(Path::new("none"), &["nonsense"])).0, 2);
}
