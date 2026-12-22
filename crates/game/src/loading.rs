//! When a wait gets a loading screen.
//!
//! A trip or a load whose world is ready has nothing to cover and keeps the
//! short fade. The screen comes only once the session has waited
//! [`SHOW_AFTER`], and goes the frame the wait ends, with no minimum time.
//!
//! The CK wiki and UESP describe loading screens on loads, load doors and
//! fast travel; the original stops for each and shows one. TODO(unverified):
//! how long the original waits before showing it; the delay is this
//! engine's own, longer than a door whose destination was not prefetched
//! usually takes, so that it does not flash up as such a trip ends.

/// The wait, in seconds of frame time, after which the screen comes.
pub const SHOW_AFTER: f32 = 0.75;

/// Counts the time of the wait under way.
#[derive(Debug, Default)]
pub struct Gate {
    waited: f32,
}

impl Gate {
    /// A frame of `dt` seconds, `busy` waiting for the world: whether the
    /// screen is to be up.
    pub fn step(&mut self, busy: bool, dt: f32) -> bool {
        self.waited = if busy { self.waited + dt.max(0.0) } else { 0.0 };
        self.waited >= SHOW_AFTER
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_long_wait_brings_the_screen_and_it_goes_as_the_wait_ends() {
        let mut g = Gate::default();
        // A door whose destination takes a few frames.
        assert!((0..7).all(|_| !g.step(true, 0.1)));
        assert!(!g.step(false, 0.1));
        // The next wait is counted from nothing, not from the last.
        assert!((0..7).all(|_| !g.step(true, 0.1)));
        assert!(g.step(true, 0.11));
        assert!(g.step(true, 0.0));
        assert!(!g.step(false, 0.0));
    }
}
