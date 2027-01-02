//! Character creation on the game's `racesex_menu.swf`, through the UI
//! layer. Needs SKYRIM_DATA (a Skyrim SE Data dir).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sky_ui::{
    Choice, Control, HudState, RaceEntry, RaceSexEvent, RaceSexInfo, UiAssets, UiKey, UiLayer,
    UiOptions, Value,
};
use sky_vfs::Vfs;

const PANELS: &str = "_root.RaceSexMenuBaseInstance.RaceSexPanelsInstance";

fn layer() -> UiLayer {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = Vfs::builder()
        .archive(dir.join("Skyrim - Interface.bsa"))
        .build()
        .expect("vfs");
    UiLayer::new(
        UiAssets::from_vfs(Arc::new(vfs)),
        None,
        (1280, 720),
        UiOptions::default(),
    )
}

fn settle(ui: &mut UiLayer) {
    for _ in 0..60 {
        ui.update(Duration::from_millis(33), &HudState::default());
    }
}

fn press(ui: &mut UiLayer, key: UiKey) -> Vec<RaceSexEvent> {
    ui.key(key, true);
    ui.key(key, false);
    settle(ui);
    let mut events = ui.take_race_sex_events();
    events.retain(|e| !matches!(e, RaceSexEvent::Sound(_)));
    events
}

fn read(ui: &mut UiLayer, path: &str) -> Value {
    let m = ui.race_sex().expect("menu").menu_mut();
    m.get(&format!("{PANELS}.{path}"))
}

fn info() -> RaceSexInfo {
    let race = |n: &str| RaceEntry {
        name: n.into(),
        description: format!("About the {n}."),
    };
    RaceSexInfo {
        choices: vec![Choice {
            control: Control::Hair,
            at: 0,
            count: 3,
        }],
        weight: 50,
        face_texts: (0..21).map(|n| format!("Face {n}")).collect(),
        races: vec![race("Argonian"), race("Breton"), race("Nord")],
        race: 2,
        female: false,
        name: String::new(),
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_race_the_other_sex_and_a_name_are_chosen() {
    let mut ui = layer();
    ui.race_sex().expect("the movie").open(info());
    settle(&mut ui);
    assert!(ui.pauses_game() && ui.wants_input());
    // The worn race is the one selected, with its description.
    assert_eq!(read(&mut ui, "_SubList1.selectedIndex"), Value::Number(2.0));
    assert_eq!(
        read(&mut ui, "RaceDescriptionInstance.RaceTextInstance.text"),
        Value::String("About the Nord.".into())
    );
    assert_eq!(press(&mut ui, UiKey::Up), [RaceSexEvent::Race(1)]);
    // The body tab, by the arrow beside the tabs as on a PC: the camera
    // leaves the face, and the sex slider goes to female.
    let m = ui.race_sex().expect("menu").menu_mut();
    assert!(m.click("_root.RaceSexMenuBaseInstance.RightClickInstance"));
    settle(&mut ui);
    let mut events = ui.take_race_sex_events();
    events.retain(|e| !matches!(e, RaceSexEvent::Sound(_)));
    assert_eq!(events, [RaceSexEvent::Zoom(false)]);
    assert_eq!(press(&mut ui, UiKey::Right), [RaceSexEvent::Female(true)]);
    assert!(!ui.wants_text());
    assert_eq!(press(&mut ui, UiKey::Letter('r')), []);
    assert!(ui.wants_text(), "the name is asked");
    // Escape gives the name up and the menu stays.
    settle(&mut ui);
    assert_eq!(press(&mut ui, UiKey::Escape), []);
    assert!(ui.race_sex_open() && !ui.wants_text());
    assert_eq!(press(&mut ui, UiKey::Letter('r')), []);
    assert!(ui.wants_text());
    settle(&mut ui);
    for c in "Ashe".chars() {
        ui.text_input(c);
    }
    assert_eq!(
        press(&mut ui, UiKey::Enter),
        [RaceSexEvent::Done("Ashe".into())]
    );
    assert!(!ui.race_sex_open() && !ui.pauses_game());
}

/// The arrows still choose after the name was given up, on either tab and
/// whatever was typed, and after a Tab that had nothing to give up.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_arrows_choose_on_after_the_name_is_given_up() {
    let mut ui = layer();
    ui.race_sex().expect("the movie").open(info());
    settle(&mut ui);
    assert_eq!(press(&mut ui, UiKey::Tab), []);
    assert_eq!(press(&mut ui, UiKey::Up), [RaceSexEvent::Race(1)]);
    for (typed, key, race) in [("", UiKey::Down, 2), ("Ashe", UiKey::Up, 1)] {
        press(&mut ui, UiKey::Letter('r'));
        for c in typed.chars() {
            ui.text_input(c);
        }
        assert_eq!(press(&mut ui, UiKey::Escape), []);
        assert_eq!(press(&mut ui, key), [RaceSexEvent::Race(race)], "{typed}");
    }
    let m = ui.race_sex().expect("menu").menu_mut();
    assert!(m.click("_root.RaceSexMenuBaseInstance.RightClickInstance"));
    settle(&mut ui);
    press(&mut ui, UiKey::Letter('r'));
    press(&mut ui, UiKey::Escape);
    assert_eq!(press(&mut ui, UiKey::Right), [RaceSexEvent::Female(true)]);
    assert!(ui.race_sex_open() && !ui.wants_text());
}

/// The movie reports a race once the choice has rested: Done before that
/// still takes it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_race_chosen_just_before_done_is_not_lost() {
    let mut ui = layer();
    ui.race_sex().expect("the movie").open(info());
    settle(&mut ui);
    for key in [UiKey::Up, UiKey::Letter('r')] {
        ui.key(key, true);
        ui.key(key, false);
    }
    assert!(ui.wants_text());
    for c in "Ashe".chars() {
        ui.text_input(c);
    }
    ui.key(UiKey::Enter, true);
    ui.key(UiKey::Enter, false);
    assert!(!ui.race_sex_open());
    let mut events = ui.take_race_sex_events();
    events.retain(|e| !matches!(e, RaceSexEvent::Sound(_)));
    assert_eq!(
        events,
        [RaceSexEvent::Race(1), RaceSexEvent::Done("Ashe".into())]
    );
}

fn right_tab(ui: &mut UiLayer) {
    let m = ui.race_sex().expect("menu").menu_mut();
    assert!(m.click("_root.RaceSexMenuBaseInstance.RightClickInstance"));
    settle(ui);
    ui.take_race_sex_events();
}

/// The weight on the body tab, the list sliders on the head tab, and new
/// lists for another race.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_weight_and_the_head_sliders_report() {
    let mut ui = layer();
    ui.race_sex().expect("the movie").open(info());
    settle(&mut ui);
    right_tab(&mut ui);
    assert_eq!(press(&mut ui, UiKey::Down), []);
    assert_eq!(press(&mut ui, UiKey::Right), [RaceSexEvent::Weight(55)]);
    right_tab(&mut ui);
    let hair = |at| [RaceSexEvent::Choice(Control::Hair, at)];
    assert_eq!(press(&mut ui, UiKey::Right), hair(1));
    assert_eq!(press(&mut ui, UiKey::Right), hair(2));
    assert_eq!(press(&mut ui, UiKey::Right), []);
    let menu = ui.race_sex().expect("menu");
    menu.set_choices(
        0,
        vec![Choice {
            control: Control::Eyes,
            at: 1,
            count: 2,
        }],
    );
    settle(&mut ui);
    assert_eq!(
        press(&mut ui, UiKey::Left),
        [RaceSexEvent::Choice(Control::Eyes, 0)]
    );
}

/// The skin tone is on the body tab, the other tint sliders on the head tab;
/// a paint's colours arrive under it and the row stays.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_tint_sliders_report() {
    let tint = |n, count| Choice {
        control: Control::Tint(n),
        at: 0,
        count,
    };
    let chosen = |n, at| [RaceSexEvent::Choice(Control::Tint(n), at)];
    let mut ui = layer();
    let mut with = info();
    with.choices = vec![tint(0, 3), tint(1, 4)];
    ui.race_sex().expect("the movie").open(with);
    settle(&mut ui);
    right_tab(&mut ui);
    press(&mut ui, UiKey::Down);
    press(&mut ui, UiKey::Down);
    assert_eq!(press(&mut ui, UiKey::Right), chosen(0, 1));
    right_tab(&mut ui);
    assert_eq!(press(&mut ui, UiKey::Right), chosen(1, 1));
    let menu = ui.race_sex().expect("menu");
    let paint = Choice {
        at: 1,
        ..tint(1, 4)
    };
    menu.set_choices(0, vec![tint(0, 3), paint, tint(2, 2)]);
    settle(&mut ui);
    assert_eq!(press(&mut ui, UiKey::Right), chosen(1, 2));
    press(&mut ui, UiKey::Down);
    assert_eq!(press(&mut ui, UiKey::Right), chosen(2, 1));
}

/// A face morph goes by its step and a face type by its place, each with
/// the game's text.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_face_sliders_report() {
    let face = |n, at, count| Choice {
        control: Control::Face(n),
        at,
        count,
    };
    let chosen = |n, at| [RaceSexEvent::Choice(Control::Face(n), at)];
    let mut ui = layer();
    let mut with = info();
    with.choices = vec![face(0, 10, 21), face(18, 0, 3)];
    ui.race_sex().expect("the movie").open(with);
    settle(&mut ui);
    right_tab(&mut ui);
    right_tab(&mut ui);
    let text = "_SubList2.entryList.2.text";
    assert_eq!(read(&mut ui, text), Value::String("Face 0".into()));
    assert_eq!(press(&mut ui, UiKey::Left), chosen(0, 9));
    press(&mut ui, UiKey::Down);
    assert_eq!(press(&mut ui, UiKey::Right), chosen(18, 1));
    // A type left that the race does not list: a place less, the row stays.
    let menu = ui.race_sex().expect("menu");
    menu.set_choices(0, vec![face(0, 9, 21), face(18, 1, 2)]);
    settle(&mut ui);
    assert_eq!(press(&mut ui, UiKey::Right), []);
    assert_eq!(press(&mut ui, UiKey::Left), chosen(18, 0));
    // No other type to take: the selected row itself goes.
    let menu = ui.race_sex().expect("menu");
    menu.set_choices(0, vec![face(0, 9, 21)]);
    settle(&mut ui);
    press(&mut ui, UiKey::Up);
    press(&mut ui, UiKey::Down);
    assert_eq!(press(&mut ui, UiKey::Right), chosen(0, 10));
}

/// The movie's timer for a race not rested yet goes on after Done: the menu
/// opened again with another race does not take it.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_race_left_resting_is_not_reported_to_the_next_menu() {
    let mut ui = layer();
    ui.race_sex().expect("the movie").open(info());
    settle(&mut ui);
    for key in [UiKey::Up, UiKey::Letter('r')] {
        ui.key(key, true);
        ui.key(key, false);
    }
    ui.text_input('A');
    ui.key(UiKey::Enter, true);
    ui.key(UiKey::Enter, false);
    ui.take_race_sex_events();
    ui.race_sex().expect("menu").open(info());
    settle(&mut ui);
    let mut events = ui.take_race_sex_events();
    events.retain(|e| !matches!(e, RaceSexEvent::Sound(_)));
    assert_eq!(events, []);
}

/// The preset is a slider of the body tab, after the sex and weight, and the
/// sliders sent again after it stand at its weight.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_preset_slider_reports() {
    let preset = |at| Choice {
        control: Control::Preset,
        at,
        count: 3,
    };
    let chosen = |at| [RaceSexEvent::Choice(Control::Preset, at)];
    let mut ui = layer();
    let mut with = info();
    with.choices = vec![preset(0)];
    ui.race_sex().expect("the movie").open(with);
    settle(&mut ui);
    right_tab(&mut ui);
    press(&mut ui, UiKey::Down);
    press(&mut ui, UiKey::Down);
    assert_eq!(press(&mut ui, UiKey::Right), chosen(1));
    let menu = ui.race_sex().expect("menu");
    menu.set_choices(20, vec![preset(1)]);
    settle(&mut ui);
    assert_eq!(press(&mut ui, UiKey::Right), chosen(2));
    press(&mut ui, UiKey::Up);
    assert_eq!(press(&mut ui, UiKey::Right), [RaceSexEvent::Weight(25)]);
}
