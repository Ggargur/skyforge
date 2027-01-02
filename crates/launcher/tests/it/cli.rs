//! The `skyforge-launcher` binary: relative paths given from one folder
//! still work from another, and a closed stdout ends it quietly.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use sky_esp::testutil::tes4;
use sky_launcher::{Home, Instance};
use sky_loadorder::IMPLICIT_PLUGINS;
use tempfile::TempDir;

const ESM: u32 = 0x1;
const BIN: &str = env!("CARGO_BIN_EXE_skyforge-launcher");

fn put(dir: &Path, rel: &str, data: &[u8]) {
    let p = dir.join(rel);
    fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
    fs::write(p, data).expect("write");
}

/// `<root>/Game/Data` with the five masters.
fn game_data(root: &Path) -> PathBuf {
    let data = root.join("Game/Data");
    for m in IMPLICIT_PLUGINS {
        put(&data, m, &tes4(ESM, 0, &[], None));
    }
    data
}

/// Runs the launcher in folder `cwd`; fails the test unless it succeeds.
fn run(cwd: &Path, args: &[&str]) -> String {
    let out: Output = Command::new(BIN)
        .args(args)
        .current_dir(cwd)
        .env_remove("SKYFORGE_LAUNCHER_HOME")
        .output()
        .expect("run launcher");
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success(),
        "{args:?} in {}: {}\n{stdout}{}",
        cwd.display(),
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    stdout
}

#[test]
fn a_relative_data_folder_and_home_work_from_another_folder() {
    let t = TempDir::new().expect("tmp");
    let root = t.path();
    let data = game_data(root);
    // Run from the game folder with a relative home and Data.
    run(
        &root.join("Game"),
        &[
            "--home", "../home", "instance", "create", "R", "--data", "Data",
        ],
    );
    let i = Home::at(root.join("home")).instance("R").expect("open");
    assert!(i.game_data().is_absolute(), "{}", i.game_data().display());
    assert_eq!(
        fs::canonicalize(i.game_data()).ok(),
        fs::canonicalize(&data).ok()
    );

    // From the root, with the home relative to it.
    let plugins = run(root, &["--home", "home", "plugins", "R"]);
    assert!(plugins.contains("Skyrim.esm"), "{plugins}");

    // `instance set --data` is stored absolute too.
    run(
        &data,
        &[
            "--home",
            "../../home",
            "instance",
            "set",
            "R",
            "--data",
            ".",
        ],
    );
    let i = Home::at(root.join("home")).instance("R").expect("open");
    assert!(i.game_data().is_absolute());
    run(root, &["--home", "home", "plugins", "R"]);
}

#[test]
fn launch_with_a_relative_home_passes_an_absolute_instance() {
    let t = TempDir::new().expect("tmp");
    let root = t.path();
    let data = game_data(root);
    let data = data.to_string_lossy().into_owned();
    run(
        root,
        &["--home", "lh", "instance", "create", "T", "--data", &data],
    );
    let line = run(root, &["--home", "lh", "launch", "T", "--dry-run"]);
    let mut words = line.split_whitespace();
    words.find(|w| *w == "--instance").expect("--instance");
    let dir = Path::new(words.next().expect("instance folder"));
    // The viewer runs inside the instance folder, so a relative path would
    // name a folder that is not there.
    assert!(dir.is_absolute(), "{line}");
    assert!(dir.join("instance.toml").is_file(), "{line}");
}

#[test]
fn an_mo2_import_from_inside_mo2_keeps_its_mods() {
    let t = TempDir::new().expect("tmp");
    let root = t.path();
    let data = game_data(root);
    let mo2 = root.join("MO2");
    put(
        &mo2,
        "ModOrganizer.ini",
        b"[General]\ngameName=Skyrim Special Edition\n",
    );
    put(&mo2, "mods/Alpha/meshes/a.nif", b"a");
    put(&mo2, "mods/Beta/meshes/b.nif", b"b");
    put(&mo2, "overwrite/meshes/o.nif", b"o");
    put(&mo2, "profiles/P/modlist.txt", b"+Beta\r\n-Alpha\r\n");
    let data = data.to_string_lossy().into_owned();
    let home = root.join("home");
    let home = home.to_string_lossy().into_owned();

    // Relative profile folder, run from inside the MO2 folder.
    run(
        &mo2,
        &[
            "--home",
            &home,
            "import-mo2",
            "profiles/P",
            "--name",
            "M",
            "--data",
            &data,
        ],
    );
    let i = Home::at(&home).instance("M").expect("open");
    assert_eq!(i.mods_dir(), mo2.join("mods"));
    assert_eq!(i.overwrite_dir(), mo2.join("overwrite"));

    // Another folder sees the same mods, and a profile change (which syncs
    // the list with the mods folder) keeps them.
    let list = run(root, &["--home", &home, "mod", "list", "M"]);
    assert!(
        list.contains("- Alpha") && list.contains("+ Beta"),
        "{list}"
    );
    run(root, &["--home", &home, "mod", "enable", "M", "Alpha"]);
    let p = Instance::open(i.dir())
        .expect("open")
        .profile(None)
        .expect("profile");
    let mods: Vec<(&str, bool)> = p
        .config()
        .mods
        .iter()
        .map(|m| (m.name.as_str(), m.enabled))
        .collect();
    assert_eq!(mods, [("Alpha", true), ("Beta", true)]);
}

#[test]
fn a_closed_stdout_ends_the_launcher_quietly() {
    let t = TempDir::new().expect("tmp");
    let root = t.path();
    let data = game_data(root);
    let home = Home::at(root.join("home"));
    let mut i = home.create("Big", &data).expect("create");
    // More output than a pipe buffers, so the launcher is still writing
    // when the reader goes away.
    i.config_mut().launch.args = (0..4000).map(|n| format!("--arg-number-{n:08}")).collect();
    i.save().expect("save");

    let mut child = Command::new(BIN)
        .args(["--home"])
        .arg(home.root())
        .args(["instance", "show", "Big"])
        .env_remove("SKYFORGE_LAUNCHER_HOME")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    // Read the first line, then close the pipe (as `| head -1` does).
    let mut stdout = child.stdout.take().expect("stdout");
    let mut first = [0u8; 16];
    stdout.read_exact(&mut first).expect("read");
    drop(stdout);
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .expect("stderr")
        .read_to_string(&mut stderr)
        .expect("read stderr");
    let status = child.wait().expect("wait");
    assert!(!stderr.contains("panicked"), "{stderr}");
    assert!(status.success(), "{status}: {stderr}");
}
