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

#[cfg(unix)]
mod runs {
    use std::process::Command;
    use std::time::{Duration, Instant};

    use sky_launcher::{GameRun, MAX_LOG_LINES, Stream, lock_log};

    fn sh(script: &str) -> Command {
        let mut c = Command::new("sh");
        c.arg("-c").arg(script);
        c
    }

    #[test]
    fn a_run_captures_both_streams_the_exit_and_a_log_file() {
        let t = tempfile::tempdir().expect("tmp");
        let file = t.path().join("logs/latest.log");
        let mut run = GameRun::spawn(
            sh("echo out one; echo err one >&2; printf 'crlf ending\\r\\n'; exit 3"),
            Some(&file),
        )
        .expect("spawn");
        let status = run.wait().expect("wait");
        assert_eq!(status.code(), Some(3));
        assert_eq!(run.poll().map(|s| s.code()), Some(Some(3)));
        let log = lock_log(run.log());
        let lines: Vec<(Stream, &str)> = log
            .lines()
            .iter()
            .map(|l| (l.stream, l.text.as_str()))
            .collect();
        assert_eq!(lines.first().map(|l| l.0), Some(Stream::Launcher));
        assert!(lines[0].1.starts_with("running sh -c"), "{lines:?}");
        assert!(lines.contains(&(Stream::Out, "out one")), "{lines:?}");
        assert!(lines.contains(&(Stream::Err, "err one")), "{lines:?}");
        assert!(lines.contains(&(Stream::Out, "crlf ending")), "{lines:?}");
        assert_eq!(
            lines.last(),
            Some(&(Stream::Launcher, "exited with code 3"))
        );
        // The exit is noted once, however often the run is polled.
        assert_eq!(
            log.lines()
                .iter()
                .filter(|l| l.text.contains("exited"))
                .count(),
            1
        );
        let text = std::fs::read_to_string(&file).expect("log file");
        assert!(text.contains("out one\n") && text.contains("err one\n"));
        assert!(text.ends_with("[launcher] exited with code 3\n"), "{text}");
    }

    #[test]
    fn polling_does_not_block_and_a_run_can_be_killed() {
        let mut run = GameRun::spawn(sh("echo started; exec sleep 30"), None).expect("spawn");
        let t = Instant::now();
        assert!(run.running());
        assert!(t.elapsed() < Duration::from_secs(1));
        // Output shows while the game still runs.
        let deadline = Instant::now() + Duration::from_secs(10);
        while !lock_log(run.log())
            .lines()
            .iter()
            .any(|l| l.text == "started")
        {
            assert!(Instant::now() < deadline, "no output");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(run.running());
        run.kill().expect("kill");
        while run.running() {
            assert!(Instant::now() < deadline, "did not stop");
            std::thread::sleep(Duration::from_millis(10));
        }
        let log = lock_log(run.log());
        assert!(
            log.lines()
                .back()
                .is_some_and(|l| l.text.starts_with("ended"))
        );
    }

    #[test]
    fn a_long_run_keeps_only_the_last_lines() {
        let n = MAX_LOG_LINES + 10;
        let mut run = GameRun::spawn(sh(&format!("seq 1 {n}")), None).expect("spawn");
        run.wait().expect("wait");
        let log = lock_log(run.log());
        assert_eq!(log.lines().len(), MAX_LOG_LINES);
        // The command line, then 1..=n, then the exit: 12 dropped.
        assert_eq!(log.dropped(), 12);
        assert_eq!(log.lines().front().map(|l| l.text.as_str()), Some("12"));
        assert!(log.text().ends_with("exited with code 0\n"));
    }

    #[test]
    fn a_program_that_does_not_exist_is_an_error_naming_it() {
        let e = GameRun::spawn(Command::new("/nonexistent/skyforge-viewer"), None)
            .expect_err("no such program");
        assert!(
            e.to_string().contains("/nonexistent/skyforge-viewer"),
            "{e}"
        );
    }
}
