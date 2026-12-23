//! The vanilla journal. Needs SKYRIM_DATA (a Skyrim SE Data dir).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ruffle_render::backend::ViewportDimensions;
use ruffle_render::backend::null::NullRenderer;
use sky_ui::journal_menu::{MAX_QUESTS, MAX_SAVE_ROWS};
use sky_ui::{
    JournalData, JournalEvent, JournalMenu, JournalObjective, JournalPage, JournalQuest,
    JournalStat, Menu, SaveRow, ScriptBudget, UiAssets, UiKey, Value,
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
    assert_eq!(
        off,
        ["$INSTALLED CONTENT", "$SETTINGS", "$CONTROLS", "$HELP"]
    );
    // LOAD.
    tap(&mut m, UiKey::Down);
    tap(&mut m, UiKey::Down);
    tap(&mut m, UiKey::Enter);
    assert_eq!(m.take_events(), [JournalEvent::ListSaves]);
    let rows: Vec<_> = (0..200)
        .map(|n| SaveRow {
            text: format!("save {n}"),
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
    let card = format!("{SYSTEM}.SaveLoadListHolder.PlayerInfoText.textField.text");
    assert_eq!(text(&mut m, &card), "save 1");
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
    assert_eq!(m.take_events(), [JournalEvent::Delete(1)]);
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
    let data = JournalData {
        quests,
        ..Default::default()
    };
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
    for peaks in [quests_peak, s.menu().script_peaks()] {
        eprintln!("journal, the longest lists: {peaks:?}");
        assert!(peaks.actions * 3 < ScriptBudget::GAME.actions, "{peaks:?}");
        assert!(peaks.heap * 4 < ScriptBudget::GAME.heap as i64, "{peaks:?}");
    }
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
