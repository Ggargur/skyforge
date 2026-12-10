//! The player's footfalls. The player has no animation graph to raise
//! foot events, so they are timed from how fast the feet move on the
//! ground: alternating feet, faster when running. The cadences are
//! guesses (about two steps a second walking, three running).

use glam::Vec3;
use sky_loadorder::GlobalFormId;

use super::{Ground, RUN_SPEED};
use crate::ai::Footstep;

/// Seconds between footfalls walking and running.
const WALK_STEP: f32 = 0.5;
const RUN_STEP: f32 = 0.34;
/// Slower than this (units/s) the feet stand still.
const MIN_SPEED: f32 = 20.0;
/// Faster than this the feet were moved (a teleport), not walked.
const MAX_SPEED: f32 = 3000.0;

#[derive(Debug, Clone, Default)]
pub struct Strides {
    /// Seconds walked since the last footfall.
    clock: f32,
    left: bool,
    last: Option<Vec3>,
}

impl Strides {
    /// One frame of `actor`'s feet at `feet`: the footfall due now.
    pub fn update(
        &mut self,
        actor: GlobalFormId,
        feet: Vec3,
        grounded: bool,
        dt: f32,
    ) -> Option<Footstep> {
        let last = self.last.replace(feet);
        if dt <= 0.0 {
            return None;
        }
        let speed = last.map_or(0.0, |p| (feet - p).truncate().length() / dt);
        if !grounded || !(MIN_SPEED..MAX_SPEED).contains(&speed) {
            // Standing: the first step comes soon after starting off.
            self.clock = WALK_STEP * 0.5;
            return None;
        }
        let every = if speed >= RUN_SPEED {
            RUN_STEP
        } else {
            WALK_STEP
        };
        self.clock += dt;
        if self.clock < every {
            return None;
        }
        self.clock = (self.clock - every).min(every);
        self.left = !self.left;
        Some(Footstep {
            actor,
            event: if self.left { "FootLeft" } else { "FootRight" }.into(),
            feet,
            speed,
            ground: Ground::Unknown,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feet_fall_in_turn_while_walking_and_faster_running() {
        let me = GlobalFormId::new(0, 0x14);
        let mut s = Strides::default();
        let walk = |s: &mut Strides, speed: f32, secs: f32, grounded: bool| {
            let mut at = Vec3::ZERO;
            let mut out = Vec::new();
            s.update(me, at, grounded, 0.05);
            for _ in 0..(secs / 0.05) as usize {
                at.x += speed * 0.05;
                out.extend(s.update(me, at, grounded, 0.05));
            }
            out
        };
        let steps = walk(&mut s, 150.0, 5.0, true);
        assert!((9..=11).contains(&steps.len()), "{}", steps.len());
        assert_eq!(steps[0].event, "FootLeft");
        assert_eq!(steps[1].event, "FootRight");
        assert!((steps[0].speed - 150.0).abs() < 1.0);
        let run = walk(&mut s, 400.0, 5.0, true);
        assert!((14..=16).contains(&run.len()), "{}", run.len());
        assert!(walk(&mut s, 150.0, 5.0, false).is_empty(), "in the air");
        assert!(walk(&mut s, 5.0, 5.0, true).is_empty(), "standing");
        // A teleport is not a step.
        s.update(me, Vec3::ZERO, true, 0.05);
        assert!(s.update(me, Vec3::splat(10_000.0), true, 0.05).is_none());
    }
}
