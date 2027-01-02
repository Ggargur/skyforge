//! How far a body has fallen: measured where it is stepped, so that the
//! frame rate does not change it. What the fall costs is the runtime's
//! (`sky_runtime::fall`).
//!
//! - The height is from the highest point reached since the body last
//!   stood (or swam) down to where it lands. TODO(unverified): no public
//!   source says whether the game measures from there or from where the
//!   ground was left (a standing jump rises 76 units).
//! - Water deep enough to swim in where it lands breaks the fall.
//! - A character put somewhere (a door, a script, a load, a killmove's
//!   grip) has fallen nothing before it next stands.
//! - A step that goes down less than half of what gravity asked is held up
//!   by something (a wedge, a lift, a gentle slope): the fall starts anew
//!   there.
//! - A ragdoll falls only once pushed (a shout, a script), so one made or
//!   loaded in mid air has not fallen; its height is its lowest body's,
//!   and it has landed when its first body stops going down.

use glam::Vec3;

use crate::player::SWIM_DEPTH;
use crate::world::CollisionWorld;

/// Shorter falls are not told.
pub const MIN_FALL: f32 = 64.0;

/// A ragdoll going down slower than this (game units per second) has
/// landed.
const LANDED_SPEED: f32 = 100.0;

/// Whether water over `feet` is deep enough to swim in for a character
/// `height` tall.
pub(crate) fn deep_water(world: &CollisionWorld, feet: Vec3, height: f32) -> bool {
    world
        .water_surface(feet)
        .is_some_and(|s| s - feet.z >= height * SWIM_DEPTH - 0.5)
}

/// A character's fall in progress.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct Fall {
    /// Whether it has stood since it was last put somewhere.
    settled: bool,
    /// The highest the feet were since they left the ground.
    top: Option<f32>,
    /// The highest fall ended and not yet taken.
    landed: Option<f32>,
}

impl Fall {
    /// The character stands (or swims) at height `z`; `broken` in water.
    pub(crate) fn stand(&mut self, z: f32, broken: bool) {
        if let Some(height) = self.top.take().map(|top| top - z)
            && !broken
            && height > MIN_FALL
        {
            self.landed = Some(self.landed.map_or(height, |h| h.max(height)));
        }
        self.settled = true;
    }

    /// A step in the air from height `from` to `to`, gravity asking it to
    /// go `asked` down (negative: up).
    pub(crate) fn air(&mut self, from: f32, to: f32, asked: f32) {
        if !self.settled {
            return;
        }
        if asked > 0.0 && from - to < asked * 0.5 {
            self.top = Some(to);
        } else {
            self.top = Some(self.top.unwrap_or(from).max(to));
        }
    }

    /// The character is carried through the air at height `z` (a dash):
    /// it falls from there.
    pub(crate) fn carried(&mut self, z: f32) {
        if self.settled {
            self.top = Some(z);
        }
    }

    pub(crate) fn take(&mut self) -> Option<f32> {
        self.landed.take()
    }
}

/// A pushed ragdoll's fall: the highest its lowest body has been since it
/// last stopped going down. A bounce is lower than the fall before it and
/// is not told: only a fall higher than every one since the push.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Tumble {
    top: f32,
    worst: f32,
}

impl Tumble {
    pub(crate) fn from(low: f32) -> Tumble {
        Tumble {
            top: low,
            worst: MIN_FALL,
        }
    }

    /// One step: its lowest body at `low`, its first going at `vz` (game
    /// units per second). Returns the height of a fall that ends here.
    pub(crate) fn step(&mut self, low: f32, vz: f32) -> Option<f32> {
        if vz > -LANDED_SPEED {
            let height = self.top - low;
            self.top = low;
            (height > self.worst).then(|| {
                self.worst = height;
                height
            })
        } else {
            self.top = self.top.max(low);
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_held_up_starts_the_fall_anew() {
        let mut fall = Fall::default();
        fall.stand(1000.0, false);
        // Going down with a lift: far less than gravity asks.
        for i in 0..100 {
            fall.air(1000.0 - 8.0 * i as f32, 992.0 - 8.0 * i as f32, 20.0);
        }
        fall.stand(200.0, false);
        assert_eq!(fall.take(), None);
        // Gravity had its way.
        fall.air(1000.0, 980.0, 20.0);
        fall.stand(200.0, false);
        assert_eq!(fall.take(), Some(800.0));
        // Broken, or from no number.
        fall.air(1000.0, 980.0, 20.0);
        fall.stand(200.0, true);
        fall.air(f32::NAN, f32::NAN, 20.0);
        fall.stand(0.0, false);
        assert_eq!(fall.take(), None);
    }
}
