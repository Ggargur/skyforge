//! `skyforge-ctl`'s commands against a game: a headless session over the
//! fixture world behind a real socket, and the viewer over the game's data.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

use clap::Parser;
use sky_game::console_socket::ConsoleSocket;

use crate::common::{Headless, boot};

/// A folder only its owner can enter, as the socket wants.
fn folder() -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("temp dir");
    let mode = std::fs::Permissions::from_mode(0o700);
    std::fs::set_permissions(dir.path(), mode).expect("chmod");
    dir
}

/// Runs `skyforge-ctl` on a thread while the game plays, as the viewer does:
/// what it printed, or its error. A picture asked for is given two pixels.
fn ctl(
    r: &mut Headless,
    socket: &mut Option<ConsoleSocket>,
    path: &Path,
    args: &[&str],
) -> Result<String, String> {
    let mut all = vec!["skyforge-ctl", "--socket", path.to_str().expect("path")];
    all.extend(args);
    let cli = sky_ctl::Cli::try_parse_from(all).map_err(|e| e.to_string())?;
    let asked = std::thread::spawn(move || {
        let mut out = Vec::new();
        sky_ctl::execute(cli, &mut out)
            .map(|()| String::from_utf8_lossy(&out).trim_end().to_owned())
            .map_err(|e| format!("{e:#}"))
    });
    let end = Instant::now() + Duration::from_secs(60);
    while !asked.is_finished() {
        assert!(Instant::now() < end, "no answer");
        if let Some(s) = socket {
            let input = s.drive(Some(&mut r.session));
            r.step(&input);
            if let Some(look) = s.take_look() {
                look.save(2, 1, vec![255; 8]);
            }
            // The game ends, and its socket with it.
            if s.stopping() {
                *socket = None;
            }
        }
    }
    asked.join().expect("skyforge-ctl")
}

#[test]
fn each_command_reaches_the_game() {
    let dir = folder();
    let path = dir.path().join("s");
    let socket = &mut Some(ConsoleSocket::open(&path).expect("open"));
    let mut r = boot();
    r.until("the scripts", 60, |s, _| s.runtime().is_some());
    r.let_the_player_go();
    let r = &mut r;

    let state = ctl(r, socket, &path, &["state"]).expect("state");
    assert!(state.contains("\nplace interior Inn\n"), "{state}");
    // The line of the console needs no quoting.
    let answer = ctl(r, socket, &path, &["console", "player.getpos", "z"]);
    assert!(answer.expect("getpos").starts_with("GetPos >> "));
    let refused = ctl(r, socket, &path, &["console", "tgm"]);
    assert_eq!(refused, Err("tgm: not done yet".into()));
    let (before, frames) = (r.feet(), r.session.frame());
    assert_eq!(
        ctl(r, socket, &path, &["keys", "30", "w"]),
        Ok("held 30 frames".into())
    );
    assert!(r.feet().truncate().distance(before.truncate()) > 20.0);
    assert_eq!(
        ctl(r, socket, &path, &["wait", "30"]),
        Ok("waited 30 frames".into())
    );
    assert!(r.session.frame() >= frames + 60);
    let yaw = r.session.camera().yaw;
    ctl(r, socket, &path, &["turn", "-100", "0"]).expect("turn");
    assert!((r.session.camera().yaw - yaw).abs() > 0.01);
    // The fixture's inn has no floor: the player never stands.
    let why = ctl(r, socket, &path, &["ready", "--wait", "1"]).expect_err("ready");
    assert!(why.contains("does not stand yet"), "{why}");

    let png = dir.path().join("a.png");
    let a = png.to_str().expect("path");
    let saved = ctl(r, socket, &path, &["look", a]).expect("look");
    assert_eq!(saved, format!("2x1 {a}"));
    let there = ctl(r, socket, &path, &["look", a]).expect_err("a file is there");
    assert!(there.contains("creating"), "{there}");
    let same = ctl(r, socket, &path, &["compare", a, a]).expect("compare");
    assert_eq!(same, "the same: 0 of 2 pixels differ (2x1)");

    // A file of requests stops at the first refused one, and names it.
    let script = dir.path().join("bug.txt");
    let b = dir.path().join("b.png");
    let text = format!(
        "# a bug's steps\n\nwait 2\nconsole tgm\nlook {}\n",
        b.display()
    );
    std::fs::write(&script, text).expect("write");
    let file = script.to_str().expect("path");
    let why = ctl(r, socket, &path, &["run", file]).expect_err("run");
    assert_eq!(why, "line 4: console tgm: tgm: not done yet");
    assert!(!b.exists(), "nothing after it is run");
    std::fs::write(&script, "ready 5\n").expect("write");
    let why = ctl(r, socket, &path, &["run", file]).expect_err("run");
    assert!(why.ends_with("ready takes nothing"), "{why}");
    std::fs::write(&script, "state\nkeys 2 esc\nwait 1\n").expect("write");
    let ran = ctl(r, socket, &path, &["run", file]).expect("run");
    assert!(ran.ends_with("held 2 frames\nwaited 1 frames"), "{ran}");

    assert_eq!(ctl(r, socket, &path, &["stop"]), Ok("stopping".into()));
    assert!(socket.is_none() && !path.exists());
}

/// The game's process `pid` is gone, or has ended and waits to be reaped.
fn ended(pid: &str) -> bool {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat"));
    stat.map_or(true, |s| {
        s.rsplit_once(") ")
            .is_some_and(|(_, rest)| rest.starts_with('Z'))
    })
}

/// It opens a window (a GPU and a display are needed), as
/// `viewer_saves_real` does.
#[test]
#[ignore]
fn the_tool_starts_the_viewer_walks_looks_and_stops_it() {
    let Some(data) = std::env::var_os("SKYRIM_DATA") else {
        eprintln!("SKYRIM_DATA not set; skipping");
        return;
    };
    let dir = folder();
    let file = |name: &str| dir.path().join(name).to_str().expect("path").to_owned();
    let (socket, a, b, d) = (file("s"), file("a.png"), file("b.png"), file("d.png"));
    let run = |args: &[&str]| {
        let mut all = vec!["skyforge-ctl", "--socket", &socket];
        all.extend(args);
        let cli = sky_ctl::Cli::try_parse_from(all).expect("arguments");
        let mut out = Vec::new();
        sky_ctl::execute(cli, &mut out).unwrap_or_else(|e| panic!("{args:?}: {e:#}"));
        let out = String::from_utf8_lossy(&out).trim_end().to_owned();
        println!("{args:?}: {out}");
        out
    };
    let saves = file("saves");
    let started = run(&[
        "start",
        "--viewer",
        env!("CARGO_BIN_EXE_skyforge-viewer"),
        "--data",
        data.to_str().expect("data path"),
        "--cell",
        "WhiterunBanneredMare",
        "--no-audio",
        "--save-dir",
        &saves,
    ]);
    let pid = started
        .strip_prefix("standing: pid ")
        .and_then(|s| s.split_once(','))
        .expect("pid")
        .0
        .to_owned();
    assert!(!ended(&pid));
    run(&["look", &a]);
    run(&["keys", "60", "w"]);
    run(&["look", &b]);
    let differ = run(&["compare", &a, &b, &d]);
    assert!(differ.contains(" pixels differ ("), "{differ}");
    // `ready` right after `coc` waits for the arrival.
    run(&["console", "coc", "WhiterunDragonsreach"]);
    run(&["ready"]);
    let state = run(&["state"]);
    assert!(
        state.contains("place interior WhiterunDragonsreach"),
        "{state}"
    );
    run(&["stop"]);
    let end = Instant::now() + Duration::from_secs(60);
    while !ended(&pid) {
        assert!(Instant::now() < end, "the viewer is still there");
        std::thread::sleep(Duration::from_millis(100));
    }
}
