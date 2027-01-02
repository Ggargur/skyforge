//! The playtest recorder over the game's files: a report of a short stretch
//! of play, and that stretch played again from its base save.

use std::path::Path;

use glam::Vec3;
use sky_game::controls::{ControlMap, Device, scan_code};
use sky_game::recorder::REPORT_KEY;
use sky_game::replay::Replay;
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
    r.until("the scripts", 60, |s, _| {
        s.runtime().is_some() && s.stands()
    });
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
    r.console("player.setav health 300");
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
    let input = read("input.txt");
    assert!(
        input.contains("\tL player.setav health 300"),
        "a console line"
    );
    let replay = |folder: &Path, correct| {
        let mut again = mare(false).expect("the game's files");
        let replay = Replay::open(folder, correct).expect("the report");
        let out = replay
            .run(&mut again.session, &mut again.scene)
            .expect("played");
        (again, out)
    };
    let folder = reports.join(name);

    // Cut off while the walk forward is held, the replay lets go of it.
    let whole = std::fs::read_to_string(folder.join("input.txt")).expect("input");
    let held = format!("K {} 1", scan_code(KeyCode::KeyW).expect("a scan code"));
    let from = whole
        .lines()
        .position(|l| l.contains(&held))
        .expect("pressed");
    let cut: Vec<&str> = whole.lines().take(from + 20).collect();
    std::fs::write(folder.join("input.txt"), cut.join("\n")).expect("written");
    let (mut cut, _) = replay(&folder, false);
    cut.wait(30);
    let stopped = cut.feet();
    cut.wait(60);
    assert!(cut.feet().distance(stopped) < 4.0, "walks on");
    std::fs::write(folder.join("input.txt"), whole).expect("written");

    let (again, out) = replay(&folder, false);
    eprintln!("replay: {out:?}");
    assert!(
        again.session.space() == r.session.space(),
        "the door was not gone through"
    );
    assert!(out.left.is_none(), "{out:?}");
    let off = again.feet().distance(ended);
    assert!(off < 100.0 && out.end_off < 100.0, "{off} off, {out:?}");
    let turned = (again.session.camera().yaw - looking).abs();
    assert!(turned < 0.1, "{turned}");
    let mut again = again;
    assert_eq!(again.console("player.getav health"), "health >> 300.00");

    // Without the walk forward the replay leaves the path: it says where,
    // and when asked puts the player back, so the door is still reached.
    let walk = format!("K {} ", scan_code(KeyCode::KeyW).expect("a scan code"));
    let without: String = input
        .lines()
        .map(|l| {
            let fields = l.split('\t').filter(|f| !f.starts_with(&walk));
            fields.collect::<Vec<_>>().join("\t") + "\n"
        })
        .collect();
    assert_ne!(without, input);
    std::fs::write(folder.join("input.txt"), without).expect("written");
    let (_, out) = replay(&folder, false);
    let left = out.left.expect("left the path");
    assert!(
        left.at < 0.0 && left.recorded.distance(left.here) > 32.0,
        "{left:?}"
    );
    assert!(out.end_off > 100.0 && out.corrections == 0, "{out:?}");
    let (back, out) = replay(&folder, true);
    assert!(out.corrections > 0 && out.end_off < 100.0, "{out:?}");
    assert!(back.session.space() == r.session.space(), "{out:?}");
}
