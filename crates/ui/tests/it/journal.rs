//! The vanilla journal. Needs SKYRIM_DATA (a Skyrim SE Data dir).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ruffle_render::backend::ViewportDimensions;
use ruffle_render::backend::null::NullRenderer;
use sky_ui::journal_menu::{MAX_QUESTS, MAX_SAVE_ROWS};
use sky_ui::{
    JournalControl, JournalData, JournalEvent, JournalHelp, JournalMenu, JournalObjective,
    JournalOption, JournalPage, JournalQuest, JournalStat, JournalWidget, Menu, SaveRow,
    ScriptBudget, UiAssets, UiKey, UiMouse, Value,
};
use sky_vfs::Vfs;

fn load() -> Menu {
    let dir = PathBuf::from(std::env::var("SKYRIM_DATA").expect("SKYRIM_DATA"));
    let vfs = Vfs::builder()
        .archive(dir.join("Skyrim - Interface.bsa"))
        .loose_dir(&dir)
        .build()
        .expect("vfs");
    let null = Box::new(NullRenderer::new(ViewportDimensions {
        width: 1280,
        height: 720,
        scale_factor: 1.0,
    }));
    Menu::load(
        UiAssets::from_vfs(Arc::new(vfs)),
        sky_ui::journal_menu::PATH,
        null,
        (1280, 720),
    )
    .expect("menu")
}

const QUESTS: &str = "_root.QuestJournalFader.Menu_mc.QuestsFader.Page_mc";
const SYSTEM: &str = "_root.QuestJournalFader.Menu_mc.SystemFader.Page_mc";

fn settle(m: &mut JournalMenu) {
    for _ in 0..30 {
        m.update(Duration::from_millis(33));
    }
}

fn tap(m: &mut JournalMenu, key: UiKey) {
    m.key(key, true);
    m.key(key, false);
    settle(m);
}

fn get(m: &mut JournalMenu, path: &str) -> Value {
    m.menu_mut().get(path)
}

fn text(m: &mut JournalMenu, path: &str) -> String {
    match get(m, path) {
        Value::String(s) => s,
        other => panic!("{path}: {other:?}"),
    }
}

fn open(page: JournalPage, data: JournalData) -> JournalMenu {
    let mut m = JournalMenu::new(load());
    m.open(page, data);
    settle(&mut m);
    m
}

fn objective(quest: u64, text: &str, completed: bool) -> JournalObjective {
    JournalObjective {
        quest,
        text: text.into(),
        completed,
        ..Default::default()
    }
}

fn data() -> JournalData {
    let quest = |id: u64, name: &str, completed: bool| JournalQuest {
        id,
        name: name.into(),
        kind: 1,
        completed,
        description: format!("About {name}."),
        objectives: vec![objective(id, "First", true), objective(id, "Second", false)],
        ..Default::default()
    };
    JournalData {
        // Out of order: the movie puts the completed ones last.
        quests: vec![
            quest(0x10, "Done", true),
            quest(0x20, "Open", false),
            // A quest with no name and no objectives.
            JournalQuest {
                id: 0x30,
                ..Default::default()
            },
        ],
        misc: vec![objective(0x40, "Fetch a thing", false)],
        date: "17th of Last Seed, 4E 201".into(),
        level: 12,
        progress: 0.5,
        selected: None,
        ..Default::default()
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_quests_page_lists_the_quests_and_tracks_the_one_chosen() {
    let mut m = open(JournalPage::Quests, data());
    let entry = |i: usize, f: &str| format!("{QUESTS}.TitleList.EntriesA.{i}.{f}");
    // Running quests, miscellaneous last among them, then a divider and
    // the completed ones.
    let names: Vec<_> = (0..5)
        .map(|i| {
            (
                get(&mut m, &entry(i, "text")),
                get(&mut m, &entry(i, "divider")),
            )
        })
        .collect();
    assert_eq!(names[0].0, Value::String("OPEN".into()), "{names:?}");
    assert_eq!(
        names[2].0,
        Value::String("$MISCELLANEOUS".into()),
        "{names:?}"
    );
    assert_eq!(names[3].1, Value::Bool(true), "{names:?}");
    assert_eq!(names[4].0, Value::String("DONE".into()), "{names:?}");
    // The one selected shows its title, description and objectives.
    assert_eq!(
        text(&mut m, &format!("{QUESTS}.questTitleText.text")),
        "OPEN"
    );
    assert_eq!(
        text(&mut m, &format!("{QUESTS}.questDescriptionText.text")),
        "About Open."
    );
    let objectives = format!("{QUESTS}.ObjectiveList.EntriesA.length");
    assert_eq!(get(&mut m, &objectives), Value::Number(2.0));
    // The bottom bar.
    let bar = "_root.QuestJournalFader.Menu_mc.BottomBar_mc";
    assert_eq!(
        text(&mut m, &format!("{bar}.DateText.text")),
        "17th of Last Seed, 4E 201"
    );
    // Enter asks to track it; the answer marks it.
    tap(&mut m, UiKey::Enter);
    assert_eq!(m.take_events(), [JournalEvent::Toggle(0x20)]);
    m.set_active(0x20, true);
    settle(&mut m);
    assert_eq!(get(&mut m, &entry(0, "active")), Value::Bool(true));
    // J closes, saying which quest was looked at.
    m.key(UiKey::Letter('j'), true);
    assert!(!m.is_open());
    assert_eq!(m.take_events(), [JournalEvent::Closed(Some(0x20))]);
}

/// A quest done again is listed twice, under one id: the journal comes
/// back to its current run, and tracking is for that one alone.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_quest_done_again_opens_on_its_current_run() {
    let run = |description: &str, completed: bool| JournalQuest {
        id: 0x20,
        name: "Job".into(),
        completed,
        description: description.into(),
        objectives: vec![objective(0x20, description, completed)],
        ..Default::default()
    };
    let d = JournalData {
        quests: vec![run("Now.", false), run("Then.", true)],
        selected: Some(0x20),
        ..Default::default()
    };
    let mut m = open(JournalPage::Quests, d);
    let shown = |m: &mut JournalMenu| text(m, &format!("{QUESTS}.questDescriptionText.text"));
    assert_eq!(shown(&mut m), "Now.");
    tap(&mut m, UiKey::Enter);
    assert_eq!(m.take_events(), [JournalEvent::Toggle(0x20)]);
    m.set_active(0x20, true);
    settle(&mut m);
    let [now, then] = &m.data().quests[..] else {
        panic!("two rows");
    };
    assert!(now.active && now.objectives[0].active);
    assert!(!then.active && !then.objectives[0].active);
    // The finished run has its own texts and is not tracked.
    tap(&mut m, UiKey::Down);
    assert_eq!(shown(&mut m), "Then.");
    tap(&mut m, UiKey::Enter);
    assert_eq!(m.take_events(), []);
    m.close();
    assert_eq!(m.take_events(), [JournalEvent::Closed(Some(0x20))]);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn an_empty_journal_opens_and_tab_and_escape_close_it() {
    for key in [UiKey::Tab, UiKey::Escape] {
        let mut m = open(JournalPage::Quests, JournalData::default());
        tap(&mut m, UiKey::Enter);
        assert_eq!(m.take_events(), []);
        tap(&mut m, key);
        assert!(!m.is_open(), "{key:?}");
        assert_eq!(m.take_events(), [JournalEvent::Closed(None)]);
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_system_page_lists_200_saves_and_backs_out_of_a_load() {
    let mut m = open(JournalPage::System, data());
    // The entries with nothing behind them are off.
    let category = |i: usize, f: &str| format!("{SYSTEM}.CategoryList.EntriesA.{i}.{f}");
    let mut off = Vec::new();
    for i in 0..8 {
        if get(&mut m, &category(i, "disabled")) == Value::Bool(true) {
            off.push(text(&mut m, &category(i, "text")));
        }
    }
    assert_eq!(off, ["$INSTALLED CONTENT"]);
    // LOAD.
    tap(&mut m, UiKey::Down);
    tap(&mut m, UiKey::Down);
    tap(&mut m, UiKey::Enter);
    assert_eq!(m.take_events(), [JournalEvent::ListSaves]);
    let rows: Vec<_> = (0..200)
        .map(|n| SaveRow {
            text: format!("save {n}"),
            name: format!("hero {n}"),
            number: Some(n),
            ..Default::default()
        })
        .collect();
    m.set_saves(&rows);
    settle(&mut m);
    let list = format!("{SYSTEM}.SaveLoadListHolder.List_mc");
    assert_eq!(
        get(&mut m, &format!("{list}.EntriesA.length")),
        Value::Number(200.0)
    );
    tap(&mut m, UiKey::Down);
    // The card of the selected save.
    // The movie asks for the card a moment after the selection.
    // It fills the card once the picture is answered for.
    assert_eq!(m.take_events().last(), Some(&JournalEvent::Screenshot(1)));
    m.show_screenshot(None);
    settle(&mut m);
    let card = format!("{SYSTEM}.SaveLoadListHolder.PlayerInfoText.textField.text");
    assert_eq!(text(&mut m, &card), "hero 1");
    tap(&mut m, UiKey::Enter);
    tap(&mut m, UiKey::Enter);
    assert_eq!(m.take_events(), [JournalEvent::Load(1)]);
    // It fails: back to the list, then out, then closed.
    m.load_failed();
    settle(&mut m);
    for _ in 0..2 {
        tap(&mut m, UiKey::Escape);
    }
    assert!(!m.is_open(), "{:?}", m.take_events());
    assert_eq!(m.menu_mut().stopped(), None);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_saves_card_says_who_what_race_how_long_played_and_when() {
    let mut m = open(JournalPage::System, data());
    // LOAD.
    for _ in 0..2 {
        tap(&mut m, UiKey::Down);
    }
    tap(&mut m, UiKey::Enter);
    assert_eq!(m.take_events(), [JournalEvent::ListSaves]);
    m.set_saves(&[
        SaveRow {
            text: "Riverwood".into(),
            name: "Abcdefghijklmnopqrstuvwxy".into(),
            race: "Wood Elf".into(),
            play_time: "012.34.56".into(),
            date: "2026-12-24 20:34".into(),
            level: 7,
            ..SaveRow::default()
        },
        // A save from before these were kept.
        SaveRow {
            text: "Whiterun".into(),
            name: "Ashe".into(),
            ..SaveRow::default()
        },
        SaveRow {
            text: "save-3 (damaged)".into(),
            corrupt: true,
            ..SaveRow::default()
        },
    ]);
    settle(&mut m);
    let mut card = |m: &mut JournalMenu, row: usize| {
        assert_eq!(m.take_events().last(), Some(&JournalEvent::Screenshot(row)));
        m.show_screenshot(None);
        settle(m);
        let info = format!("{SYSTEM}.SaveLoadListHolder.PlayerInfoText");
        ["textField", "PlayTimeText", "DateText"].map(|f| text(m, &format!("{info}.{f}.text")))
    };
    let [who, played, date] = card(&mut m, 0);
    assert!(who.starts_with("Abcdefghijklmnopq..., Wood Elf, "), "{who}");
    assert!(who.ends_with(" 7"), "{who}");
    assert_eq!(
        (played.as_str(), date.as_str()),
        ("012.34.56", "2026-12-24 20:34")
    );
    tap(&mut m, UiKey::Down);
    assert_eq!(card(&mut m, 1), ["Ashe", " ", " "]);
    tap(&mut m, UiKey::Down);
    let [who, played, date] = card(&mut m, 2);
    assert!(!who.contains("undefined") && who.len() > 4, "{who}");
    assert_eq!([played, date], [" ", " "]);
    assert_eq!(m.menu_mut().stopped(), None);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn long_texts_show_whole_with_the_objectives_under_them() {
    let mut d = data();
    d.quests[1].name = "Discerning the Transmundane".into();
    d.quests[1].description = "Jarl Balgruuf thinks I may be able to help. ".repeat(6);
    let mut m = open(JournalPage::Quests, d);
    let number = |m: &mut JournalMenu, f: &str| match get(m, &format!("{QUESTS}.{f}")) {
        Value::Number(n) => n,
        v => panic!("{f}: {v:?}"),
    };
    let text = number(&mut m, "questDescriptionText.textHeight");
    assert!(text > 60.0, "several lines: {text}");
    assert!(number(&mut m, "questDescriptionText._height") >= text);
    let bottom = number(&mut m, "questDescriptionText._y") + text;
    let header = number(&mut m, "objectivesHeader._y");
    assert!(header >= bottom, "{header} over {bottom}");
    assert!(number(&mut m, "ObjectiveList._y") > header);
    // The title and the list's names fit their fields.
    let fits = |m: &mut JournalMenu, f: &str| {
        number(m, &format!("{f}.textWidth")) <= number(m, &format!("{f}._width"))
    };
    assert!(fits(&mut m, "questTitleText"));
    let mut long = 0;
    for i in 0..32 {
        let f = format!("TitleList.Entry{i}.textField");
        let name = get(&mut m, &format!("{QUESTS}.{f}.text"));
        if name == Value::String("DISCERNING THE TRANSMUNDANE".into()) {
            assert!(fits(&mut m, &f), "Entry{i}");
            long += 1;
        }
    }
    assert!(long > 0);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn miscellaneous_is_marked_only_when_an_objective_is_tracked() {
    for tracked in [false, true] {
        let mut d = data();
        d.misc[0].active = tracked;
        let mut m = open(JournalPage::Quests, d);
        let mark = format!("{QUESTS}.TitleList.EntriesA.2.active");
        assert_eq!(get(&mut m, &mark), Value::Bool(tracked));
    }
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn quit_is_on_screen_and_lit_and_x_deletes_a_save() {
    let mut m = open(JournalPage::System, data());
    let list = format!("{SYSTEM}.CategoryList");
    let quit = |m: &mut JournalMenu| {
        (0..32).find_map(|i| {
            let clip = format!("{list}.Entry{i}");
            let shown = get(m, &format!("{clip}._visible")) == Value::Bool(true);
            let name = get(m, &format!("{clip}.textField.text"));
            (shown && name == Value::String("QUIT".into()))
                .then(|| get(m, &format!("{clip}.textField.textColor")))
        })
    };
    let lit = quit(&mut m).expect("QUIT shown as the page opens");
    assert_ne!(lit, Value::Number(f64::from(0x0060_6060)));
    for _ in 0..2 {
        tap(&mut m, UiKey::Down);
        assert_eq!(quit(&mut m), Some(lit.clone()));
    }
    // LOAD, then X and yes on the second row.
    tap(&mut m, UiKey::Enter);
    assert_eq!(m.take_events(), [JournalEvent::ListSaves]);
    let rows: Vec<_> = (0..3)
        .map(|n| SaveRow {
            text: format!("save {n}"),
            ..Default::default()
        })
        .collect();
    m.set_saves(&rows);
    settle(&mut m);
    tap(&mut m, UiKey::Down);
    tap(&mut m, UiKey::Letter('x'));
    tap(&mut m, UiKey::Enter);
    // The pictures of the rows passed are asked for on the way.
    let mut events = m.take_events();
    events.retain(|e| !matches!(e, JournalEvent::Screenshot(_)));
    assert_eq!(events, [JournalEvent::Delete(1)]);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_long_name_leaves_the_others_at_their_size() {
    let mut d = data();
    d.quests[2].name = "Discerning the Transmundane".into();
    let mut m = open(JournalPage::Quests, d);
    // The title's height and the selected row's, with the name they show.
    let selected = |m: &mut JournalMenu| {
        let title = text(m, &format!("{QUESTS}.questTitleText.text"));
        let height = get(m, &format!("{QUESTS}.questTitleText.textHeight"));
        let row = (0..32)
            .find_map(|i| {
                // A clip out of use keeps the text it had.
                let clip = format!("{QUESTS}.TitleList.Entry{i}");
                let shown = get(m, &format!("{clip}._visible")) == Value::Bool(true)
                    && get(m, &format!("{clip}.textField.text")) == Value::String(title.clone());
                shown.then(|| get(m, &format!("{clip}.textField.textHeight")))
            })
            .expect("the selected row");
        (title, height, row)
    };
    let first = selected(&mut m);
    tap(&mut m, UiKey::Down);
    let long = selected(&mut m);
    assert_eq!(long.0, "DISCERNING THE TRANSMUNDANE");
    assert_ne!(long.1, first.1, "the long name is shrunk");
    tap(&mut m, UiKey::Up);
    assert_eq!(selected(&mut m), first);
}

/// The longest lists the journal takes run within the budget of the base
/// game's scripts, with room to spare.
#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_longest_lists_stay_well_under_the_script_budget() {
    let quests = (1..=MAX_QUESTS as u64)
        .map(|id| JournalQuest {
            id,
            name: format!("Quest {id}"),
            description: "Something to do.".into(),
            objectives: vec![objective(id, "Do it", false)],
            ..Default::default()
        })
        .collect();
    let line = |i: usize| JournalStat {
        name: "Murders",
        value: Some(i32::MAX),
        category: (i % 6) as u8,
    };
    let data = JournalData {
        quests,
        stats: (0..104).map(line).collect(),
        ..Default::default()
    };
    let mut st = open(JournalPage::Stats, data.clone());
    settle(&mut st);
    assert_eq!(st.menu().stopped(), None);
    let stats_peak = st.menu().script_peaks();
    let mut m = open(JournalPage::Quests, data.clone());
    let quests_peak = m.menu().script_peaks();
    assert_eq!(m.menu().stopped(), None);
    let mut s = open(JournalPage::System, data);
    tap(&mut s, UiKey::Down);
    tap(&mut s, UiKey::Down);
    tap(&mut s, UiKey::Enter);
    let rows: Vec<_> = (0..MAX_SAVE_ROWS)
        .map(|n| SaveRow {
            text: format!("save {n}"),
            ..Default::default()
        })
        .collect();
    s.set_saves(&rows);
    settle(&mut s);
    tap(&mut m, UiKey::Down);
    assert_eq!(s.menu().stopped(), None);
    for peaks in [stats_peak, quests_peak, s.menu().script_peaks()] {
        eprintln!("journal, the longest lists: {peaks:?}");
        assert!(peaks.actions * 3 < ScriptBudget::GAME.actions, "{peaks:?}");
        assert!(peaks.heap * 4 < ScriptBudget::GAME.heap as i64, "{peaks:?}");
    }
}

/// A plain PNG of the size a save's picture has.
fn picture() -> Vec<u8> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, 320, 192);
    e.set_color(png::ColorType::Rgb);
    let mut w = e.write_header().expect("header");
    w.write_image_data(&[90; 320 * 192 * 3]).expect("data");
    w.finish().expect("png");
    out
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_card_of_a_save_shows_its_picture() {
    let mut m = open(JournalPage::System, data());
    tap(&mut m, UiKey::Down);
    tap(&mut m, UiKey::Down);
    tap(&mut m, UiKey::Enter);
    let rows: Vec<_> = (0..3)
        .map(|n| SaveRow {
            text: format!("save {n}"),
            ..Default::default()
        })
        .collect();
    m.take_events();
    m.set_saves(&rows);
    let holder = format!("{SYSTEM}.SaveLoadListHolder.ScreenshotHolder");
    let loaded = format!("{holder}.ScreenshotRect._width");
    // With a picture, without one, and with one again.
    let steps = [
        (None, 0, Some(picture())),
        (Some(UiKey::Down), 1, None),
        (Some(UiKey::Down), 2, Some(picture())),
        (Some(UiKey::Up), 1, Some(picture())),
    ];
    for (key, row, shot) in steps {
        if let Some(key) = key {
            tap(&mut m, key);
        }
        settle(&mut m);
        let events = m.take_events();
        assert_eq!(
            events.last(),
            Some(&JournalEvent::Screenshot(row)),
            "{events:?}"
        );
        let there = shot.is_some();
        m.show_screenshot(shot);
        settle(&mut m);
        let width = get(&mut m, &loaded);
        eprintln!("row {row}: {width:?}");
        assert_eq!(
            matches!(width, Value::Number(w) if w > 1.0),
            there,
            "{width:?}"
        );
    }
    for side in ["_width", "_height"] {
        eprintln!(
            "card {side}: {:?}",
            get(&mut m, &format!("{holder}.sizer.{side}"))
        );
        eprintln!(
            "picture {side}: {:?}",
            get(&mut m, &format!("{holder}.{side}"))
        );
    }
    assert_eq!(m.menu_mut().stopped(), None);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_stats_page_lists_the_lines_by_category() {
    let line = |name, value, category| JournalStat {
        name,
        value,
        category,
    };
    let data = JournalData {
        stats: vec![
            line("Locations Discovered", Some(3), 0),
            line("Days Passed", Some(12), 0),
            line("Quests Completed", Some(2), 1),
            line("Favorite Weapon", None, 2),
            line("Murders", Some(1), 5),
        ],
        ..data()
    };
    let mut m = open(JournalPage::Stats, data);
    const STATS: &str = "_root.QuestJournalFader.Menu_mc.StatsFader.Page_mc";
    let list = format!("{STATS}._StatsList");
    let shown =
        |m: &mut JournalMenu, i: usize, f: &str| text(m, &format!("{list}.Entry{i}.{f}.text"));
    let count = |m: &mut JournalMenu| get(m, &format!("{list}.EntriesA.length"));
    assert_eq!(count(&mut m), Value::Number(2.0));
    assert_eq!(shown(&mut m, 0, "textField"), "Locations Discovered");
    assert_eq!(shown(&mut m, 0, "valueText"), "3");
    // All six categories show, the last (crime) too.
    let categories: Vec<_> = (0..24)
        .filter_map(|i| {
            match get(
                &mut m,
                &format!("{STATS}.CategoryList.Entry{i}.textField.text"),
            ) {
                Value::String(s) if !s.trim().is_empty() => Some(s),
                _ => None,
            }
        })
        .collect();
    assert!(categories.contains(&"CRIME".to_string()), "{categories:?}");
    // Down to the next category.
    tap(&mut m, UiKey::Down);
    assert_eq!(count(&mut m), Value::Number(1.0));
    assert_eq!(shown(&mut m, 0, "textField"), "Quests Completed");
    assert_eq!(shown(&mut m, 0, "valueText"), "2");
    tap(&mut m, UiKey::Down);
    assert_eq!(shown(&mut m, 0, "textField"), "Favorite Weapon");
    // Tab closes from here.
    tap(&mut m, UiKey::Tab);
    assert!(!m.is_open());
}

fn option(category: u8, id: u16, text: &str, widget: JournalWidget, value: f32) -> JournalOption {
    JournalOption {
        category,
        id,
        text: text.into(),
        widget,
        value,
        default: value,
    }
}

fn settings() -> JournalData {
    let steps = JournalWidget::Stepper(&["$Easy", "$Normal", "$Hard"]);
    let mut options = vec![
        option(0, 1, "$Invert Y", JournalWidget::Checkbox, 0.0),
        option(0, 7, "$Difficulty", steps, 1.0),
        option(1, 3, "$HUD Opacity", JournalWidget::Slider, 1.0),
    ];
    options[1].default = 0.0;
    JournalData { options, ..data() }
}

/// Presses the settings entry, then the category `down` places below
/// gameplay.
fn open_category(m: &mut JournalMenu, down: usize) {
    for _ in 0..4 {
        tap(m, UiKey::Down);
    }
    tap(m, UiKey::Enter);
    for _ in 0..down {
        tap(m, UiKey::Down);
    }
    tap(m, UiKey::Enter);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_settings_lists_show_the_rows_and_answer_changes() {
    let list = format!("{SYSTEM}.OptionsListsPanel.OptionsLists.List_mc");
    let mut m = open(JournalPage::System, settings());
    open_category(&mut m, 0);
    let row = |i: usize, f: &str| format!("{list}.EntriesA.{i}.{f}");
    assert_eq!(
        get(&mut m, &format!("{list}.EntriesA.length")),
        Value::Number(2.0)
    );
    assert_eq!(text(&mut m, &row(1, "text")), "$Difficulty");
    assert_eq!(get(&mut m, &row(1, "value")), Value::Number(1.0));
    assert_eq!(m.take_events(), []);
    // Enter ticks the checkbox; Down and Right step the difficulty.
    tap(&mut m, UiKey::Enter);
    assert_eq!(m.take_events(), [JournalEvent::Option(1, 1.0)]);
    tap(&mut m, UiKey::Down);
    tap(&mut m, UiKey::Right);
    assert_eq!(m.take_events(), [JournalEvent::Option(7, 2.0)]);
    // Back out to the entries: kept a moment later, and the rows come
    // back as changed.
    tap(&mut m, UiKey::Tab);
    assert_eq!(m.take_events(), []);
    tap(&mut m, UiKey::Escape);
    for _ in 0..3 {
        settle(&mut m);
    }
    assert_eq!(m.take_events(), [JournalEvent::SaveSettings]);
    tap(&mut m, UiKey::Enter);
    tap(&mut m, UiKey::Enter);
    assert_eq!(get(&mut m, &row(0, "value")), Value::Number(1.0));
    assert_eq!(get(&mut m, &row(1, "value")), Value::Number(2.0));
    // Escape twice more and the journal is still up, then closes.
    for _ in 0..3 {
        tap(&mut m, UiKey::Escape);
    }
    assert!(!m.is_open());
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_held_arrow_stops_at_the_end_of_a_slider() {
    let mut m = open(JournalPage::System, settings());
    open_category(&mut m, 1);
    for _ in 0..30 {
        m.key(UiKey::Left, true);
        settle(&mut m);
    }
    m.key(UiKey::Left, false);
    let events = m.take_events();
    assert_eq!(
        events.last(),
        Some(&JournalEvent::Option(3, 0.0)),
        "{events:?}"
    );
    assert!(
        events
            .iter()
            .all(|e| matches!(e, JournalEvent::Option(3, v) if (0.0..=1.0).contains(v))),
        "{events:?}"
    );
}

/// Presses the system page's entry `text`.
fn press_entry(m: &mut JournalMenu, entry: &str) {
    for _ in 0..16 {
        let at = format!("{SYSTEM}.CategoryList.selectedEntry.text");
        if text(m, &at) == entry {
            tap(m, UiKey::Enter);
            return;
        }
        tap(m, UiKey::Down);
    }
    panic!("no entry {entry}");
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_help_page_lists_the_topics_and_shows_a_topics_text() {
    let topic = |title: &str, text: &str| JournalHelp {
        title: title.into(),
        text: text.into(),
    };
    let help = vec![
        topic("Alchemy", "Mix things."),
        topic("Barter", "Press E to buy.\nAnd E to sell."),
    ];
    let mut m = open(JournalPage::System, JournalData { help, ..data() });
    let list = format!("{SYSTEM}.HelpList");
    let page = format!("{SYSTEM}.HelpTextPanel.HelpTextHolder");
    let shown = |m: &mut JournalMenu, f: &str| text(m, &format!("{page}.{f}.text"));
    for (down, title, body) in [
        (0, "Alchemy", "Mix things."),
        (1, "Barter", "Press E to buy.\nAnd E to sell."),
    ] {
        press_entry(&mut m, "$HELP");
        assert_eq!(
            get(&mut m, &format!("{list}.EntriesA.length")),
            Value::Number(2.0)
        );
        assert_eq!(
            text(&mut m, &format!("{list}.Entry0.textField.text")),
            "Alchemy"
        );
        // The list opens where it was left.
        if down > 0 {
            tap(&mut m, UiKey::Down);
        }
        tap(&mut m, UiKey::Enter);
        assert_eq!(shown(&mut m, "TitleText"), title);
        assert_eq!(shown(&mut m, "HelpText").trim_end(), body);
        // Back to the list, then to the entries.
        tap(&mut m, UiKey::Tab);
        assert!(m.is_open());
        tap(&mut m, UiKey::Escape);
        assert!(m.is_open());
        assert_eq!(m.take_events(), []);
    }
    tap(&mut m, UiKey::Tab);
    assert!(!m.is_open());
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_controls_page_shows_each_events_button() {
    let row = |event: &str, button: &str, code| JournalControl {
        event: event.into(),
        button: button.into(),
        code,
    };
    let controls = vec![
        row("Forward", "W", 0x11),
        row("Activate", "E", 0x12),
        row("Jump", "", 0x70),
    ];
    let mut m = open(JournalPage::System, JournalData { controls, ..data() });
    let list = format!("{SYSTEM}.MappingList");
    for _ in 0..2 {
        press_entry(&mut m, "$CONTROLS");
        assert_eq!(
            get(&mut m, &format!("{list}.EntriesA.length")),
            Value::Number(3.0)
        );
        for (i, name, art) in [
            (0, "Forward", "W"),
            (1, "Activate", "E"),
            (2, "Jump", "UnknownKey"),
        ] {
            let entry = format!("{list}.Entry{i}");
            assert_eq!(text(&mut m, &format!("{entry}.textField.text")), name);
            assert!(
                m.menu_mut()
                    .clip_center(&format!("{entry}.ButtonArt"))
                    .is_some(),
                "{art}"
            );
        }
        // A press asks for a new key, which is not built: the keys go on
        // working, and T and Enter refill the list.
        tap(&mut m, UiKey::Enter);
        settle(&mut m);
        let selected = |m: &mut JournalMenu| get(m, &format!("{list}.selectedIndex"));
        let before = selected(&mut m);
        tap(&mut m, UiKey::Down);
        assert_ne!(selected(&mut m), before);
        tap(&mut m, UiKey::Letter('t'));
        tap(&mut m, UiKey::Enter);
        assert_eq!(
            get(&mut m, &format!("{list}.EntriesA.length")),
            Value::Number(3.0)
        );
        // Back to the entries.
        tap(&mut m, UiKey::Escape);
        // "Saving..." stands a second.
        for _ in 0..3 {
            settle(&mut m);
        }
        assert!(m.is_open());
        let state = get(&mut m, &format!("{SYSTEM}.iCurrentState"));
        assert_eq!(state, Value::Number(0.0));
    }
    tap(&mut m, UiKey::Tab);
    assert!(!m.is_open());
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn a_tab_the_controls_page_is_deaf_to_leaves_the_keys_working() {
    let row = |event: &str| JournalControl {
        event: event.into(),
        button: "W".into(),
        code: 0x11,
    };
    let controls = vec![row("Forward"), row("Back")];
    let mut m = open(JournalPage::System, JournalData { controls, ..data() });
    press_entry(&mut m, "$CONTROLS");
    let at = |f: &str| format!("{SYSTEM}.{f}");
    // Into the moment the movie waits for the new key.
    m.key(UiKey::Enter, true);
    m.key(UiKey::Enter, false);
    for _ in 0..9 {
        m.update(Duration::from_millis(33));
    }
    assert_eq!(get(&mut m, &at("bRemapMode")), Value::Bool(true));
    tap(&mut m, UiKey::Escape);
    tap(&mut m, UiKey::Down);
    assert_eq!(
        get(&mut m, &at("MappingList.selectedIndex")),
        Value::Number(1.0)
    );
    // Back to the entries, then out.
    tap(&mut m, UiKey::Escape);
    for _ in 0..3 {
        settle(&mut m);
    }
    assert!(m.is_open());
    assert_eq!(get(&mut m, &at("iCurrentState")), Value::Number(0.0));
    tap(&mut m, UiKey::Escape);
    assert!(!m.is_open());
}

/// A click let go at once: the arrows repeat while the button is held.
fn quick_click(m: &mut JournalMenu, clip: &str) {
    let (x, y) = m
        .menu_mut()
        .clip_center(clip)
        .unwrap_or_else(|| panic!("{clip} has no bounds"));
    m.mouse(UiMouse::Move { x, y });
    settle(m);
    m.mouse(UiMouse::Down { x, y });
    m.update(Duration::from_millis(33));
    m.mouse(UiMouse::Up { x, y });
    settle(m);
}

#[test]
#[ignore = "needs SKYRIM_DATA"]
fn the_settings_rows_take_the_mouse_and_t_resets_them() {
    let list = format!("{SYSTEM}.OptionsListsPanel.OptionsLists.List_mc");
    let at = |m: &mut JournalMenu, clip: &str| {
        m.menu_mut()
            .clip_center(&format!("{list}.{clip}"))
            .unwrap_or_else(|| panic!("{clip} has no bounds"))
    };
    let send = |m: &mut JournalMenu, events: &[UiMouse]| {
        for &event in events {
            m.mouse(event);
            settle(m);
        }
    };
    let click = |m: &mut JournalMenu, clip: &str| {
        let (x, y) = at(m, clip);
        send(
            m,
            &[
                UiMouse::Move { x, y },
                UiMouse::Down { x, y },
                UiMouse::Up { x, y },
            ],
        );
    };
    let mut m = open(JournalPage::System, settings());
    open_category(&mut m, 0);
    click(&mut m, "Entry0.CheckBox_mc");
    assert_eq!(m.take_events(), [JournalEvent::Option(1, 1.0)]);
    // The value's text steps forward.
    click(&mut m, "Entry1.OptionStepper_mc");
    assert_eq!(m.take_events(), [JournalEvent::Option(7, 2.0)]);
    // The stepper's arrows step it, back first.
    let arrow = |m: &mut JournalMenu, name: &str| {
        quick_click(m, &format!("{list}.Entry1.OptionStepper_mc.{name}"));
        m.take_events()
    };
    assert_eq!(arrow(&mut m, "prevBtn"), [JournalEvent::Option(7, 1.0)]);
    assert_eq!(arrow(&mut m, "nextBtn"), [JournalEvent::Option(7, 2.0)]);
    // T asks, Enter answers: every row goes back to its default.
    tap(&mut m, UiKey::Letter('t'));
    assert_eq!(m.take_events(), []);
    tap(&mut m, UiKey::Enter);
    assert_eq!(
        m.take_events(),
        [JournalEvent::Option(7, 0.0), JournalEvent::Option(1, 0.0)]
    );
    // The slider's thumb drags, here to the left.
    let mut m = open(JournalPage::System, settings());
    open_category(&mut m, 1);
    let (x, y) = at(&mut m, "Entry0.ScrollBar_mc.thumb");
    let left = x - 80.0;
    send(
        &mut m,
        &[
            UiMouse::Move { x, y },
            UiMouse::Down { x, y },
            UiMouse::Move { x: left + 40.0, y },
            UiMouse::Move { x: left, y },
            UiMouse::Up { x: left, y },
        ],
    );
    let last = m.take_events().pop();
    let Some(JournalEvent::Option(3, dragged)) = last else {
        panic!("{last:?}");
    };
    assert!(dragged < 0.9, "{dragged}");
    // Its arrows step it too.
    quick_click(&mut m, &format!("{list}.Entry0.ScrollBar_mc.upArrow"));
    let up = m.take_events().pop();
    assert!(
        matches!(up, Some(JournalEvent::Option(3, v)) if v < dragged),
        "{up:?} after {dragged}"
    );
    quick_click(&mut m, &format!("{list}.Entry0.ScrollBar_mc.downArrow"));
    let down = m.take_events().pop();
    assert!(
        matches!(down, Some(JournalEvent::Option(3, v)) if (v - dragged).abs() < 1e-3),
        "{down:?} after {dragged}"
    );
}
