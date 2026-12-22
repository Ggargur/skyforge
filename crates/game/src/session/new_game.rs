//! A new game's opening (`--new-game`): the main quest's first part,
//! `MQ101`, is started once the scripts are up. Its own stages do the
//! rest: stage 10 moves the player, a trip the session then makes like a
//! door's.
//!
//! `MQ101` is not "start game enabled" (`DNAM` of the record in
//! `Skyrim.esm`) and no record or fragment in the data starts it, so the
//! game itself must on New Game. TODO(unverified): what starts it in the
//! original, and where the player is until its stage 10 moves them.

use sky_loadorder::GlobalFormId;

use crate::audio::AudioOut;
use crate::session::Session;

/// `MQ101` "Unbound" in `Skyrim.esm`.
pub const OPENING_QUEST: GlobalFormId = GlobalFormId(0x0003_372B);

impl<A: AudioOut> Session<A> {
    /// Starts the opening as soon as the scripts are up.
    pub fn start_opening_when_ready(&mut self) {
        self.opening_wanted = true;
    }

    pub(super) fn start_wanted_opening(&mut self) {
        if !self.opening_wanted {
            return;
        }
        let Some(rt) = self.scripts.as_mut().and_then(|s| s.host.runtime_mut()) else {
            return;
        };
        self.opening_wanted = false;
        if rt.start_quest(OPENING_QUEST) {
            // Black until its stage 10 fades in.
            rt.hold_black();
            eprintln!("new game: the opening quest started");
        } else {
            eprintln!("new game: the opening quest did not start");
        }
    }
}
