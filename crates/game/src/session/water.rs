//! The player and the water, past the swimming itself: the breath
//! ([`sky_runtime::breath`]), drowning's sound and the splash of falling
//! in. The strokes' sounds come of the swim clips ([`crate::ai::swim_sound`])
//! and wading's of the footsteps.
//!
//! - The head is under water where the surface is over the eye, the same
//!   120 units in both views. The free camera, a loading door and a
//!   conversation hold the breath as it is; a killmove's victim breathes.
//! - TODO(unverified): that a splash is the arrow's (`PHYWaterSplashImpact`:
//!   `waterSplash.nif`, its drops and ripple rings, and `PHYWaterSplash`,
//!   the data's one splash of something entering water), from 200 units/s
//!   downward; and the drowning voice (`NPCHumanDrowning`, which no record names) every 2
//!   seconds while it drowns.

use glam::{Mat4, Vec3};
use sky_loadorder::GlobalFormId;

use super::Session;
use crate::adapt::EYE_HEIGHT;
use crate::audio::AudioOut;
use crate::physics::Rig;
use crate::sink::SceneSink;

/// `IPCT` `PHYWaterSplashImpact` of `Skyrim.esm`.
const SPLASH_IMPACT: GlobalFormId = GlobalFormId(0x0004_52D6);
/// `SNDR` `NPCHumanDrowning` of `Skyrim.esm`.
const DROWNING_VOICE: GlobalFormId = GlobalFormId(0x000B_6344);
const DROWNING_EVERY: f32 = 2.0;
/// Entering the water slower than this downward makes no splash.
const SPLASH_SPEED: f32 = 200.0;
/// Seconds a splash plays when its impact says none, and at most.
const SPLASH_FOR: f32 = 1.0;
const SPLASH_MOST: f32 = 5.0;
/// How far over the surface the effect stands: at it, the water's own depth
/// hides most of it (seen in the viewer).
const SPLASH_LIFT: f32 = 8.0;
/// The scene's key for its effect.
const SPLASH_KEY: u64 = 0xFFFF_FFF0_0000_0003;
/// Feet that moved farther than this in a frame were put there.
const MOVED: f32 = 500.0;

/// What is kept between frames; a load drops it.
#[derive(Default)]
pub(super) struct Water {
    /// Where the feet were drawn the frame before.
    last_feet: Option<Vec3>,
    /// Seconds to the next drowning sound.
    gasp: f32,
    /// The splash playing: one at a time, a new one takes its place.
    splash: Option<Splash>,
    /// Whether the scene holds its effect.
    shown: bool,
}

struct Splash {
    at: Vec3,
    model: String,
    /// Seconds it still plays.
    left: f32,
}

/// Where the feet went into the water at `surface` hard enough to splash,
/// coming from `last` to `feet` in `dt` seconds.
fn splash_at(last: Vec3, feet: Vec3, surface: f32, dt: f32) -> Option<Vec3> {
    let fell = last.z - feet.z;
    (last.z > surface
        && feet.z <= surface
        && fell > SPLASH_SPEED * dt
        && last.distance(feet) < MOVED)
        .then(|| feet.truncate().extend(surface))
}

impl<A: AudioOut> Session<A> {
    /// One frame of the walking player's water, `dt` seconds of the world;
    /// `ready` is false while the ground around it loads.
    pub(super) fn update_water(&mut self, dt: f32, ready: bool) {
        if !ready || self.loading.up {
            // A door or a fast travel: what was left behind stops.
            (self.water.last_feet, self.water.splash) = (None, None);
            return;
        }
        if let Some(at) = self.water.fell_in(&self.rig, dt) {
            self.splash(at);
        }
        let feet = self.rig.player().feet();
        let surface = self.rig.world.water_surface(feet);
        if self.talk.is_some() {
            return;
        }
        let held = self.ai.as_ref().is_some_and(|a| a.player_held().is_some());
        let under = !held && surface.is_some_and(|s| s > feet.z + EYE_HEIGHT);
        let drowning = self
            .scripts
            .as_mut()
            .and_then(|s| s.host.runtime_mut())
            .is_some_and(|rt| rt.breathe(dt, under));
        if !drowning {
            self.water.gasp = 0.0;
            return;
        }
        self.water.gasp -= dt;
        if self.water.gasp <= 0.0 {
            self.water.gasp = DROWNING_EVERY;
            if let Some(a) = self.audio.as_mut() {
                a.play_at(DROWNING_VOICE, feet + Vec3::Z * EYE_HEIGHT);
            }
        }
    }

    /// The free camera flies: its way down is no fall into water.
    pub(super) fn leave_water(&mut self) {
        self.water.last_feet = None;
    }

    fn splash(&mut self, at: Vec3) {
        let impacts = self
            .impacts
            .get_or_insert_with(|| crate::impacts::Impacts::new(self.world.clone()));
        let Some(impact) = impacts.impact(SPLASH_IMPACT) else {
            return;
        };
        if let (Some(a), Some(sound)) = (self.audio.as_mut(), impact.sound) {
            a.play_at(sound, at);
        }
        if let Some(model) = &impact.model {
            eprintln!("water: splash at {at:.0}");
            let left = if impact.data.duration > 0.0 {
                impact.data.duration.min(SPLASH_MOST)
            } else {
                SPLASH_FOR
            };
            let model = format!("meshes\\{model}");
            self.water.splash = Some(Splash { at, model, left });
        }
    }

    /// Plays the splash's effect mesh while it lasts.
    pub(super) fn draw_splash(&mut self, world_dt: f32, scene: &mut dyn SceneSink) {
        match &mut self.water.splash {
            Some(s) if s.left > 0.0 => {
                s.left -= world_dt;
                let place = Mat4::from_translation(s.at + Vec3::Z * SPLASH_LIFT);
                scene.set_effect(SPLASH_KEY, &s.model, place, None);
                self.water.shown = true;
            }
            _ if self.water.shown => {
                scene.remove_effect(SPLASH_KEY, true);
                self.water.shown = false;
            }
            _ => {}
        }
    }
}

impl Water {
    /// Where the player fell into water in this frame of `dt` seconds, if
    /// it did. By the feet as drawn: the player's own move a whole physics
    /// step in one frame, which at 144 frames a second is 2.4 times as fast.
    fn fell_in(&mut self, rig: &Rig, dt: f32) -> Option<Vec3> {
        let feet = rig.drawn_feet();
        let last = self.last_feet.replace(feet)?;
        splash_at(last, feet, rig.world.water_surface(feet)?, dt)
    }

    /// A load: the splash of the game left behind ends.
    pub(super) fn forget(&mut self) {
        *self = Water {
            shown: self.shown,
            ..Water::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fall_into_water_splashes_and_nothing_else_does() {
        let at = |z: f32| Vec3::new(1.0, 2.0, z);
        let into = |from: f32, to: f32| splash_at(at(from), at(to), 0.0, 0.1);
        assert_eq!(into(10.0, -30.0), Some(at(0.0)));
        // Walking in gently, coming out, moving below, put there.
        assert_eq!(into(5.0, -5.0), None);
        assert_eq!(into(-30.0, 10.0), None);
        assert_eq!(into(-10.0, -90.0), None);
        assert_eq!(into(900.0, -30.0), None);
        assert_eq!(splash_at(at(f32::NAN), at(-1.0), 0.0, 0.1), None);
    }

    /// Whether a fall splashes goes by its speed, not by the frame rate.
    #[test]
    fn the_splash_is_the_same_at_every_frame_rate() {
        use sky_physics::{CollisionWorld, LayerMask, MoveInput};
        for hz in [60.0f32, 75.0, 144.0, 240.0] {
            // About 90 and 230 units/s at the surface.
            for (drop, splashes) in [(5.0, 0), (40.0, 1)] {
                let mut world = CollisionWorld::new(
                    std::sync::Arc::new(|p: &str| Err(format!("{p}: none"))),
                    1,
                    LayerMask::CHARACTER_DEFAULT,
                );
                let far = glam::Vec2::splat(900.0);
                world.set_water(1, -far, far, -drop);
                let mut rig = Rig::new(world, Default::default(), Vec3::ZERO);
                let mut water = Water::default();
                let n = (0..hz as usize)
                    .filter(|_| {
                        rig.frame(&MoveInput::default(), 1.0 / hz, true);
                        water.fell_in(&rig, 1.0 / hz).is_some()
                    })
                    .count();
                assert_eq!(n, splashes, "{hz} frames a second from {drop}");
            }
        }
    }
}
