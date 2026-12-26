//! The journal (`interface/quest_journal.swf`): the quests page, the
//! general stats and the system page (save, load, quit).
//!
//! Sources: the compiled ActionScript of the game's own
//! `quest_journal.swf`, read for how the movie behaves and what it expects
//! of the engine (nothing of its code is here); SkyUI's open-source AS2 for
//! the same menu (`src/PauseMenu`: `Quest_Journal`, `QuestsPage`,
//! `SystemPage`, `SaveLoadPanel`); and what the running movie asks for.
//! The movie's root clip is `QuestJournalFader.Menu_mc`;
//! `_root.InitExtensions()` and `_root.SetPlatform(0, false)` start it and
//! the `RestoreSavedSettings(tab, disabled)` callback picks the page.
//!
//! The movie asks through `GameDelegate.call` and expects some answers at
//! once, which Ruffle's external interface cannot give: instead the game
//! calls the function the movie would have been answered through, one
//! frame later.
//!
//! - `RequestPlayerInfo`: `BottomBar_mc.SetPlayerInfo(date, level,
//!   progress)`.
//! - `RequestQuestsData`: the quests go into `TitleList.EntriesA`, then
//!   `QuestsPage.onQuestsDataComplete(savedId, savedInstance, addMisc,
//!   miscActive, showOnMap)`. An entry has `text`, `formID`, `instance`,
//!   `active`, `completed`, `type` (the `QUST`'s, which picks the art),
//!   `description` and `objectives` (`text`, `formID`, `instance`,
//!   `active`, `completed`, `failed`). The miscellaneous objectives are an
//!   entry with `formID` 0. A finished run listed beside the current one
//!   has the `instance` 1: the list opens on the last entry with the saved
//!   id and instance, which is to be the current run.
//!
//!   The movie sets the description's `verticalAutoSize` (Scaleform's: the
//!   field grows with its text) and puts the objectives under the last
//!   line's `getCharBoundaries`; the host gives the field `autoSize` and
//!   the bridge the method. Titles with `textAutoSize` "shrink" are
//!   fitted by the host ([`Menu::fit_text`]).
//! - "Show on Map" (when `showOnMap` is set): an objective with a
//!   `questTargetID` is the selected one's, or else the first's; the movie
//!   closes the journal and calls `ShowTargetOnMap(questTargetID)`. With
//!   none, it only plays its cancel sound.
//! - `ToggleQuestActiveStatus(formID, instance)`:
//!   `QuestsPage.ToggleQuestActiveCallback(active)`.
//! - `SAVE`/`LOAD(list, batch)`: the saves go into the list's `EntriesA`
//!   (`text`, `fileNum`), then the `onSaveLoadBatchComplete(update, n, n)`
//!   callback. The movie puts "new save" before them when saving.
//! - `IsOKtoLoad(i)`: the `ConfirmOKToLoad` callback. `SaveGame(i)`,
//!   `LoadGame(i)`, `DeleteSave(i)`, `QuickSave`, `QuitToDesktop`,
//!   `QuitToMainMenu`.
//! - `updateStats`, as the stats page is first shown:
//!   `StatsPage.PopulateStatsList(name, value, category, unused, …)`. The
//!   movie has the six categories itself and shows `$name`'s translation
//!   and the value's text.
//! - Settings: as a category is pressed the movie builds its own rows and
//!   calls `RequestGameplayOptions`, `RequestDisplayOptions` or
//!   `RequestAudioOptions`, then drops every row with no `ID`; the answer
//!   comes too late for that, so the rows are filled here again (`text`,
//!   `movieType` 0 slider, 1 stepper with `options`, 2 checkbox, `ID`,
//!   `value`, `defaultVal`). A row changed sends `OptionChange(ID, value)`,
//!   reset to defaults one for each row. A moment after the list is left,
//!   `SaveSettings`, answered by the `SettingsSaved` callback.
//! - `RequestIsOnPC`: `SystemPage.populateQuitList(true)`.
//! - `PrepSaveGameScreenshot(i)`, a moment after a save is selected: the
//!   `ScreenshotReady` callback, and the movie fills the save's card from
//!   the entry. `corrupt` or `obsolete` true: it says so. Else, without a
//!   `name` it shows no line; with one, the name (over 20 characters: 17
//!   and dots), then `raceName` when it is not empty and the level when
//!   `level` is over 0. `playTime` and `dateString` are texts shown as they
//!   are, blank when the entry has none. It then loads
//!   `img://BGSSaveLoadHeader_Screenshot`, stretched into the card's
//!   picture: a PNG of the save's ([`JournalMenu::show_screenshot`]).
//! - `SetVersionText(field)`: the game writes its version there.
//! - `SetSaveDisabled(entries…)`: the game greys the entries it has
//!   nothing behind (installed content). The controls and help lists are
//!   filled then: the movie asks for them (`RequestInputMappings`,
//!   `PopulateHelpTopics`) as their entry is pressed and goes on at once.
//! - `RequestHelpText(index, title field, text field)`: the topic's texts.
//! - `StartRemapMode(entries, entry)`: a press on a control; answered by the
//!   `FinishRemapMode` callback, with nothing changed (remapping is not
//!   built). `ResetControlsToDefaults` empties the list, to be filled again,
//!   and leaving after either calls `SaveControls`, answered by
//!   `SettingsSaved`.
//! - `CloseMenu(tab, quest, instance)`: the journal closes.
//!
//! Tab is the movie's back key (it leaves a sub-page first), Escape is sent
//! as Tab, and J closes at once.

use std::collections::HashSet;

use crate::item_menu::{num, obj};
use crate::menu::{Menu, UiCall, UiKey, UiMouse, Value};

/// The movie.
pub const PATH: &str = "interface/quest_journal.swf";

const ROOT: &str = "_root.QuestJournalFader.Menu_mc";
const QUESTS: &str = "_root.QuestJournalFader.Menu_mc.QuestsFader.Page_mc";
const TITLES: &str = "_root.QuestJournalFader.Menu_mc.QuestsFader.Page_mc.TitleList";
const STATS: &str = "_root.QuestJournalFader.Menu_mc.StatsFader.Page_mc";
const SYSTEM: &str = "_root.QuestJournalFader.Menu_mc.SystemFader.Page_mc";
const CATEGORIES: &str = "_root.QuestJournalFader.Menu_mc.SystemFader.Page_mc.CategoryList";
const OPTIONS: &str =
    "_root.QuestJournalFader.Menu_mc.SystemFader.Page_mc.OptionsListsPanel.OptionsLists.List_mc";
const HELP_LIST: &str = "_root.QuestJournalFader.Menu_mc.SystemFader.Page_mc.HelpList";
const HELP_PAGE: &str =
    "_root.QuestJournalFader.Menu_mc.SystemFader.Page_mc.HelpTextPanel.HelpTextHolder";
const MAPPINGS: &str = "_root.QuestJournalFader.Menu_mc.SystemFader.Page_mc.MappingList";
const SAVES: &str =
    "_root.QuestJournalFader.Menu_mc.SystemFader.Page_mc.SaveLoadListHolder.List_mc";

/// The entries of the system page the game has nothing behind yet.
const UNAVAILABLE: [&str; 2] = ["$INSTALLED CONTENT", "$CREATIONS"];
/// Clips of the quest list looked at for a name to fit.
const LIST_CLIPS: usize = 32;
/// Height added to the system list and the stats categories: the last
/// entry is otherwise left out while the first is selected, a few pixels
/// short.
const EXTRA_LIST_HEIGHT: f64 = 60.0;
/// Saves listed at most.
pub const MAX_SAVE_ROWS: usize = 1000;
/// The largest FormID a number holds exactly.
const MAX_ID: f64 = (1u64 << 53) as f64;
/// A quest's FormID as the movie holds it.
fn id_value(id: u64) -> Value {
    Value::Number(id as f64)
}
/// Quests listed at most. The movie's work grows with the square of the
/// list: 2000 quests run past the base game's script budget
/// ([`crate::ScriptBudget`]), 1000 take 14 million of its 50 million
/// actions.
pub const MAX_QUESTS: usize = 1000;

/// The pages of the journal, in the movie's tab order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum JournalPage {
    #[default]
    Quests,
    Stats,
    System,
}

impl JournalPage {
    fn tab(self) -> u8 {
        match self {
            JournalPage::Quests => 0,
            JournalPage::Stats => 1,
            JournalPage::System => 2,
        }
    }
}

/// An objective of a quest, as the quests page shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JournalObjective {
    /// The quest it is of (its FormID).
    pub quest: u64,
    /// Its index in the quest.
    pub index: u16,
    /// It has a target the map can be asked to show.
    pub on_map: bool,
    pub text: String,
    /// The quest is tracked.
    pub active: bool,
    pub completed: bool,
    pub failed: bool,
}

/// One quest of the list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JournalQuest {
    pub id: u64,
    pub name: String,
    /// The `QUST` type (0 to 11), which picks the art over the title.
    pub kind: u32,
    /// Completed or failed: listed under the others.
    pub completed: bool,
    pub active: bool,
    pub description: String,
    pub objectives: Vec<JournalObjective>,
}

/// A line of the stats page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JournalStat {
    /// Its name: the movie shows the translation of `$name`.
    pub name: &'static str,
    /// None for a line with nothing to show.
    pub value: Option<i32>,
    /// Which of the movie's six categories lists it, from 0 (general,
    /// quest, combat, magic, crafting, crime).
    pub category: u8,
}

/// The widget of a settings row.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum JournalWidget {
    /// From 0 to 1.
    #[default]
    Slider,
    /// The value is a place in these.
    Stepper(&'static [&'static str]),
    Checkbox,
}

/// A row of a settings category.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JournalOption {
    /// 0 gameplay, 1 display, 2 audio.
    pub category: u8,
    /// Its own among all the rows: the movie tells rows apart by it.
    pub id: u16,
    /// A `$` key the movie translates, or the text itself.
    pub text: String,
    pub widget: JournalWidget,
    pub value: f32,
    /// What "reset to defaults" gives.
    pub default: f32,
}

/// What the pages and the bottom bar show.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JournalData {
    pub quests: Vec<JournalQuest>,
    /// The miscellaneous objectives, in their own group.
    pub misc: Vec<JournalObjective>,
    pub date: String,
    pub level: u16,
    /// The way to the next level, 0 to 1.
    pub progress: f32,
    /// The quest to select (the last one looked at).
    pub selected: Option<u64>,
    /// The stats page's lines, in the order listed.
    pub stats: Vec<JournalStat>,
    /// The settings rows, in the order listed.
    pub options: Vec<JournalOption>,
    /// The rows of the controls page, in the order listed.
    pub controls: Vec<JournalControl>,
    /// The help topics, by title.
    pub help: Vec<JournalHelp>,
}

/// A row of the controls page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalControl {
    /// The event's name; the movie shows the translation of `$name`.
    pub event: String,
    /// The movie's art of the button bound (an exported symbol such as
    /// `E` or `Mouse1`; empty or unknown: its "unknown key" art).
    pub button: String,
    /// The button's scan code, written in the unknown art.
    pub code: u16,
}

/// A topic of the help page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalHelp {
    pub title: String,
    /// Shown as it is: the key tags already replaced.
    pub text: String,
}

/// A save in the list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SaveRow {
    /// The list's line; the movie cuts it at 20 characters.
    pub text: String,
    /// The character's name, for the card of the selected save; the movie
    /// cuts one over 20 characters to 17 and dots. The card shows the
    /// name, race and level only when there is a name.
    pub name: String,
    /// The race's name (empty: the save does not say).
    pub race: String,
    /// The time played, as shown (empty: the save does not say).
    pub play_time: String,
    /// When it was saved, as shown.
    pub date: String,
    /// The file cannot be read: the card says so.
    pub corrupt: bool,
    /// The number before it (a manual save's).
    pub number: Option<u32>,
    /// The player's level then (0: the save does not say).
    pub level: u16,
}

/// What the player did in the journal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum JournalEvent {
    /// The player changed the settings row of this id to this.
    Option(u16, f32),
    /// The settings are to be kept.
    SaveSettings,
    /// Show the target of the quest's objective on the map (the journal
    /// has closed).
    ShowOnMap(u64, u16),
    /// Track the quest or stop: answer with [`JournalMenu::set_active`].
    Toggle(u64),
    QuickSave,
    /// The save list is asked for: answer with [`JournalMenu::set_saves`].
    ListSaves,
    /// Save: over the row given, or as a new save.
    Save(Option<usize>),
    /// Load the row. The journal stays up until the game is loaded
    /// (the caller closes it), or [`JournalMenu::load_failed`].
    Load(usize),
    /// Delete the row's save.
    Delete(usize),
    /// The row's picture is asked for: answer with
    /// [`JournalMenu::show_screenshot`].
    Screenshot(usize),
    Quit,
    MainMenu,
    /// The journal closed, on this quest.
    Closed(Option<u64>),
}

/// The journal.
pub struct JournalMenu {
    menu: Menu,
    open: bool,
    page: JournalPage,
    data: JournalData,
    events: Vec<JournalEvent>,
    drawn: Option<std::time::Instant>,
    saving: bool,
    rows: usize,
}

impl JournalMenu {
    /// A journal on a freshly loaded movie, closed.
    pub fn new(menu: Menu) -> JournalMenu {
        JournalMenu {
            menu,
            open: false,
            page: JournalPage::default(),
            data: JournalData::default(),
            events: Vec::new(),
            drawn: None,
            saving: false,
            rows: 0,
        }
    }

    pub fn menu(&self) -> &Menu {
        &self.menu
    }

    pub fn menu_mut(&mut self) -> &mut Menu {
        &mut self.menu
    }

    /// Runs on `menu` instead, opened again on the same page. Returns the
    /// old movie.
    pub fn replace_menu(&mut self, menu: Menu) -> Menu {
        let old = std::mem::replace(&mut self.menu, menu);
        if self.open {
            let data = std::mem::take(&mut self.data);
            self.open(self.page, data);
        }
        old
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The data last given.
    pub fn data(&self) -> &JournalData {
        &self.data
    }

    /// Opens on `page`. Once per movie: the movie keeps the state of its
    /// pages, so each opening takes a fresh one.
    pub fn open(&mut self, page: JournalPage, mut data: JournalData) {
        data.quests.truncate(MAX_QUESTS);
        self.data = data;
        self.page = page;
        self.open = true;
        self.drawn = None;
        self.menu.invoke("_root.InitExtensions", &[]);
        self.menu
            .invoke("_root.SetPlatform", &[num(0), false.into()]);
        self.menu
            .delegate("RestoreSavedSettings", &[num(page.tab()), false.into()]);
        self.handle_calls();
    }

    /// Closes it at once.
    pub fn close(&mut self) {
        if !self.open {
            return;
        }
        let quest = self.selected_quest();
        self.open = false;
        self.events.push(JournalEvent::Closed(quest));
    }

    /// The quest the list is centred on.
    pub fn selected_quest(&mut self) -> Option<u64> {
        match self.menu.get(&format!("{TITLES}.centeredEntry.formID")) {
            Value::Number(n) if (1.0..=MAX_ID).contains(&n) => Some(n as u64),
            _ => None,
        }
    }

    /// What the player did since the last take.
    pub fn take_events(&mut self) -> Vec<JournalEvent> {
        std::mem::take(&mut self.events)
    }

    /// The answer to [`JournalEvent::Toggle`]: whether the quest is
    /// tracked now.
    pub fn set_active(&mut self, quest: u64, active: bool) {
        // A quest done again is listed twice: the finished run's row is
        // not the one tracked.
        let twice = self.data.quests.iter().filter(|q| q.id == quest).count() > 1;
        for q in &mut self.data.quests {
            if q.id == quest && !(twice && q.completed) {
                q.active = active;
                for o in &mut q.objectives {
                    o.active = active;
                }
            }
        }
        for o in &mut self.data.misc {
            if o.quest == quest {
                o.active = active;
            }
        }
        self.menu.invoke(
            &format!("{QUESTS}.ToggleQuestActiveCallback"),
            &[active.into()],
        );
    }

    /// The answer to [`JournalEvent::ListSaves`], newest first.
    pub fn set_saves(&mut self, rows: &[SaveRow]) {
        let rows = &rows[..rows.len().min(MAX_SAVE_ROWS)];
        let entries: Vec<Value> = rows.iter().map(save_entry).collect();
        self.fill(SAVES, &entries);
        self.rows = rows.len();
        self.menu.delegate(
            "onSaveLoadBatchComplete",
            &[true.into(), num(rows.len() as u32), num(rows.len() as u32)],
        );
        self.handle_calls();
    }

    /// The load asked for did not happen: back to the list.
    pub fn load_failed(&mut self) {
        self.menu.delegate("BackOutFromLoadGame", &[]);
        self.handle_calls();
    }

    /// Runs the movie and reads its calls; once per frame.
    pub fn update(&mut self, dt: std::time::Duration) {
        if !self.open {
            return;
        }
        self.menu.advance(dt);
        self.handle_calls();
        if self.open {
            self.fit_names();
        }
    }

    /// Shrinks the quest's title and the list's names to their fields,
    /// after whatever the movie just wrote in them.
    fn fit_names(&mut self) {
        self.menu.fit_text(&format!("{QUESTS}.questTitleText"));
        for i in 0..LIST_CLIPS {
            self.menu.fit_text(&format!("{TITLES}.Entry{i}.textField"));
            self.menu.fit_text(&format!("{OPTIONS}.Entry{i}.textField"));
        }
    }

    /// Empties the list at `path` and fills it in place.
    fn fill(&mut self, path: &str, entries: &[Value]) {
        self.menu.invoke(
            &format!("{path}.EntriesA.splice"),
            &[num(0), num(1_000_000)],
        );
        if !entries.is_empty() {
            self.menu.invoke(&format!("{path}.EntriesA.push"), entries);
        }
    }

    fn quest_entries(&self) -> Vec<Value> {
        let targets = self.targets();
        let objective = |o: &JournalObjective| {
            let mut fields = vec![
                ("text", Value::String(o.text.clone())),
                ("formID", id_value(o.quest)),
                ("instance", num(0)),
                ("active", o.active.into()),
                ("completed", o.completed.into()),
                ("failed", o.failed.into()),
            ];
            let at = targets.iter().position(|&t| t == (o.quest, o.index));
            if let Some(at) = at.filter(|_| o.on_map) {
                fields.push(("questTargetID", num(at as u32 + 1)));
            }
            obj(fields)
        };
        let quests = &self.data.quests;
        let current: HashSet<u64> = quests
            .iter()
            .filter(|q| !q.completed)
            .map(|q| q.id)
            .collect();
        let entry = |name: &str, id: u64, kind: u32, active, completed, text: &str, list| {
            obj(vec![
                ("text", Value::String(name.to_string())),
                ("formID", id_value(id)),
                (
                    "instance",
                    num(u8::from(completed && current.contains(&id))),
                ),
                ("active", Value::Bool(active)),
                ("completed", Value::Bool(completed)),
                ("type", num(kind)),
                ("description", Value::String(text.to_string())),
                ("objectives", Value::List(list)),
            ])
        };
        let mut out: Vec<Value> = quests
            .iter()
            .map(|q| {
                entry(
                    &q.name,
                    q.id,
                    q.kind,
                    q.active,
                    q.completed,
                    &q.description,
                    q.objectives.iter().map(objective).collect(),
                )
            })
            .collect();
        if !self.data.misc.is_empty() {
            let misc = self.data.misc.iter().map(objective).collect();
            let active = self.data.misc.iter().any(|o| o.active);
            out.push(entry("$MISCELLANEOUS", 0, 0, active, false, "", misc));
        }
        out
    }

    /// The objectives with a target; an entry's `questTargetID` is its
    /// place here, from 1.
    fn targets(&self) -> Vec<(u64, u16)> {
        let listed = self.data.quests.iter().flat_map(|q| &q.objectives);
        listed
            .chain(&self.data.misc)
            .filter(|o| o.on_map)
            .map(|o| (o.quest, o.index))
            .collect()
    }

    fn send_quests(&mut self) {
        self.menu.set(
            &format!("{QUESTS}.questDescriptionText.autoSize"),
            "left".into(),
        );
        let entries = self.quest_entries();
        self.fill(TITLES, &entries);
        self.menu.set(
            &format!("{QUESTS}.bHasMiscQuests"),
            (!self.data.misc.is_empty()).into(),
        );
        // No quest has the id -1: the list then starts at its top (0
        // is the miscellaneous entry).
        let saved = self.data.selected.map_or(-1.0, |id| id as f64);
        self.menu.invoke(
            &format!("{QUESTS}.onQuestsDataComplete"),
            &[
                Value::Number(saved),
                num(0),
                false.into(),
                false.into(),
                true.into(),
            ],
        );
    }

    /// Fills the list of a settings category.
    fn send_options(&mut self, category: u8) {
        let rows: Vec<Value> = self
            .data
            .options
            .iter()
            .filter(|o| o.category == category)
            .map(|o| {
                let widget = match o.widget {
                    JournalWidget::Slider => 0u8,
                    JournalWidget::Stepper(_) => 1,
                    JournalWidget::Checkbox => 2,
                };
                let mut fields = vec![
                    ("text", Value::String(o.text.clone())),
                    ("movieType", num(widget)),
                    ("ID", num(o.id)),
                    ("value", Value::Number(o.value.into())),
                    ("defaultVal", Value::Number(o.default.into())),
                ];
                if let JournalWidget::Stepper(names) = o.widget {
                    let names = names.iter().map(|n| Value::String((*n).into()));
                    fields.push(("options", Value::List(names.collect())));
                }
                obj(fields)
            })
            .collect();
        self.fill(OPTIONS, &rows);
        self.menu.set(&format!("{OPTIONS}.selectedIndex"), num(0));
        self.menu.invoke(&format!("{OPTIONS}.InvalidateData"), &[]);
    }

    /// Puts the rows in the controls list, filled ahead as the help list
    /// is ([`Self::send_help`]): the movie sorts what it asked for before
    /// a call is answered.
    fn send_controls(&mut self) {
        let entries: Vec<Value> = (0u32..)
            .zip(&self.data.controls)
            .map(|(i, c)| {
                obj(vec![
                    ("text", Value::String(c.event.clone())),
                    ("buttonName", Value::String(c.button.clone())),
                    ("buttonID", num(c.code)),
                    ("sortIndex", num(i)),
                ])
            })
            .collect();
        self.fill(MAPPINGS, &entries);
        self.menu.invoke(&format!("{MAPPINGS}.InvalidateData"), &[]);
    }

    /// Puts the topics in the help list. The movie asks for them
    /// (`PopulateHelpTopics`) as the entry is pressed and opens the list in
    /// the same breath, before a call is answered, so a list already filled
    /// is what it opens.
    fn send_help(&mut self) {
        let entries: Vec<Value> = (0u32..)
            .zip(&self.data.help)
            .map(|(i, h)| {
                obj(vec![
                    ("text", Value::String(h.title.clone())),
                    ("index", num(i)),
                ])
            })
            .collect();
        self.fill(HELP_LIST, &entries);
        self.menu
            .invoke(&format!("{HELP_LIST}.InvalidateData"), &[]);
    }

    /// Greys the system page's entries with nothing behind them, and only
    /// those: a clip keeps the grey of the last entry that had no
    /// `disabled` of its own.
    fn disable_unavailable(&mut self) {
        let Value::Number(n) = self.menu.get(&format!("{CATEGORIES}.EntriesA.length")) else {
            return;
        };
        for i in 0..(n as usize).min(32) {
            let path = format!("{CATEGORIES}.EntriesA.{i}");
            if let Value::String(s) = self.menu.get(&format!("{path}.text")) {
                let off = UNAVAILABLE.contains(&s.as_str());
                self.menu.set(&format!("{path}.disabled"), off.into());
            }
        }
        self.lengthen(CATEGORIES);
    }

    /// Gives the list at `path` room for its last entry, and redraws it.
    fn lengthen(&mut self, path: &str) {
        if let Value::Number(h) = self.menu.get(&format!("{path}.border._height")) {
            self.menu.set(
                &format!("{path}.fListHeight"),
                Value::Number(h + EXTRA_LIST_HEIGHT),
            );
        }
        self.menu.invoke(&format!("{path}.UpdateList"), &[]);
    }

    fn handle_calls(&mut self) {
        let mut rounds = 0;
        loop {
            let calls = self.menu.take_calls();
            if calls.is_empty() || rounds == 4 {
                return;
            }
            rounds += 1;
            for c in calls {
                self.handle(&c);
            }
        }
    }

    fn handle(&mut self, c: &UiCall) {
        // `args[0]` is the delegate's response id.
        let index = |i: usize| match c.args.get(i) {
            Some(Value::Number(n)) if (0.0..=MAX_ID).contains(n) => Some(*n as u64),
            _ => None,
        };
        let row = |i: usize| index(i).map(|n| n as usize).filter(|&n| n < self.rows);
        match c.name.as_str() {
            "RequestPlayerInfo" => {
                let args = [
                    Value::String(self.data.date.clone()),
                    num(self.data.level),
                    num(percent(self.data.progress)),
                ];
                self.menu
                    .invoke(&format!("{ROOT}.BottomBar_mc.SetPlayerInfo"), &args);
            }
            "RequestQuestsData" => self.send_quests(),
            // Asked once, as the stats page is first shown. Four values a
            // line: name, value, category and one the movie does not read.
            "updateStats" => {
                let args: Vec<Value> = self
                    .data
                    .stats
                    .iter()
                    .flat_map(|s| {
                        let value = s.value.map_or_else(
                            || Value::String(String::new()),
                            |v| Value::Number(v.into()),
                        );
                        [
                            Value::String(s.name.into()),
                            value,
                            num(s.category),
                            num(0u8),
                        ]
                    })
                    .collect();
                self.menu
                    .invoke(&format!("{STATS}.PopulateStatsList"), &args);
                // The last category (crime) is otherwise left out, as
                // the system page's last entry is.
                self.lengthen(&format!("{STATS}.CategoryList"));
            }
            "ToggleQuestActiveStatus" => {
                if let Some(q) = index(1).filter(|&q| q != 0) {
                    self.events.push(JournalEvent::Toggle(q));
                }
            }
            "RequestIsOnPC" => {
                self.menu
                    .invoke(&format!("{SYSTEM}.populateQuitList"), &[true.into()]);
            }
            "SetSaveDisabled" => {
                self.disable_unavailable();
                self.send_help();
                self.send_controls();
            }
            // Remapping is not built: the movie swallows every key until
            // it is told the press is over, here with nothing changed.
            "StartRemapMode" => {
                self.menu.delegate("FinishRemapMode", &[true.into()]);
            }
            // Leaving the page after a press or a reset: it waits, deaf,
            // for the word that they are saved. Nothing was changed.
            "SaveControls" => {
                self.menu.delegate("SettingsSaved", &[]);
            }
            // The movie empties the list after asking.
            "ResetControlsToDefaults" => self.send_controls(),
            "RequestHelpText" => {
                let topic = index(1)
                    .and_then(|i| self.data.help.get(i as usize))
                    .cloned();
                if let Some(h) = topic {
                    self.menu.set(
                        &format!("{HELP_PAGE}.TitleText.text"),
                        Value::String(h.title),
                    );
                    let body = format!("{HELP_PAGE}.HelpText");
                    self.menu
                        .set(&format!("{body}.text"), Value::String(h.text));
                    // Scaleform gives Flash's own focus to what CLIK
                    // focuses; without it the text swallows the first key,
                    // the way back with it.
                    self.menu
                        .invoke("Selection.setFocus", &[Value::String(body)]);
                }
            }
            "RequestGameplayOptions" => self.send_options(0),
            "RequestDisplayOptions" => self.send_options(1),
            "RequestAudioOptions" => self.send_options(2),
            "OptionChange" => {
                let value = match c.args.get(2) {
                    Some(Value::Number(n)) if n.is_finite() => *n as f32,
                    Some(Value::Bool(b)) => f32::from(u8::from(*b)),
                    _ => return,
                };
                let id = index(1);
                if let Some(o) = self
                    .data
                    .options
                    .iter_mut()
                    .find(|o| id == Some(u64::from(o.id)))
                {
                    o.value = value;
                    self.events.push(JournalEvent::Option(o.id, value));
                }
            }
            "SaveSettings" => {
                self.events.push(JournalEvent::SaveSettings);
                self.menu.delegate("SettingsSaved", &[]);
            }
            "PrepSaveGameScreenshot" => match row(1) {
                Some(i) => self.events.push(JournalEvent::Screenshot(i)),
                None => self.show_screenshot(None),
            },
            // The line under the entries, where the game puts its version.
            "SetVersionText" => self.menu.set(
                &format!("{SYSTEM}.VersionText.text"),
                Value::String(format!("Skyforge {}", env!("CARGO_PKG_VERSION"))),
            ),
            "QuickSave" => self.events.push(JournalEvent::QuickSave),
            "SAVE" | "LOAD" => {
                self.saving = c.name == "SAVE";
                self.events.push(JournalEvent::ListSaves);
            }
            "IsOKtoLoad" => {
                self.menu.delegate("ConfirmOKToLoad", &[]);
            }
            "SaveGame" => {
                // With "new save" first, the rows start at 1.
                match index(1) {
                    Some(0) => self.events.push(JournalEvent::Save(None)),
                    Some(i) if i <= self.rows as u64 => {
                        self.events.push(JournalEvent::Save(Some(i as usize - 1)));
                    }
                    _ => {}
                }
            }
            "LoadGame" => {
                if let Some(i) = row(1) {
                    self.events.push(JournalEvent::Load(i));
                }
            }
            "DeleteSave" => {
                if let Some(i) = row(1) {
                    self.rows -= 1;
                    self.events.push(JournalEvent::Delete(i));
                }
            }
            "QuitToDesktop" => self.events.push(JournalEvent::Quit),
            "QuitToMainMenu" => self.events.push(JournalEvent::MainMenu),
            "ShowTargetOnMap" => {
                let targets = self.targets();
                let asked = index(1).and_then(|i| (i as usize).checked_sub(1));
                if let Some(&(quest, objective)) = asked.and_then(|i| targets.get(i)) {
                    self.events.push(JournalEvent::ShowOnMap(quest, objective));
                }
            }
            "CloseMenu" => self.close(),
            _ => {}
        }
    }

    /// Draws the menu at most at the movie's frame rate.
    pub fn render(&mut self) {
        if !self.open {
            return;
        }
        let interval = std::time::Duration::from_secs_f64(1.0 / self.menu.frame_rate().max(1.0));
        if self.drawn.is_some_and(|t| t.elapsed() < interval) {
            return;
        }
        self.drawn = Some(std::time::Instant::now());
        self.menu.render();
    }

    /// A key: J closes; Escape is the movie's Tab.
    pub fn key(&mut self, key: UiKey, down: bool) {
        if !self.open {
            return;
        }
        let key = match key {
            UiKey::Letter('j') => {
                if down {
                    self.close();
                }
                return;
            }
            UiKey::Escape => UiKey::Tab,
            k => k,
        };
        // The movie is deaf from a press on a control until it takes the
        // answer, but Flash's focus would leave the page all the same: the
        // keys would be dead there, and the next Tab close the journal.
        let waits = format!("{SYSTEM}.bRemapMode");
        if down && key == UiKey::Tab && self.menu.get(&waits) == Value::Bool(true) {
            return;
        }
        self.menu.key(key, down);
        self.handle_calls();
    }

    /// The answer to [`JournalEvent::Screenshot`]: the picture as PNG,
    /// None for a save without one. The movie fills the card then.
    pub fn show_screenshot(&mut self, png: Option<Vec<u8>>) {
        self.menu.set_screenshot(png);
        self.menu.delegate("ScreenshotReady", &[]);
    }

    pub fn mouse(&mut self, m: UiMouse) {
        if self.open {
            self.menu.mouse(m);
            self.handle_calls();
        }
    }
}

/// A row as the save lists' movies hold it; the card reads the fields
/// after `text`.
pub(crate) fn save_entry(r: &SaveRow) -> Value {
    let mut fields = vec![
        ("text", Value::String(r.text.clone())),
        ("corrupt", r.corrupt.into()),
    ];
    // A field left out is one the movie blanks; an empty one would be
    // shown as it is, with its comma.
    for (field, v) in [
        ("name", &r.name),
        ("raceName", &r.race),
        ("playTime", &r.play_time),
        ("dateString", &r.date),
    ] {
        if !v.is_empty() {
            fields.push((field, Value::String(v.clone())));
        }
    }
    if r.level > 0 {
        fields.push(("level", num(r.level)));
    }
    if let Some(n) = r.number {
        fields.push(("fileNum", num(n)));
    }
    obj(fields)
}

/// A share as the meter takes it, 0 to 100.
fn percent(share: f32) -> f32 {
    if share.is_finite() {
        (share * 100.0).clamp(0.0, 100.0)
    } else {
        0.0
    }
}
