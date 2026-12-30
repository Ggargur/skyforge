//! The playtest recorder over a session: the key while the world stands
//! still, and a load over the running game.

use sky_game::recorder::REPORT_KEY;
use winit::keyboard::KeyCode;

use super::common::boot_from;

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
