//! Objects one talks to, over the real data (part of #516): Mephala behind
//! the Whispering Door, the Augur of Dunlain and the Night Mother. Needs a
//! GPU and SKYRIM_DATA.
//!
//! ```sh
//! SKYRIM_DATA="<Skyrim>/Data" cargo test -p sky-game \
//!     --test it talking_objects_real:: -- --ignored --nocapture
//! ```

use sky_game::audio::fake::FakeAudio;
use sky_loadorder::GlobalFormId;
use winit::keyboard::KeyCode;

use crate::common::Headless;
use crate::common::real::{Place, start};

const DA08: GlobalFormId = GlobalFormId(0x0004_A37B);
const DOOR_VOICE: GlobalFormId = GlobalFormId(0x0004_A38A);
const MG04: GlobalFormId = GlobalFormId(0x0001_F254);
const AUGUR: GlobalFormId = GlobalFormId(0x0010_8D7C);
const DB_RECURRING: GlobalFormId = GlobalFormId(0x0001_EA5A);

fn game(cell: &str) -> Option<Headless> {
    start(Place::Cell(cell), |c| {
        c.ui.on = true;
        c.audio = Some(Box::new(FakeAudio::timed));
    })
}

fn done(r: &Headless, quest: GlobalFormId, stage: u16) -> bool {
    let rt = r.session.runtime().expect("runtime");
    rt.quest(quest)
        .is_some_and(|q| q.stages_done.contains(&stage))
}

fn talking_to(r: &Headless) -> Option<GlobalFormId> {
    r.session.runtime().and_then(|rt| rt.dialogue_with())
}

/// The voice files of `voice` (a voice type's folder) played so far.
fn voiced(r: &Headless, voice: &str) -> usize {
    let played = &r.session.audio().expect("audio").out.played;
    played.iter().filter(|p| p.1.contains(voice)).count()
}

fn console(r: &mut Headless, line: &str) {
    let answer = r.session.console_checked(line).expect("the console");
    eprintln!("> {line}\n{answer}");
}

/// Asks the first topic listed, again and again, until `stage` is done.
fn ask_until(r: &mut Headless, quest: GlobalFormId, stage: u16) {
    for _ in 0..1800 {
        if done(r, quest, stage) {
            return;
        }
        r.session.choose_topic(0);
        r.wait(20);
    }
    panic!("stage {stage} is not done");
}

/// The Whispering Door blocks its activation and has its script activate
/// the talking activator instead.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn the_whispering_door_talks_and_its_quest_goes_on() {
    let Some(mut r) = game("WhiterunDragonsreach") else {
        return;
    };
    console(&mut r, "setstage da08 20");
    r.wait(30);
    let door = r
        .session
        .runtime()
        .and_then(|rt| rt.alias_ref(DA08, 1))
        .expect("the door");
    console(&mut r, &format!("player.moveto {:x}", door.local_id()));
    r.wait(120);
    console(&mut r, &format!("{:x}.activate", door.local_id()));
    r.until("Mephala answers", 600, |s, _| {
        s.runtime().and_then(|rt| rt.dialogue_with()) == Some(DOOR_VOICE)
    });
    r.wait(30);
    // She has no greeting: the question asked is answered in her voice.
    assert!(r.session.choose_topic(0));
    r.wait(30);
    assert!(voiced(&r, "da08_") > 0);
    // The player backs out, and starts again.
    r.tap(KeyCode::Tab);
    r.until("the menu closed", 1800, |s, _| !s.menu_open());
    assert_eq!(talking_to(&r), None);
    console(&mut r, &format!("{:x}.activate", door.local_id()));
    r.until("Mephala again", 600, |s, _| {
        s.runtime().and_then(|rt| rt.dialogue_with()) == Some(DOOR_VOICE)
    });
    ask_until(&mut r, DA08, 25);
}

/// The College's main line: the voices of the Midden speak from their
/// markers, the door opens, and the Augur is talked to.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn the_augur_of_dunlain_speaks_and_is_talked_to() {
    let Some(mut r) = game("WinterholdCollegeMidden02") else {
        return;
    };
    console(&mut r, "setstage mg04 40");
    r.wait(30);
    // The three places on the way whose triggers wake the voices.
    for trigger in [0x4FA19_u32, 0x4FA18, 0x4FA1A] {
        console(&mut r, &format!("player.moveto {trigger:x}"));
        r.wait(600);
    }
    r.until("the Augur", 3600, |s, _| {
        s.runtime().is_some_and(|rt| !rt.is_disabled(AUGUR))
    });
    console(&mut r, "player.moveto 108d7c");
    r.wait(120);
    console(&mut r, "108d7c.activate");
    r.until("the Augur answers", 600, |s, _| {
        s.runtime().and_then(|rt| rt.dialogue_with()) == Some(AUGUR)
    });
    ask_until(&mut r, MG04, 50);
    assert!(voiced(&r, "maleuniquemgaugur") > 0);
}

/// The Night Mother's call in the Dawnstar sanctuary is a scene a talking
/// activator speaks in; its line's end gives the contract.
#[test]
#[ignore = "needs a GPU and SKYRIM_DATA"]
fn the_night_mother_speaks_in_her_scene() {
    let Some(mut r) = game("DawnstarSanctuary") else {
        return;
    };
    console(&mut r, "setstage dbrecurring 10");
    r.wait(30);
    console(&mut r, "player.moveto 4ff0c");
    r.until("her voice", 3600, |s, _| {
        let played = &s.audio().expect("audio").out.played;
        played.iter().any(|p| p.1.contains("nightmother"))
    });
    // Saved in the middle of her line, and loaded: she still gets there.
    r.wait(30);
    r.quicksave();
    r.wait(30);
    r.quickload();
    r.wait(30);
    r.until("the contract", 7200, |s, _| {
        let rt = s.runtime().expect("runtime");
        rt.quest(DB_RECURRING)
            .is_some_and(|q| q.stages_done.contains(&20))
    });
}
