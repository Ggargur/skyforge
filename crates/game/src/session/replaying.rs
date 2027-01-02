//! What a replay of a playtest report ([`crate::replay`]) does to the
//! session: what the base save does not hold, and the player put back on
//! the recorded path.

use glam::Vec3;

use super::Session;
use crate::adapt::EYE_HEIGHT;
use crate::audio::AudioOut;
use crate::keys::{Held, hold};
use crate::physics::Mode;

impl<A: AudioOut> Session<A> {
    /// Whether the save asked for is in and the player is let go.
    pub(crate) fn replay_ready(&self) -> bool {
        !self.menu_load_pending() && !self.waiting() && !self.rig.is_held()
    }

    /// The report is played out: whatever its input still held is let go,
    /// or the player would walk on.
    pub(crate) fn replay_over(&mut self) {
        self.let_go();
    }

    /// Saves swapped in so far: a load that failed leaves it.
    pub(crate) fn saves_applied(&self) -> u32 {
        self.saves.applied
    }

    /// `start.txt` of a report. A line it does not know is passed over.
    pub(crate) fn replay_start(&mut self, start: &str) {
        for line in start.lines() {
            let mut words = line.split(' ');
            let Some(word) = words.next() else { continue };
            let mut number = || {
                let n: f64 = words.next()?.parse().ok()?;
                n.is_finite().then_some(n)
            };
            match word {
                "third_person" => self.view.third_person = number() == Some(1.0),
                "zoom" => {
                    if let Some(z) = number() {
                        self.view.zoom = (z as f32).clamp(0.0, 1.0);
                    }
                }
                "walk" => self.walk_toggle = number() == Some(1.0),
                "auto_move" => self.play.auto_move = number() == Some(1.0),
                "sneak" => {
                    self.sneaking = number() == Some(1.0);
                    if let Some(ai) = self.ai.as_mut() {
                        ai.driver.combat.player.sneaking = self.sneaking;
                    }
                }
                "torch" => self.torch = number() == Some(1.0),
                "cursor" => {
                    if let (Some(x), Some(y)) = (number(), number()) {
                        self.cursor = (x, y);
                    }
                }
                // A load ended them all.
                "tgm" | "tcl" | "tfc" => {
                    let answer = self.console(word);
                    eprintln!("replay: console {word}: {answer}");
                }
                "held" => {
                    let held = match (words.next(), words.next().and_then(|c| c.parse().ok())) {
                        (Some("K"), Some(code)) => Held::Key(code),
                        (Some("B"), Some(code)) => Held::Mouse(code),
                        _ => continue,
                    };
                    let walking = self.rig.mode() == Mode::Walk;
                    hold(&mut self.binds, &mut self.input, held, walking);
                }
                _ => {}
            }
        }
    }

    /// The settings the report was made with, as if the journal set them:
    /// the mouse's speed, the difficulty.
    pub(crate) fn replay_settings(&mut self, settings: &[(String, f32)]) {
        for (key, value) in settings {
            if self.settings.set(key, *value) {
                self.apply_setting(key);
            }
        }
    }

    /// Puts the player's eye where the report had it.
    pub(crate) fn replay_put(&mut self, eye: Vec3, yaw: f32, pitch: f32) {
        self.rig.teleport(eye - Vec3::Z * EYE_HEIGHT);
        self.camera.position = eye;
        self.camera.yaw = yaw;
        self.camera.pitch = pitch;
    }
}
