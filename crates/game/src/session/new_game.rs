//! A new game's opening (`--new-game`): the main quest's first part,
//! `MQ101`, is started once the scripts are up. Its own stages do the
//! rest: stage 10 moves the player, a trip the session then makes like a
//! door's.
//!
//! `MQ101` is not "start game enabled" (`DNAM` of the record in
//! `Skyrim.esm`) and no record or fragment in the data starts it, so the
//! game itself must on New Game. TODO(unverified): what starts it in the
//! original, and where the player is until its stage 10 moves them.

use std::path::PathBuf;

use sky_loadorder::GlobalFormId;

use crate::audio::AudioOut;
use crate::session::Session;

/// `MQ101` "Unbound" in `Skyrim.esm`.
pub const OPENING_QUEST: GlobalFormId = GlobalFormId(0x0003_372B);

impl<A: AudioOut> Session<A> {
    /// Starts the opening as soon as the scripts are up.
    pub fn start_opening_when_ready(&mut self) {
        self.play.opening_wanted = true;
    }

    /// Loads the save at `path` as soon as the scripts are up (the main
    /// menu's choice), the picture black until it is in.
    pub fn load_when_ready(&mut self, path: PathBuf) {
        self.menu_load = Some(path);
        self.covered = true;
    }

    /// Whether the save asked for by [`Session::load_when_ready`] is still
    /// not in.
    pub fn menu_load_pending(&self) -> bool {
        self.covered
    }

    pub(super) fn start_menu_load(&mut self) {
        // A load asked for meanwhile goes first: this one still comes if
        // that one fails.
        if self.scripts.as_ref().is_some_and(|s| s.boot.is_some()) || self.saves.flow.is_loading() {
            return;
        }
        if let Some(path) = self.menu_load.take()
            && let Err(why) = self.load_save(path)
        {
            self.covered = false;
            self.say_not_loaded(why);
        }
    }

    /// "Main Menu" was chosen: [`super::FrameView::main_menu`] says so once
    /// nothing is left to write.
    pub fn ask_main_menu(&mut self) {
        self.main_menu_asked = true;
    }

    /// Whether the game is to be put down for the main menu: asked for,
    /// and no save is still being written.
    pub(super) fn leaving_for_the_menu(&self) -> bool {
        self.main_menu_asked && !self.saves.flow.is_writing()
    }

    pub(super) fn start_wanted_opening(&mut self) {
        if !self.play.opening_wanted {
            return;
        }
        let booting = self.scripts.as_ref().is_some_and(|s| s.boot.is_some());
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            if !booting {
                // No scripts will come: nothing would end the wait.
                self.play.opening_wanted = false;
                eprintln!("new game: no scripts, no opening");
            }
            return;
        };
        self.play.opening_wanted = false;
        rt.player_not_placed_yet();
        if rt.start_quest(OPENING_QUEST) {
            // Black until its stage 10 fades in.
            rt.hold_black();
            eprintln!("new game: the opening quest started");
        } else {
            eprintln!("new game: the opening quest did not start");
        }
    }
}
