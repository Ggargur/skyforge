//! When the next frame's work starts, under vsync on Wayland (ours).
//!
//! The window asks for the compositor's frame callback with each present,
//! and the next redraw comes with it: a frame's work starts once the last
//! picture was taken up, just after a refresh. Work that does not end
//! before the next refresh makes the frame cost two. So when frames are
//! that heavy, the next one is drawn right after a present and its picture
//! is kept until the callback comes, which by then it mostly has: nothing
//! is presented that main's loop would not present, so a hidden window
//! cannot block the frame thread in the swap chain.
//!
//! A light frame is not drawn ahead: its picture would wait a whole refresh,
//! and be that much older on screen.

use std::time::Duration;

/// A frame whose work takes this much of a refresh or more is heavy: the
/// compositor needs the rest of the refresh to put the picture up (ours:
/// on KWin, 15 ms of sleep added to a cell's frame cost two refreshes of
/// 16.7 ms).
const HEAVY: f64 = 0.8;
/// A heavy frame's successors count as heavy down to this, so that work
/// about the limit does not change between the two ways each frame.
const LIGHT: f64 = 0.7;

/// Whether frames are drawn ahead of the compositor.
#[derive(Debug, Default)]
pub struct FramePace {
    ahead: bool,
}

impl FramePace {
    /// What [`FramePace::worked`] last said.
    pub fn ahead(&self) -> bool {
        self.ahead
    }

    /// A frame's work took `work`, on a screen that refreshes every
    /// `refresh` (`None` where the screen or its rate is not known): is the
    /// next one drawn ahead?
    pub fn worked(&mut self, work: Duration, refresh: Option<Duration>) -> bool {
        self.ahead = refresh.is_some_and(|refresh| {
            let part = if self.ahead { LIGHT } else { HEAVY };
            !refresh.is_zero() && work >= refresh.mul_f64(part)
        });
        self.ahead
    }
}

/// The time between two refreshes of the window's screen, from its rate in
/// thousandths of a time a second. Where the compositor has not said which
/// screen that is (`current` is `None`), the rate that `all` the screens
/// share, if they share one; `None` for no rate.
pub fn refresh_time(
    current: Option<u32>,
    mut all: impl Iterator<Item = Option<u32>>,
) -> Option<Duration> {
    let millihertz = current.or_else(|| {
        let first = all.next()??;
        all.all(|m| m == Some(first)).then_some(first)
    });
    let millihertz = millihertz.filter(|&m| m > 0)?;
    Some(Duration::from_secs_f64(1000.0 / f64::from(millihertz)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(ms: f64) -> Duration {
        Duration::from_secs_f64(ms / 1000.0)
    }

    fn of(millihertz: u32) -> Option<Duration> {
        refresh_time(Some(millihertz), std::iter::empty())
    }

    #[test]
    fn heavy_frames_are_drawn_ahead_and_light_ones_are_not() {
        let at_60 = of(60_000);
        let at_144 = of(144_000);
        let mut pace = FramePace::default();
        assert!(!pace.worked(ms(6.0), at_60));
        assert!(!pace.worked(ms(13.0), at_60));
        assert!(pace.worked(ms(15.0), at_60));
        assert!(pace.worked(ms(40.0), at_60));
        // The same work is heavy on a faster screen.
        assert!(!FramePace::default().worked(ms(5.0), at_144));
        assert!(FramePace::default().worked(ms(6.0), at_144));
    }

    #[test]
    fn work_about_the_limit_keeps_the_way_it_has() {
        let at_60 = of(60_000);
        let mut pace = FramePace::default();
        assert!(!pace.worked(ms(12.5), at_60));
        assert!(pace.worked(ms(14.0), at_60));
        assert!(pace.worked(ms(12.5), at_60));
        assert!(!pace.worked(ms(11.0), at_60));
        assert!(!pace.worked(ms(12.5), at_60));
    }

    #[test]
    fn a_screen_not_named_has_the_rate_all_screens_share() {
        let rate = |current, all: &[Option<u32>]| refresh_time(current, all.iter().copied());
        let (a, b) = (Some(144_000), Some(60_000));
        assert_eq!(rate(None, &[a]), of(144_000));
        assert_eq!(rate(None, &[a, a]), of(144_000));
        assert_eq!(rate(None, &[a, b]), None);
        assert_eq!(rate(None, &[a, None]), None);
        assert_eq!(rate(None, &[None]), None);
        // The window's own screen counts before any other.
        assert_eq!(rate(b, &[a, b]), of(60_000));
    }

    #[test]
    fn nothing_is_drawn_ahead_of_a_screen_whose_rate_is_not_known() {
        let none = std::iter::empty;
        assert_eq!(refresh_time(None, none()), None);
        assert_eq!(refresh_time(Some(0), none()), None);
        assert!(of(u32::MAX).is_some());
        let mut pace = FramePace::default();
        assert!(pace.worked(ms(20.0), of(60_000)));
        assert!(!pace.worked(ms(20.0), None));
    }
}
