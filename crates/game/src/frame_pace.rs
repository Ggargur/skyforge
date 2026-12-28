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
/// compositor needs the rest of the refresh to put the picture up (ours,
/// measured on KWin: 15 ms of a 16.7 ms refresh cost two).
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

/// The time between two refreshes of a screen that refreshes `millihertz`
/// thousandths of a time a second; `None` for none.
pub fn refresh_time(millihertz: Option<u32>) -> Option<Duration> {
    let millihertz = millihertz.filter(|&m| m > 0)?;
    Some(Duration::from_secs_f64(1000.0 / f64::from(millihertz)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(ms: f64) -> Duration {
        Duration::from_secs_f64(ms / 1000.0)
    }

    #[test]
    fn heavy_frames_are_drawn_ahead_and_light_ones_are_not() {
        let at_60 = refresh_time(Some(60_000));
        let at_144 = refresh_time(Some(144_000));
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
        let at_60 = refresh_time(Some(60_000));
        let mut pace = FramePace::default();
        assert!(!pace.worked(ms(12.5), at_60));
        assert!(pace.worked(ms(14.0), at_60));
        assert!(pace.worked(ms(12.5), at_60));
        assert!(!pace.worked(ms(11.0), at_60));
        assert!(!pace.worked(ms(12.5), at_60));
    }

    #[test]
    fn nothing_is_drawn_ahead_of_a_screen_whose_rate_is_not_known() {
        assert_eq!(refresh_time(None), None);
        assert_eq!(refresh_time(Some(0)), None);
        assert!(refresh_time(Some(u32::MAX)).is_some());
        let mut pace = FramePace::default();
        assert!(pace.worked(ms(20.0), refresh_time(Some(60_000))));
        assert!(!pace.worked(ms(20.0), None));
    }
}
