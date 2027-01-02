//! The playtest recorder over a session: the key while the world stands
//! still, and a load over the running game.

use sky_game::controls::scan_code;
use sky_game::recorder::REPORT_KEY;
use sky_game::replay::Replay;
use sky_game::session::Input;
use sky_game::sink::NoRender;
use winit::keyboard::KeyCode;

use super::common::{Headless, boot_from};

#[test]
fn a_load_begins_the_recording_anew_and_the_key_works_in_a_stopped_world() {
    let mut r = boot_from(0, |c| {
        c.record = Some("flags test".to_owned());
        c.saves.dir = c.saves.dir.join("saves");
    });
    r.until("the scripts", 60, |s, _| s.runtime().is_some());
    r.tap(KeyCode::F5);
    let save = r.dir.path().join("saves/quicksave.skysave");
    r.until("the quicksave", 60, |_, _| save.exists());
    r.wait(200);
    r.tap(KeyCode::F9);
    r.wait(300);
    r.session.pause_world(true);
    r.tap(REPORT_KEY);
    r.session.finish_saves();
    let reports = r.dir.path().join("reports");
    let folder = std::fs::read_dir(&reports)
        .expect("reports")
        .next()
        .expect("one report")
        .expect("entry")
        .path();
    let read = |f: &str| std::fs::read_to_string(folder.join(f)).expect(f);
    let trace = read("trace.txt");
    assert!(trace.contains(" loaded: quicksave"), "{trace}");
    assert!(!trace.contains("save: "), "the game left behind: {trace}");
    assert!(
        folder.join("base.skysave").exists(),
        "a base after the load"
    );
    assert!(read("input.txt").lines().count() < 320, "from the load on");
}

#[test]
fn a_later_base_tells_the_keys_the_game_holds_and_the_switches_on() {
    let mut r = boot_from(0, |c| {
        c.record = Some("flags test".to_owned());
        c.saves.dir = c.saves.dir.join("saves");
    });
    r.until("the scripts", 60, |s, _| s.runtime().is_some());
    r.console("tgm");
    let step = |r: &mut Headless, input: &Input| {
        let session = &mut r.session;
        session.step(1.0, input, &mut r.scene, &mut NoRender);
    };
    // W stays down past the quarter hour a base waits for at most, and
    // past the three minutes the one before it is then kept.
    step(&mut r, &Input::press(KeyCode::KeyW));
    for _ in 0..1200 {
        step(&mut r, &Input::default());
    }
    r.tap(REPORT_KEY);
    r.session.finish_saves();
    let reports = std::fs::read_dir(r.dir.path().join("reports")).expect("reports");
    let folder = reports.flatten().next().expect("one report").path();
    let start = std::fs::read_to_string(folder.join("start.txt")).expect("start.txt");
    let w = scan_code(KeyCode::KeyW).expect("a scan code");
    assert!(start.contains(&format!("\nheld K {w}\n")), "{start}");
    assert!(start.contains("\ntgm\n"), "{start}");
    // The same on another run of the game (where it ends is not held: the
    // fixture has no floor, and the player falls).
    let replayed = |folder: &std::path::Path| {
        let mut again = boot_from(0, |_| {});
        let replay = Replay::open(folder, false).expect("the report");
        replay.run(&mut again.session, &mut again.scene)
    };
    let out = replayed(&folder).expect("played");
    assert!(out.frames > 100, "{out:?}");
    std::fs::write(folder.join("base.skysave"), "not a save").expect("written");
    let refused = replayed(&folder).expect_err("no base");
    assert!(refused.contains("could not be loaded"), "{refused}");
}
