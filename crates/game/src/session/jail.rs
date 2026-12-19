//! A sentence served ([`crate::crime::Law::serve`]): the days pass on the
//! game clock and the player is put at the jail marker.

use std::time::Instant;

use super::Session;
use crate::audio::AudioOut;
use crate::combat::player_turn::Released;

impl<A: AudioOut> Session<A> {
    /// Lets `hours` of game time pass at once: the clock (the sky's, in a
    /// worldspace with one) moves on, and so do the scripts' game time,
    /// `GameDaysPassed` and what counts on it (cells reset, vendors
    /// restock) through the next frame's clock.
    pub fn pass_time(&mut self, hours: f64) {
        if !hours.is_finite() || hours <= 0.0 {
            return;
        }
        let skip = |c: &mut crate::sky::SkyClock| {
            c.game_seconds += hours * 3600.0;
            c.hour = sky_world::sky::wrap_hour(c.hour + (hours % 24.0) as f32);
        };
        skip(&mut self.clock);
        if let Some(sky) = self.sky.as_mut() {
            skip(&mut sky.clock);
        }
    }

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
            self.teleport = Some((t, Instant::now()));
        }
    }
}
