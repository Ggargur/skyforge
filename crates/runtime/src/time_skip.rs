//! What the runtime does when game time passes at once (waiting,
//! sleeping, a sentence served, later fast travel), and the sleep events.
//!
//! The host moves the game clock ([`Runtime::advance_time`]) and then
//! calls [`Runtime::pass_effects`] for what runs on seconds of play:
//! effects, voice recovery and regeneration, as many seconds as the game
//! time takes at the `TimeScale` (TODO(unverified): the original's
//! treatment of the durations of effects under a time skip is not
//! documented; this is the reading that keeps one clock).
//!
//! While the time passes, game-time update registrations wait
//! ([`Runtime::hold_game_updates`]): the Creation Kit wiki
//! (`OnUpdateGameTime - Form`) says the event is sent only once, after
//! the sleep, wait, travel or sentence is over. When the hold ends each
//! registration that came due fires once, in the order they were due
//! (TODO(unverified): the order among several), and a repeating one
//! counts its next interval from then.
//!
//! `RegisterForSleep` sends `OnSleepStart(start, desired end)`, in game
//! days, and `OnSleepStop(interrupted)` (the `.psc` of `Form`).

use sky_loadorder::GlobalFormId;
use sky_papyrus::{Handle, Value};

use crate::actor_values::HEALTH;

use crate::forms::EventKind;
use crate::natives::lock;
use crate::runtime::Runtime;
use crate::state::State;

impl State {
    /// The `(object, script)` pairs registered for `kind`, in a fixed
    /// order.
    pub(crate) fn registrants(&self, kind: EventKind) -> Vec<(Handle, String)> {
        let mut out: Vec<(Handle, String)> = self
            .forms
            .registrations
            .iter()
            .filter(|r| r.2 == kind)
            .map(|r| (r.0, r.1.clone()))
            .collect();
        out.sort_unstable_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        out
    }
}

impl Runtime {
    /// Holds (or lets go) the game-time update registrations while time
    /// passes at once (see the module docs). Not saved: a save made
    /// meanwhile has them due, and they fire after it loads.
    pub fn hold_game_updates(&mut self, on: bool) {
        lock(&self.shared).game_updates_held = on;
    }

    /// Whether an effect on `id` is taking its health over time (a
    /// poison, a burning): the game refuses to sleep or wait then.
    pub fn taking_health_damage(&mut self, id: GlobalFormId) -> bool {
        let mut st = lock(&self.shared);
        let effects: Vec<GlobalFormId> = st
            .active_effects(id)
            .iter()
            .filter(|e| e.duration.is_some_and(|d| e.elapsed < d) && e.magnitude > 0.0)
            .map(|e| e.effect)
            .collect();
        effects.into_iter().any(|e| {
            st.magic_effect(e).is_some_and(|d| {
                d.detrimental() && !d.recovers() && d.actor_value == Some(HEALTH)
            })
        })
    }

    /// `seconds` of play pass for effects, voice recovery and the
    /// regeneration of health, magicka and stamina.
    pub fn pass_effects(&mut self, seconds: f32) {
        if !(seconds.is_finite() && seconds > 0.0) {
            return;
        }
        let mut st = lock(&self.shared);
        // Effects first: what waits to regenerate (magicka just spent)
        // is over by then.
        st.tick_magic(seconds);
        st.tick_shouts(seconds);
        st.regenerate(seconds);
    }

    /// `OnSleepStart` to every registered script: `start` and `end` in
    /// game days, as `GameDaysPassed`. Returns how many scripts took it.
    pub fn send_sleep_start(&mut self, start: f32, end: f32) -> usize {
        self.send_sleep("OnSleepStart", &[Value::Float(start), Value::Float(end)])
    }

    /// `OnSleepStop` to every registered script.
    pub fn send_sleep_stop(&mut self, interrupted: bool) -> usize {
        self.send_sleep("OnSleepStop", &[Value::Bool(interrupted)])
    }

    fn send_sleep(&mut self, event: &str, args: &[Value]) -> usize {
        let to = lock(&self.shared).registrants(EventKind::Sleep);
        to.iter()
            .map(|(handle, script)| self.vm.send_event_to(*handle, script, event, args.to_vec()))
            .sum()
    }
}
