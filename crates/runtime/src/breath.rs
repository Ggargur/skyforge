//! The player's breath: how long the head has been under water, drowning
//! and water breathing.
//!
//! - The game's data has `fActorSwimBreathMult` (0.2) and
//!   `fActorSwimBreathDamage` (0.08), and no `fActorSwimBreathBase`. The CK
//!   wiki's game setting list gives that one as 10, "seconds (additive)",
//!   the damage as the share of health lost a second, and the multiplier as
//!   "minutes" added (read as a web search's excerpt: the site refuses the
//!   fetch).
//! - TODO(unverified): the breath is the base plus 60 times the multiplier,
//!   22 seconds (a fan guide and a forum post say "roughly 20"), for every
//!   race and whatever the stamina; the damage is that share of the full
//!   health; the breath is whole again at once with the head out.
//! - Water breathing is the actor value `WaterBreathing` above 0, or any
//!   effect on it: the potions' and spells' effects have the "no magnitude"
//!   flag, and the Argonians' ability has magnitude 0.
//! - Drowning damages health the ordinary way, so it kills, and a ghost or
//!   an invulnerable player keeps its health.
//!
//! Only the player's: nobody else swims yet.

use crate::Runtime;
use crate::actor_values::HEALTH;
use crate::natives::lock;
use crate::state::State;

/// The longest breath kept, in seconds, whatever the settings say.
pub const MAX_BREATH: f32 = 3600.0;

const WATER_BREATHING: &str = "waterbreathing";

/// Whether a save may hold `held` seconds under water.
pub fn check(held: f32) -> Result<(), String> {
    if (0.0..=MAX_BREATH).contains(&held) {
        Ok(())
    } else {
        Err(format!("{held} seconds under water"))
    }
}

impl State {
    /// The seconds the player's breath lasts.
    fn breath_limit(&self) -> f32 {
        let s = self.av_settings();
        (s.breath_base + s.breath_mult * 60.0).clamp(0.0, MAX_BREATH)
    }

    fn breathes_water(&mut self, actor: sky_loadorder::GlobalFormId) -> bool {
        self.av_get(actor, WATER_BREATHING).is_some_and(|v| v > 0.0)
            || self.has_effect_on(actor, WATER_BREATHING)
    }

    /// `dt` seconds of the world, the player's head under water or not.
    /// Returns whether it is drowning.
    pub(crate) fn breathe(&mut self, dt: f32, under_water: bool) -> bool {
        let player = self.player;
        if !under_water || self.is_dead(player) == Some(true) || self.breathes_water(player) {
            self.breath_held = 0.0;
            return false;
        }
        if !(dt.is_finite() && dt > 0.0) {
            return false;
        }
        let limit = self.breath_limit();
        let held = self.breath_held + dt;
        self.breath_held = held.min(limit);
        let over = (held - limit).min(dt);
        if over <= 0.0 {
            return false;
        }
        let health = self.av_max(player, HEALTH).unwrap_or(0.0).max(0.0);
        let share = self.av_settings().breath_damage;
        self.damage_health(player, None, share * health * over);
        true
    }
}

impl Runtime {
    /// Runs the player's breath `dt` seconds of the world's time, its head
    /// `under_water` or not. Returns whether it is drowning.
    pub fn breathe(&mut self, dt: f32, under_water: bool) -> bool {
        lock(&self.shared).breathe(dt, under_water)
    }

    /// The seconds the player has held its breath.
    pub fn breath_held(&self) -> f32 {
        lock(&self.shared).breath_held
    }
}
