//! Library operations the GUI drives: placing plugins, uninstalling mods,
//! install progress, and runs whose output is captured.

use std::fs;
use std::path::{Path, PathBuf};

use sky_esp::testutil::tes4;
use sky_launcher::config::ModEntry;
use sky_launcher::{
    Error, Home, InstallOptions, InstallProgress, InstallStep, add_to_profiles, install,
    install_with_progress, uninstall,
};
use sky_loadorder::IMPLICIT_PLUGINS;
use tempfile::TempDir;

const ESM: u32 = 0x1;

fn put(dir: &Path, rel: &str, data: &[u8]) {
    let p = dir.join(rel);
    fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
    fs::write(p, data).expect("write");
}

struct Fixture {
    _t: TempDir,
    root: PathBuf,
    home: Home,
    data: PathBuf,
}

fn fixture() -> Fixture {
    let t = TempDir::new().expect("tmp");
    let root = t.path().to_path_buf();
    let data = root.join("Game/Data");
    for m in IMPLICIT_PLUGINS {
        put(&data, m, &tes4(ESM, 0, &[], None));
    }
    Fixture {
        home: Home::at(root.join("home")),
        root,
        data,
        _t: t,
    }
}

fn plugin_names(p: &sky_launcher::Profile) -> Vec<(String, bool)> {
    p.config()
        .plugins
        .iter()
        .map(|e| (e.name.clone(), e.enabled))
        .collect()
}

#[test]
fn plugins_are_placed_before_another_or_at_the_end() {
    let f = fixture();
    let i = f.home.create("Main", &f.data).expect("create");
    let mut p = i.profile(None).expect("profile");
    for n in ["A.esp", "B.esp", "C.esp"] {
        p.set_plugin_enabled(n, true);
    }
    p.place_plugin("c.esp", Some("A.esp"));
    p.place_plugin("A.esp", None);
    // Unlisted: added disabled, before B.
    p.place_plugin("New.esp", Some("b.esp"));
    // An anchor the profile does not list means the end.
    p.place_plugin("C.esp", Some("Skyrim.esm"));
    // Onto itself: nothing moves.
    p.place_plugin("B.esp", Some("B.esp"));
    let want = [
        ("New.esp", false),
        ("B.esp", true),
        ("A.esp", true),
        ("C.esp", true),
    ];
    let got = plugin_names(&p);
    assert_eq!(
        got,
        want.map(|(n, e)| (n.to_owned(), e)),
        "plugins in the profile's order"
    );
}

#[test]
fn uninstalling_a_mod_removes_its_folder_and_every_profile_entry() {
    let f = fixture();
    let i = f.home.create("Main", &f.data).expect("create");
    i.create_profile("Other", None).expect("profile");
    let src = f.root.join("download/Gone Soon");
    put(&src, "meshes/a.nif", b"a");
    let done = install(&i, &src, &InstallOptions::default()).expect("install");
    add_to_profiles(&i, &done, Some("Default")).expect("profiles");
    put(&f.root.join("download/Kept"), "meshes/b.nif", b"b");
    let kept = install(
        &i,
        &f.root.join("download/Kept"),
        &InstallOptions::default(),
    )
    .expect("install");
    add_to_profiles(&i, &kept, Some("Default")).expect("profiles");

    uninstall(&i, "gone soon").expect("uninstall");
    assert_eq!(i.installed_mods().expect("mods"), ["Kept"]);
    // Nothing hidden is left in the mods folder either.
    assert_eq!(fs::read_dir(i.mods_dir()).expect("ls").count(), 1);
    for p in ["Default", "Other"] {
        let mods = i.profile(Some(p)).expect("profile").config().mods.clone();
        assert_eq!(
            mods,
            [ModEntry {
                name: "Kept".into(),
                enabled: p == "Default"
            }],
            "{p}"
        );
    }
    assert!(matches!(uninstall(&i, "Gone Soon"), Err(Error::NoMod(_))));
    assert!(matches!(
        uninstall(&i, "../Main"),
        Err(Error::InvalidName { .. })
    ));
}

#[test]
fn installing_reports_progress_for_folders_and_zips() {
    let f = fixture();
    let i = f.home.create("Main", &f.data).expect("create");
    let src = f.root.join("download/Three");
    for n in ["meshes/a.nif", "meshes/b.nif", "textures/c.dds"] {
        put(&src, n, b"x");
    }
    let mut seen = Vec::new();
    install_with_progress(&i, &src, &InstallOptions::default(), &mut |p| seen.push(p))
        .expect("install");
    let copying = |done| InstallProgress {
        step: InstallStep::Copying,
        done,
        total: 3,
    };
    assert_eq!(seen, [copying(0), copying(1), copying(2), copying(3)]);

    let zip_path = f.root.join("download/Zipped.zip");
    {
        use std::io::Write;
        let mut z = zip::ZipWriter::new(fs::File::create(&zip_path).expect("create"));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for n in ["meshes/a.nif", "meshes/b.nif"] {
            z.start_file(n, opts).expect("start");
            z.write_all(b"x").expect("write");
        }
        z.finish().expect("finish");
    }
    let mut seen = Vec::new();
    install_with_progress(&i, &zip_path, &InstallOptions::default(), &mut |p| {
        seen.push(p);
    })
    .expect("install");
    assert_eq!(seen.first().map(|p| p.step), Some(InstallStep::Extracting));
    assert_eq!(seen.last().map(|p| (p.done, p.total)), Some((1, 2)));
}

/// Runs of a fake game: this test binary started again, doing what
/// [`runs::fake_process`] does for the role it is given.
mod runs {
    use std::io::Write;
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use sky_launcher::{GameRun, MAX_LINE_BYTES, MAX_LOG_LINES, Stream, lock_log};

    /// The role a started copy of this binary plays.
    const ROLE: &str = "SKYFORGE_TEST_ROLE";
    /// For the `launcher` role: the game's log file.
    const LOG: &str = "SKYFORGE_TEST_LOG";
    /// For the `outlive` role: a file to wait for before writing.
    const GO: &str = "SKYFORGE_TEST_GO";
    /// For the `outlive` role: a file written once every write worked.
    const DONE: &str = "SKYFORGE_TEST_DONE";

    /// This binary as a process playing `role`.
    fn fake(role: &str) -> Command {
        let mut c = Command::new(std::env::current_exe().expect("test binary"));
        c.args(["--exact", "manage::runs::fake_process", "--nocapture"])
            .env(ROLE, role);
        c
    }

    /// Writes to the standard output or error, panicking (as `println!`
    /// does) when the write fails.
    fn say(err: bool, text: &str) {
        let r = if err {
            std::io::stderr().write_all(text.as_bytes())
        } else {
            std::io::stdout().write_all(text.as_bytes())
        };
        r.expect("write");
    }

    fn wait_for(path: &Path, what: &str) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !path.exists() {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Not a test of its own: what this binary does when started as a
    /// fake process. Without [`ROLE`] it does nothing.
    #[test]
    fn fake_process() {
        let Ok(role) = std::env::var(ROLE) else {
            return;
        };
        let code = match role.as_str() {
            "streams" => {
                say(false, "out one\n");
                say(true, "err one\n");
                say(false, "crlf ending\r\n");
                3
            }
            "count" => {
                let mut out = std::io::BufWriter::new(std::io::stdout().lock());
                for n in 1..=MAX_LOG_LINES + 10 {
                    writeln!(out, "{n}").expect("write");
                }
                out.flush().expect("write");
                0
            }
            "long-line" => {
                say(false, &"x".repeat(MAX_LINE_BYTES * 3 + 10));
                0
            }
            "sleep" => {
                say(false, "started\n");
                std::thread::sleep(Duration::from_secs(30));
                0
            }
            // A launcher that starts the `outlive` game and exits at once.
            "launcher" => {
                let log = std::env::var_os(LOG).expect("log path");
                let run = GameRun::spawn(fake("outlive"), Path::new(&log)).expect("spawn");
                std::mem::forget(run);
                0
            }
            // A game that writes only once its launcher has gone.
            "outlive" => {
                wait_for(Path::new(&std::env::var_os(GO).expect("go")), "no go");
                for n in 0..100 {
                    say(n % 2 == 1, &format!("still writing {n}\n"));
                }
                let done = std::env::var_os(DONE).expect("done path");
                std::fs::write(done, "ok").expect("done");
                0
            }
            other => panic!("unknown role {other}"),
        };
        std::process::exit(code);
    }

    fn texts(run: &GameRun) -> Vec<(Stream, String)> {
        lock_log(run.log())
            .lines()
            .iter()
            .map(|l| (l.stream, l.text.clone()))
            .collect()
    }

    #[test]
    fn a_run_captures_both_streams_and_the_exit_in_the_log_and_its_file() {
        let t = tempfile::tempdir().expect("tmp");
        let file = t.path().join("logs/latest.log");
        let mut run = GameRun::spawn(fake("streams"), &file).expect("spawn");
        let status = run.wait().expect("wait");
        assert_eq!(status.code(), Some(3));
        assert_eq!(run.poll().map(|s| s.code()), Some(Some(3)));
        let lines = texts(&run);
        assert_eq!(lines.first().map(|l| l.0), Some(Stream::Launcher));
        assert!(lines[0].1.starts_with("running "), "{lines:?}");
        for want in ["out one", "err one", "crlf ending"] {
            assert!(lines.contains(&(Stream::Game, want.into())), "{lines:?}");
        }
        assert_eq!(
            lines.last(),
            Some(&(Stream::Launcher, "exited with code 3".into()))
        );
        // The exit is noted once, however often the run is polled.
        run.poll();
        assert_eq!(
            texts(&run)
                .iter()
                .filter(|l| l.1.contains("exited"))
                .count(),
            1
        );
        let text = std::fs::read_to_string(&file).expect("log file");
        assert!(text.starts_with("[launcher] running "), "{text}");
        assert!(text.contains("out one\n") && text.contains("err one\n"));
        assert!(text.ends_with("[launcher] exited with code 3\n"), "{text}");
    }

    #[test]
    fn polling_does_not_block_and_a_run_can_be_killed() {
        let t = tempfile::tempdir().expect("tmp");
        let mut run = GameRun::spawn(fake("sleep"), &t.path().join("log")).expect("spawn");
        // Neither waits for the game to end (it sleeps 30 s): a call that did
        // would find it ended.
        assert!(run.poll().is_none());
        assert!(run.running());
        // Output shows while the game still runs.
        let deadline = Instant::now() + Duration::from_secs(20);
        while !texts(&run).iter().any(|l| l.1 == "started") {
            assert!(Instant::now() < deadline, "no output");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(run.running());
        run.kill().expect("kill");
        while run.running() {
            assert!(Instant::now() < deadline, "did not stop");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(run.poll().is_some_and(|s| !s.success()));
        let last = texts(&run).pop().expect("a line");
        assert_eq!(last.0, Stream::Launcher);
        assert!(
            last.1.starts_with("ended") || last.1.starts_with("exited with code"),
            "{last:?}"
        );
    }

    #[test]
    fn a_long_run_keeps_only_the_last_lines_and_its_file_keeps_all() {
        let t = tempfile::tempdir().expect("tmp");
        let file = t.path().join("log");
        let mut run = GameRun::spawn(fake("count"), &file).expect("spawn");
        run.wait().expect("wait");
        let in_file = std::fs::read_to_string(&file).expect("log file");
        let in_file: Vec<&str> = in_file
            .lines()
            .map(|l| l.strip_prefix("[launcher] ").unwrap_or(l))
            .collect();
        let log = lock_log(run.log());
        assert_eq!(log.lines().len(), MAX_LOG_LINES);
        // The command line and 1 to 11 at least were dropped; the file
        // has them all.
        assert!(log.dropped() >= 12);
        assert_eq!(log.dropped() + MAX_LOG_LINES, in_file.len());
        let kept: Vec<&str> = log.lines().iter().map(|l| l.text.as_str()).collect();
        assert_eq!(kept, in_file[log.dropped()..]);
        let n = (MAX_LOG_LINES + 10).to_string();
        assert_eq!(kept[kept.len() - 2..], [n.as_str(), "exited with code 0"]);
        assert!(in_file.contains(&"1"));
    }

    #[test]
    fn a_line_without_a_break_is_split_and_its_file_keeps_it_whole() {
        let t = tempfile::tempdir().expect("tmp");
        let file = t.path().join("log");
        let mut run = GameRun::spawn(fake("long-line"), &file).expect("spawn");
        run.wait().expect("wait");
        let pieces: Vec<usize> = texts(&run)
            .iter()
            .filter(|l| l.0 == Stream::Game && l.1.starts_with("xxx"))
            .map(|l| l.1.len())
            .collect();
        assert!(pieces.iter().all(|&n| n <= MAX_LINE_BYTES), "{pieces:?}");
        assert!(pieces.contains(&10), "{pieces:?}");
        assert!(pieces.len() >= 4, "{pieces:?}");
        let text = std::fs::read_to_string(&file).expect("log file");
        assert!(text.contains(&"x".repeat(MAX_LINE_BYTES * 3 + 10)));
    }

    /// The game's output does not pass through the launcher, so a game
    /// keeps writing (and running) after the launcher that started it
    /// has exited.
    #[test]
    fn a_game_outlives_its_launcher() {
        let t = tempfile::tempdir().expect("tmp");
        let log = t.path().join("logs/latest.log");
        let go = t.path().join("go");
        let done = t.path().join("done");
        let status = fake("launcher")
            .env(LOG, &log)
            .env(GO, &go)
            .env(DONE, &done)
            .stdout(Stdio::null())
            .status()
            .expect("launcher");
        assert!(status.success());
        // The launcher has exited; now the game writes.
        std::fs::write(&go, "").expect("go");
        wait_for(&done, "the game did not finish its writes");
        assert_eq!(std::fs::read_to_string(&done).expect("done"), "ok");
        let text = std::fs::read_to_string(&log).expect("log file");
        assert!(text.contains("still writing 0\n"), "{text}");
        assert!(text.contains("still writing 99\n"), "{text}");
    }

    #[test]
    fn a_program_that_does_not_exist_is_an_error_naming_it() {
        let t = tempfile::tempdir().expect("tmp");
        let e = GameRun::spawn(
            Command::new("/nonexistent/skyforge-viewer"),
            &t.path().join("log"),
        )
        .expect_err("no such program");
        assert!(
            e.to_string().contains("/nonexistent/skyforge-viewer"),
            "{e}"
        );
    }
}
