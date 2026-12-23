//! The journal's quests from the game's own records, with a few quests
//! running. Needs SKYRIM_DATA (a Skyrim SE Data dir).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use sky_game::boot::{GameLog, VfsScripts};
use sky_game::journal;
use sky_game::names::Names;
use sky_loadorder::GlobalFormId;
use sky_runtime::Runtime;
use sky_vfs::Vfs;
use sky_world::World;

/// `Skyrim.esm` quests (FormIDs, UESP): "Unbound", "Before the Storm",
/// "Bleak Falls Barrow" and "The Forsworn Conspiracy".
const MQ101: u64 = 0x3372B;
const MQ102: u64 = 0x4E50D;
const MQ103: u64 = 0xD0800;
const MS01: u64 = 0x18B4B;
/// A quest "Before the Storm" asks about: its stage 10 done picks one of
/// the two texts of the companion the player left Helgen with.
const COMPANION: u64 = 0x2BF9C;

fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"))
}

fn game() -> (Arc<World<'static>>, Arc<Vfs>, Names, Runtime) {
    let setup = sky_game::setup::load_cell(&data_dir(), None, None, "WhiterunBanneredMare")
        .expect("load cell");
    let (names, problems) = Names::load(&setup.world, &setup.vfs, "english");
    assert!(problems.is_empty(), "{problems:?}");
    let rt = Runtime::new(
        setup.world.clone(),
        VfsScripts(setup.vfs.clone()),
        GameLog::new(None).expect("log"),
    );
    (setup.world, setup.vfs, names, rt)
}

fn run(rt: &mut Runtime) {
    for _ in 0..200 {
        rt.advance_time(Duration::from_millis(100), false, 0.001);
        rt.update(Duration::from_millis(5));
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn running_quests_show_their_names_texts_and_objectives() {
    let (world, _vfs, names, mut rt) = game();
    let started = Instant::now();
    let mut set = 0;
    // The main quest's first four, and stages of each with a log or an
    // objective to show.
    rt.start_quest(GlobalFormId(COMPANION));
    assert!(rt.set_stage(GlobalFormId(COMPANION), 10));
    run(&mut rt);
    for (quest, stage) in [(MQ101, 200), (MQ102, 10), (MQ103, 10), (MS01, 10)] {
        let id = GlobalFormId(quest);
        rt.start_quest(id);
        set += usize::from(rt.set_stage(id, stage));
        run(&mut rt);
    }
    eprintln!("{set} stages set in {:.2?}", started.elapsed());
    assert_eq!(set, 4);
    let t = Instant::now();
    let (quests, misc) = journal::quests(&mut rt, &world, Some(&names));
    eprintln!(
        "journal of {} states: {:.2?}",
        rt.journal_quests().len(),
        t.elapsed()
    );
    for q in &quests {
        eprintln!("{:?} kind {} {:?}", q.name, q.kind, q.description);
        for o in &q.objectives {
            eprintln!("  - {:?} done {}", o.text, o.completed);
        }
    }
    for o in &misc {
        eprintln!("misc {:?}", o.text);
    }
    let unbound = quests
        .iter()
        .find(|q| q.name == "Unbound")
        .expect("Unbound");
    assert!(unbound.description.contains("Helgen"), "{unbound:?}");
    assert!(unbound.objectives.iter().any(|o| o.text == "Escape Helgen"));
    let storm = quests
        .iter()
        .find(|q| q.name == "Before the Storm")
        .expect("Before the Storm");
    assert!(
        storm
            .objectives
            .iter()
            .any(|o| o.text.contains("Riverwood"))
    );
    // Its stage 10 opens with a bare entry; the text is in the ones after.
    assert!(!storm.description.is_empty(), "{storm:?}");
    assert!(unbound.completed, "stage 200 completes it");
    assert!(!misc.is_empty(), "a miscellaneous objective");
    assert!(quests.iter().all(|q| !q.name.is_empty() && q.kind <= 11));
    // Tracking toggles, and the entry says so.
    let q = quests
        .iter()
        .find(|q| !q.completed)
        .expect("a running quest");
    let id = GlobalFormId(q.id);
    assert!(rt.set_quest_active(id, true));
    let (again, _) = journal::quests(&mut rt, &world, Some(&names));
    assert!(again.iter().any(|a| a.id == q.id && a.active));
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_help_topics_are_the_pc_lists_messages_with_the_keys_bound() {
    let (world, vfs, names, _) = game();
    let keys = sky_game::controls::ControlMap::load(&vfs);
    let help = journal::help(&world, &names, &keys);
    // `HelpManualPC` has 43 with Update and Dawnguard over it.
    assert_eq!(help.len(), 43);
    assert!(help.is_sorted_by(|a, b| a.title <= b.title));
    let text = |title: &str| {
        let found = help.iter().find(|h| h.title == title);
        found.expect(title).text.clone()
    };
    assert_eq!(
        text("Lockpicking").find("Use "),
        Some(0),
        "{}",
        text("Lockpicking")
    );
    assert!(text("Movement").contains("W/S/A/D"), "{}", text("Movement"));
    for h in &help {
        assert!(!h.text.contains(['[', '\r']), "{}: {}", h.title, h.text);
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_controls_rows_are_the_remappable_events_with_their_art() {
    let (_, vfs, _, _) = game();
    let rows = journal::controls(&sky_game::controls::ControlMap::load(&vfs));
    let art: Vec<_> = rows
        .iter()
        .map(|r| (r.event.as_str(), r.button.as_str()))
        .collect();
    assert_eq!(art[0], ("Forward", "W"));
    for row in [
        ("Right Attack/Block", "Mouse1"),
        ("Jump", "Space"),
        ("Sneak", "L-Ctrl"),
    ] {
        assert!(art.contains(&row), "{row:?} {art:?}");
    }
    // Each has art of its own.
    assert!(art.iter().all(|r| !r.1.is_empty()), "{art:?}");
    assert!(!art.iter().any(|r| r.0 == "Hotkey1"), "{art:?}");
}
