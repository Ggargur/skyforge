//! The playtest recorder over the game's files: a report of a short stretch
//! of play, and that stretch played again from its base save.

use glam::Vec3;
use sky_game::controls::{ControlMap, Device, key_of_scan, scan_code};
use sky_game::recorder::{REPORT_KEY, decode};
use sky_game::session::Input;
use sky_game::sink::{NoRender, SceneSink};
use winit::keyboard::KeyCode;

use super::common::Headless;
use super::common::real::{Place, start};

/// A `BasicWoodenPlate01` on a table and the door out, of the Bannered Mare.
const PLATE: Vec3 = Vec3::new(199.9, -748.9, 130.5);
const DOOR: Vec3 = Vec3::new(-128.0, -1152.0, 120.2);

fn mare(record: bool) -> Option<Headless> {
    start(Place::Cell("WhiterunBanneredMare"), |c| {
        c.record = record.then(|| "flags test".to_owned());
        // So that the reports, beside it, stay in the test's folder.
        c.saves.dir = c.saves.dir.join("saves");
    })
}

#[test]
#[ignore]
fn a_report_of_a_short_stretch_plays_again_to_about_the_same_place() {
    let Some(mut r) = mare(true) else { return };
    let map = ControlMap::load(r.session.vfs());
    let report_code = scan_code(REPORT_KEY).expect("a scan code");
    // The game's own file names it only as a plain function key, in a
    // context that gives each of those its own name.
    for context in 0..32 {
        for b in map.context(context) {
            let chords = b.chords(Device::Keyboard);
            let taken = chords.iter().any(|c| c.contains(&report_code));
            assert!(!taken || b.event == "F10", "context {context}: {b:?}");
        }
    }

    // Walk, take the plate, turn, and go out by the door.
    r.hold(KeyCode::KeyS, 20);
    r.walk_to(PLATE, 110.0);
    r.face(PLATE);
    r.tap(KeyCode::KeyE);
    r.wait(20);
    r.walk_to(DOOR, 130.0);
    r.face(DOOR);
    r.tap(KeyCode::KeyE);
    r.until("outside", 120, |s, _| {
        s.stands() && matches!(s.space(), sky_game::travel::SpaceKey::Exterior(_))
    });
    r.hold(KeyCode::KeyW, 60);
    r.wait(30);
    let ended = r.feet();
    let looking = r.session.camera().yaw;
    // The key, and the console with words.
    r.tap(REPORT_KEY);
    assert!(
        r.session
            .last_notice()
            .is_some_and(|n| n.starts_with("Writing report ")),
        "{:?}",
        r.session.last_notice()
    );
    let said = r.console("report the door, it stuck");
    r.session.finish_saves();
    let reports = r.dir.path().join("reports");
    let name = said.split(' ').nth(1).expect("the name");
    let read = |f: &str| std::fs::read_to_string(reports.join(name).join(f)).expect(f);
    assert_eq!(read("words.txt"), "the door, it stuck");
    assert_eq!(std::fs::read_dir(&reports).expect("reports").count(), 2);
    let trace = read("trace.txt");
    for part in ["activate ", "cell WhiterunBanneredMare", "report made in "] {
        assert!(trace.contains(part), "no {part:?} in {trace}");
    }
    let options = read("options.txt");
    assert!(options.starts_with("flags test\nskyforge "), "{options}");
    assert!(options.contains("plugin Skyrim.esm"), "{options}");

    // Again: the base loaded, then the input frame by frame.
    let Some(mut again) = mare(false) else { return };
    let base = reports.join(name).join("base.skysave");
    std::fs::create_dir_all(again.dir.path().join("saves")).expect("folder");
    for to in ["quicksave.skysave", "saves/quicksave.skysave"] {
        std::fs::copy(&base, again.dir.path().join(to)).expect("the base");
    }
    again.quickload();
    // What the save does not hold: here only the keys that were down.
    let mut held = Input::default();
    for code in read("start.txt")
        .lines()
        .filter_map(|l| l.strip_prefix("held K "))
    {
        let code = key_of_scan(code.parse().expect("a code")).expect("a key");
        held.merge(Input::press(code));
    }
    let input = read("input.txt");
    let mut frames = 0;
    for line in input.lines() {
        let (dt, waited, mut input) = decode(line).expect(line);
        if frames == 0 {
            input.merge(std::mem::take(&mut held));
        }
        // The report key would write another.
        input.keys.retain(|k| k.code != REPORT_KEY);
        // Loading takes its own time in each run: a trip still under way
        // is waited for, and the frames the first run spent in one are
        // left out once the second has arrived.
        if waited && !again.session.waiting() {
            continue;
        }
        if !waited && again.session.waiting() {
            again.until("the arrival", 120, |s, _| !s.waiting());
        }
        again
            .session
            .step(dt, &input, &mut again.scene, &mut NoRender);
        again.session.presented(again.scene.load_stats());
        std::thread::sleep(std::time::Duration::from_millis(2));
        frames += 1;
    }
    let off = again.feet().distance(ended);
    let turned = (again.session.camera().yaw - looking).abs();
    eprintln!("replay: {frames} frames, {off:.1} units off, {turned:.3} rad of yaw off");
    assert!(
        again.session.space() == r.session.space(),
        "the door was not gone through"
    );
    assert!(off < 100.0, "{off} off");
}
