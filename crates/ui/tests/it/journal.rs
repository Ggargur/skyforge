//! The vanilla journal. Needs SKYRIM_DATA (a Skyrim SE Data dir).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use ruffle_render::backend::ViewportDimensions;
use ruffle_render::backend::null::NullRenderer;
use sky_ui::{
    JournalData, JournalEvent, JournalMenu, JournalObjective, JournalPage, JournalQuest, Menu,
    SaveRow, UiAssets, UiKey, Value,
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
