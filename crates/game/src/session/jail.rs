//! A sentence served ([`crate::crime::Law::serve`]): the days pass on the
//! game clock and the player is put at the jail marker.

use std::time::Instant;

use super::Session;
use crate::audio::AudioOut;
use crate::combat::player_turn::Released;

impl<A: AudioOut> Session<A> {
    /// The player slept its sentence away: the days pass and it goes to
    /// the jail marker outside, the progress of some skills gone.
    pub(super) fn release_from_jail(&mut self, r: Released) {
        eprintln!(
            "jail: served {} days; the progress of {} skills is gone ({}){}",
            r.days,
            r.lost.len(),
            r.lost.join(", "),
            if r.to.is_none() {
                ", and no marker to go to"
            } else {
                ""
            }
        );
        self.pass_time(f64::from(r.days) * 24.0);
        if let Some(t) = r.to {
            self.play.teleport = Some((t, Instant::now()));
        }
    }
}
