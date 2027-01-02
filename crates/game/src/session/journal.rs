//! The journal (J on the quests page, the pause key on the system page):
//! opening it and what its events ask of the game. The game stands still
//! under it.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Instant;

use sky_loadorder::GlobalFormId;
use sky_ui::{JournalData, JournalEvent, JournalPage};

use super::Session;
use crate::audio::AudioOut;
use crate::journal::{self, SaveEntry};
use crate::saves;
use crate::travel::SpaceKey;

/// What the journal keeps between its frames.
#[derive(Default)]
pub(super) struct State {
    /// The quest the list was on as the journal closed.
    selected: Option<u64>,
    /// The files of the rows shown.
    rows: Vec<PathBuf>,
    /// The save directory being read on a worker.
    listing: Option<Receiver<Vec<SaveEntry>>>,
    /// The picture of the row last asked for being read on a worker.
    picture: Option<Receiver<Option<Vec<u8>>>>,
}

impl<A: AudioOut> Session<A> {
    /// Whether the journal is up: the game stands still under it.
    pub fn journal_open(&self) -> bool {
        self.ui.as_ref().is_some_and(|u| u.journal_open())
    }

    /// Opens the journal on `page`. False when it cannot open: no menus,
    /// another menu up, a door or a load under way, and on the quests
    /// page the player dead.
    pub(super) fn open_journal(&mut self, page: JournalPage) -> bool {
        // Over the world map (its Journal button) it opens too.
        let taken = |u: &sky_ui::UiLayer| u.wants_input() && (!u.map_open() || u.message_open());
        if self.travel.is_waiting()
            || self.saves.flow.is_loading()
            || (page == JournalPage::Quests && self.turn.is_dead())
            || self.ui.as_ref().is_none_or(taken)
        {
            return false;
        }
        let page = if self.player_controls().journal_tabs {
            page
        } else {
            JournalPage::System
        };
        let t = Instant::now();
        let mut data = JournalData {
            selected: self.journal.selected,
            ..JournalData::default()
        };
        if let Some(sc) = self.scripts.as_mut() {
            let days = sc.host.game_days().unwrap_or(0.0);
            if let Some(rt) = sc.host.runtime_mut() {
                (data.quests, data.misc) = journal::quests(rt, &self.world, self.names.as_ref());
                data.date = crate::calendar::StartDate::from_world(&self.world).date_text(days);
                data.level = rt.player_level();
                data.progress = rt.level_meter().min(1.0);
                data.stats = journal::stats(rt);
            }
        }
        data.options = self.journal_options();
        data.controls = journal::controls(self.binds.map());
        if let Some(names) = self.names.as_ref() {
            data.help = journal::help(&self.world, names, self.binds.map());
        }
        let quests = data.quests.len();
        let opened = self
            .ui
            .as_mut()
            .is_some_and(|ui| ui.open_journal(page, data));
        if opened {
            eprintln!(
                "journal: opened on {page:?} with {quests} quests in {:.2?}",
                t.elapsed()
            );
            self.play.pause_asked = None;
            // A menu asked for in the same frame does not wait behind it.
            self.play.inventory_request = false;
            self.play.magic_request = false;
            self.play.skills_request = false;
            self.play.tween_request = false;
            self.journal.rows.clear();
            self.journal.listing = None;
            self.journal.picture = None;
        }
        opened
    }

    /// Closes the journal, if it is up.
    pub(super) fn close_journal(&mut self) {
        if let Some(j) = self.ui.as_mut().and_then(|u| u.journal()) {
            j.close();
        }
    }

    /// A load forgets the old game's journal.
    pub(super) fn reset_journal(&mut self) {
        self.close_journal();
        // Its closing is of the old game too.
        if let Some(ui) = self.ui.as_mut() {
            ui.take_journal_events();
        }
        self.journal = State::default();
    }

    /// The load asked for from the journal did not happen.
    pub(super) fn journal_load_failed(&mut self, why: &str) {
        let Some(ui) = self.ui.as_mut() else {
            return;
        };
        if let Some(j) = ui.journal() {
            j.load_failed();
            ui.message(&format!("The game could not be loaded: {why}"), &["Ok"]);
        }
    }

    /// What the journal asked for this frame.
    pub(super) fn update_journal(&mut self) {
        if let Some(rx) = &self.journal.picture {
            let png = match rx.try_recv() {
                Ok(png) => Some(png),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(None),
            };
            if let Some(png) = png {
                self.journal.picture = None;
                if let Some(j) = self.ui.as_mut().and_then(|u| u.journal()) {
                    j.show_screenshot(png);
                }
            }
        }
        if let Some(rx) = &self.journal.listing {
            match rx.try_recv() {
                Ok(entries) => {
                    let (rows, paths): (Vec<_>, Vec<_>) =
                        entries.into_iter().map(|e| (e.row, e.path)).unzip();
                    self.journal.rows = paths;
                    self.journal.listing = None;
                    if let Some(j) = self.ui.as_mut().and_then(|u| u.journal()) {
                        j.set_saves(&rows);
                    }
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    eprintln!("journal: the thread listing the saves died");
                    self.journal.listing = None;
                }
            }
        }
        let Some(ui) = self.ui.as_mut() else {
            return;
        };
        for event in ui.take_journal_events() {
            self.journal_event(event);
        }
    }

    fn journal_event(&mut self, event: JournalEvent) {
        match event {
            JournalEvent::ShowOnMap(quest, objective) => {
                self.show_on_map(GlobalFormId(quest), objective);
            }
            JournalEvent::Toggle(quest) => {
                let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
                    return;
                };
                let id = GlobalFormId(quest);
                let now = rt.quest(id).is_some_and(|q| q.active);
                let now = rt.set_quest_active(id, !now);
                if let Some(j) = self.ui.as_mut().and_then(|u| u.journal()) {
                    j.set_active(quest, now);
                }
            }
            JournalEvent::QuickSave => {
                // TODO(unverified): whether the original closes the menu.
                self.close_journal();
                let path = saves::quicksave_path(&self.saves.dir);
                self.save(path, "quicksave");
            }
            JournalEvent::ListSaves => {
                let (tx, rx) = channel();
                let dir = self.saves.dir.clone();
                std::thread::spawn(move || {
                    let _ = tx.send(journal::list_saves(&dir));
                });
                self.journal.listing = Some(rx);
            }
            JournalEvent::Save(row) => {
                let dir = &self.saves.dir;
                let path = match row {
                    // The next door or F5 would write over a save kept in
                    // the game's own slots: it goes to a new file.
                    Some(i) => self.journal.rows.get(i).map(|p| {
                        if *p == saves::autosave_path(dir) || *p == saves::quicksave_path(dir) {
                            journal::new_save_path(dir)
                        } else {
                            p.clone()
                        }
                    }),
                    None => Some(journal::new_save_path(dir)),
                };
                if let Some(path) = path {
                    let place = self.place_name();
                    self.save(path, &place);
                }
            }
            JournalEvent::Load(i) => {
                let Some(path) = self.journal.rows.get(i).cloned() else {
                    self.journal_load_failed("the save is gone");
                    return;
                };
                if let Err(why) = self.load_save(path) {
                    self.journal_load_failed(why);
                }
            }
            JournalEvent::Delete(i) => {
                if i < self.journal.rows.len() {
                    let path = self.journal.rows.remove(i);
                    if let Err(e) = std::fs::remove_file(&path) {
                        eprintln!("journal: {} not deleted: {e}", path.display());
                        self.notify(&format!("The save could not be deleted: {e}"));
                        // The movie took the row off: list them again.
                        self.journal_event(JournalEvent::ListSaves);
                    }
                }
            }
            // A row chosen since takes the place of one still being read.
            JournalEvent::Screenshot(i) => {
                let path = self.journal.rows.get(i).cloned().unwrap_or_default();
                self.journal.picture = Some(journal::read_picture(path));
            }
            JournalEvent::Option(id, value) => self.set_option(id, value),
            JournalEvent::SaveSettings => self.settings.save(),
            JournalEvent::Quit => self.quit = true,
            JournalEvent::MainMenu => {
                self.close_journal();
                self.ask_main_menu();
            }
            JournalEvent::Closed(quest) => {
                self.journal.selected = quest.or(self.journal.selected);
                self.journal.rows.clear();
                self.journal.listing = None;
                self.journal.picture = None;
                // J closes before the movie asks for it.
                self.settings.save();
            }
        }
    }

    /// Where the player is, for a new save's line.
    pub(super) fn place_name(&self) -> String {
        let space = match self.travel.current() {
            SpaceKey::Interior(c) => c,
            SpaceKey::Exterior(w) => w,
        };
        let cell = self.runtime().and_then(|rt| rt.parent_cell(rt.player()));
        let names = self.names.as_ref();
        cell.and_then(|c| names?.full(&self.world, c))
            .or_else(|| names?.full(&self.world, space))
            .unwrap_or_else(|| "Saved game".into())
    }
}
