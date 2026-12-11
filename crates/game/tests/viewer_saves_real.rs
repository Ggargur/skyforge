//! Smoke run of the viewer's autosave on a load door, on the real game
//! data: the viewer starts in the Bannered Mare, goes through the door
//! nearest the player (`--door-at`) out to Whiterun, autosaves on the
//! arrival, then quicksaves and quickloads there and exits. The test
//! reads the autosave back and checks where it put the player.
//!
//! It opens a window (a GPU and a display are needed). Run it in a memory
//! scope, as every viewer run:
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" systemd-run --user --scope -p MemoryMax=6G \
//!     cargo test -p sky-game --release --test viewer_saves_real -- --ignored --nocapture
//! ```

use std::path::PathBuf;
use std::process::Command;

use sky_save::Space;

fn data_dir() -> Option<PathBuf> {
    let d = std::env::var_os("SKYRIM_DATA").map(PathBuf::from);
    if d.is_none() {
        eprintln!("SKYRIM_DATA not set; skipping");
    }
    d
}

#[test]
#[ignore]
fn the_viewer_autosaves_on_a_load_door_and_loads_it_again() {
    let Some(data) = data_dir() else {
        return;
    };
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("viewer-autosave");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("save dir");
    let out = Command::new(env!("CARGO_BIN_EXE_skyforge-viewer"))
        .arg("--data")
        .arg(&data)
        .args(["--cell", "WhiterunBanneredMare", "--no-audio"])
        .args([
            "--door-at",
            "300",
            "--quicksave-at",
            "700",
            "--quickload-at",
            "900",
        ])
        .args(["--max-frames", "1100"])
        .arg("--save-dir")
        .arg(&dir)
        .output()
        .expect("the viewer runs");
    let log = String::from_utf8_lossy(&out.stderr);
    let lines = |p: &str| -> Vec<&str> { log.lines().filter(|l| l.starts_with(p)).collect() };
    for l in lines("save:").into_iter().chain(lines("load:")) {
        println!("{l}");
    }
    assert!(out.status.success(), "the viewer failed:\n{log}");

    let path = sky_game::saves::autosave_path(&dir);
    assert!(path.exists(), "no autosave:\n{log}");
    assert!(
        lines("save:").iter().any(|l| l.contains("autosave")),
        "the autosave is logged"
    );
    // The quicksave made outside loads, and the references are shown
    // again over the frames after it.
    assert!(
        lines("load:").iter().any(|l| l.contains("quicksave")),
        "the quicksave loaded:\n{log}"
    );
    assert!(
        lines("load:").iter().any(|l| l.contains("shown again")),
        "the references shown again:\n{log}"
    );
    assert!(!log.contains("panicked"), "{log}");

    let setup =
        sky_game::setup::load_cell(&data, None, None, "WhiterunBanneredMare").expect("load");
    let ws = setup
        .world
        .worldspace_id("WhiterunWorld")
        .expect("WhiterunWorld");
    let bytes = std::fs::read(&path).expect("read");
    let (save, report) = sky_save::read(&bytes, setup.world.load_order()).expect("decode");
    assert_eq!(report.dropped_forms, 0);
    let player = save.player.expect("the player's place");
    assert_eq!(
        player.space,
        Space::Exterior(ws),
        "saved on the arrival outside"
    );
    assert!(player.position.iter().all(|v| v.is_finite()));
    assert!(!save.runtime.quests.is_empty(), "the game state is in it");
}
