//! The mouse wheel in the menus: the movies' lists move one row per
//! `onMouseWheel`, whatever its delta, so whole notches are sent one by
//! one. A touchpad's fractions of a notch add up, and a frame sends no
//! more than [`MAX_STEPS`], so a wheel spun freely does not keep a list
//! running after it.
//!
//! # Sources
//!
//! One row per call was seen on the running `interface/inventorymenu.swf`
//! (tests/it/wheel.rs). The limit is our own.

/// Rows one frame moves at most.
pub(crate) const MAX_STEPS: u32 = 8;

/// The turns not yet sent to the menu in front (`T` names it).
#[derive(Debug)]
pub(crate) struct Wheel<T> {
    to: Option<T>,
    rest: f32,
    sent: u32,
}

impl<T> Default for Wheel<T> {
    fn default() -> Wheel<T> {
        Wheel {
            to: None,
            rest: 0.0,
            sent: 0,
        }
    }
}

impl<T: PartialEq + Copy> Wheel<T> {
    /// A new frame, with `to` in front (`None`: no menu takes input).
    pub(crate) fn frame(&mut self, to: Option<T>) {
        self.follow(to);
        self.sent = 0;
    }

    /// The wheel turned by `notches` over `to`: the whole notches to send
    /// now, up (positive) or down.
    pub(crate) fn turn(&mut self, to: Option<T>, notches: f32) -> i32 {
        self.follow(to);
        if to.is_none() || !notches.is_finite() || notches == 0.0 {
            return 0;
        }
        // Turned back: the fraction of the other way is not owed.
        if self.rest * notches < 0.0 {
            self.rest = 0.0;
        }
        let max = MAX_STEPS as f32;
        self.rest = (self.rest + notches).clamp(-max, max);
        let whole = self.rest.trunc();
        self.rest -= whole;
        let steps = (whole.abs() as u32).min(MAX_STEPS.saturating_sub(self.sent));
        self.sent += steps;
        steps as i32 * if whole < 0.0 { -1 } else { 1 }
    }

    /// What was turned over another menu, or none, is forgotten.
    fn follow(&mut self, to: Option<T>) {
        if self.to != to {
            self.to = to;
            self.rest = 0.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_notches_are_sent_and_fractions_add_up() {
        let mut w = Wheel::default();
        let to = Some(1);
        assert_eq!(w.turn(to, -1.0), -1);
        assert_eq!(w.turn(to, 3.0), 3);
        // A touchpad's quarter notches.
        let sent: Vec<i32> = (0..8).map(|_| w.turn(to, -0.25)).collect();
        assert_eq!(sent, [0, 0, 0, -1, 0, 0, 0, -1]);
        // Turning back does not have to undo the fraction first.
        assert_eq!(w.turn(to, 0.75), 0);
        assert_eq!(w.turn(to, -0.5), 0);
        assert_eq!(w.turn(to, -0.5), -1);
    }

    #[test]
    fn a_frame_moves_no_more_than_its_limit_and_owes_nothing_after() {
        let mut w = Wheel::default();
        let to = Some(1);
        let sent: i32 = (0..50).map(|_| w.turn(to, 1.0)).sum();
        assert_eq!(sent, MAX_STEPS as i32);
        w.frame(to);
        assert_eq!(w.turn(to, 1e30), MAX_STEPS as i32);
        w.frame(to);
        assert_eq!(w.turn(to, 0.5), 0);
        for bad in [f32::NAN, f32::INFINITY, -f32::INFINITY, 0.0] {
            assert_eq!(w.turn(to, bad), 0);
        }
        assert_eq!(w.turn(to, 0.5), 1);
    }

    #[test]
    fn a_fraction_does_not_reach_another_menu_or_a_menu_opened_later() {
        let mut w = Wheel::default();
        assert_eq!(w.turn(None, 5.0), 0);
        assert_eq!(w.turn(Some(1), 0.75), 0);
        assert_eq!(w.turn(Some(2), 0.75), 0);
        w.frame(None);
        assert_eq!(w.turn(Some(2), 0.75), 0);
    }
}
