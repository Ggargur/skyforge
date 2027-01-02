//! The rules of fast travel ([`crate::session`] carries it out): what
//! refuses it, what the HUD then says and the hours the way takes.
//!
//! The refusals and their messages are the load order's `sNoFastTravel...`
//! and `sFastTravelNoTravelHealthDamage` game settings, whose names say
//! what each is for. The worldspace's "Can't Fast Travel" is `WRLD` `DATA`
//! 0x02 (xEdit). That over-encumbrance also stops `Game.FastTravel` is what
//! the vanilla `CarriageSystemScript` says in a comment. A carriage takes
//! the player in Survival Mode, where fast travel is off (UESP
//! "Skyrim:Survival Mode"), so the script switch is the player's alone.
//!
//! TODO(unverified): the order the refusals are checked in; which of the
//! others stop `Game.FastTravel` (here none); and the hours. No public
//! source states the rule: here the straight horizontal distance at the
//! player's forward walk speed times `fFastTravelSpeedMult` (no vanilla
//! master sets it: 1), in real seconds, at the `TimeScale`. Worldspaces'
//! coordinates are compared as they are.

use glam::Vec3;
use sky_world::World;
use sky_world::settings::float_settings;

use crate::names::Names;

/// The `TimeScale` taken when the game's is zero.
const DEFAULT_TIME_SCALE: f32 = 20.0;

/// Why the game refuses the player a fast travel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The reference is no marker, or a disabled one.
    Unavailable,
    /// Indoors, or in a worldspace that forbids it.
    Place,
    ScriptBlock,
    Combat,
    EnemiesNear,
    TakingDamage,
    Alarm,
    InAir,
    Overencumbered,
    /// A marker the player may not travel to yet.
    Undiscovered,
}

/// What is true of the player and the marker right now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Conditions {
    pub forbidden_place: bool,
    pub script_off: bool,
    pub in_combat: bool,
    pub enemies_near: bool,
    pub taking_damage: bool,
    pub alarm: bool,
    pub in_air: bool,
    pub overencumbered: bool,
    pub undiscovered: bool,
}

impl Conditions {
    /// The first thing that refuses, if any.
    pub fn refusal(self) -> Option<Refusal> {
        [
            (self.forbidden_place, Refusal::Place),
            (self.script_off, Refusal::ScriptBlock),
            (self.in_combat, Refusal::Combat),
            (self.enemies_near, Refusal::EnemiesNear),
            (self.taking_damage, Refusal::TakingDamage),
            (self.alarm, Refusal::Alarm),
            (self.in_air, Refusal::InAir),
            (self.overencumbered, Refusal::Overencumbered),
            (self.undiscovered, Refusal::Undiscovered),
        ]
        .into_iter()
        .find_map(|(on, r)| on.then_some(r))
    }
}

impl Refusal {
    /// The game setting with its message, and the English to use when the
    /// load order has none.
    pub fn setting(self) -> (&'static str, &'static str) {
        match self {
            Refusal::Unavailable => (
                "sNoFastTravelDefault",
                "You cannot fast travel at this time.",
            ),
            Refusal::Place => (
                "sNoFastTravelCell",
                "You cannot fast travel from this location.",
            ),
            Refusal::ScriptBlock => (
                "sNoFastTravelScriptBlock",
                "You cannot fast travel right now.",
            ),
            Refusal::Combat => (
                "sNoFastTravelCombat",
                "You cannot fast travel while in combat.",
            ),
            Refusal::EnemiesNear => (
                "sNoFastTravelHostileActorsNear",
                "You cannot fast travel when enemies are nearby.",
            ),
            Refusal::TakingDamage => (
                "sFastTravelNoTravelHealthDamage",
                "You cannot fast travel while taking health damage.",
            ),
            Refusal::Alarm => (
                "sNoFastTravelAlarm",
                "You cannot fast travel while you are being arrested.",
            ),
            Refusal::InAir => (
                "sNoFastTravelInAir",
                "You cannot fast travel while in the air.",
            ),
            Refusal::Overencumbered => (
                "sNoFastTravelOverencumbered",
                "You cannot fast travel while over-encumbered.",
            ),
            Refusal::Undiscovered => (
                "sNoFastTravelUndiscovered",
                "You have not discovered this location.",
            ),
        }
    }

    /// The message of the load order.
    pub fn text(self, world: &World<'_>, names: Option<&Names>) -> String {
        let (setting, english) = self.setting();
        names
            .and_then(|n| n.setting_texts(world, &[setting]).pop())
            .flatten()
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| english.to_owned())
    }
}

/// The farthest from the origin, on each axis, that a trip goes: our own
/// bound, far outside any worldspace, for broken records and scripts (the
/// cells around a place farther out overflow their grid).
const FARTHEST: f32 = 1.0e7;

/// Whether the player can be put at `position`, turned by `angle`.
pub fn is_a_place(position: [f32; 3], angle: [f32; 3]) -> bool {
    // False for NaN too.
    position.iter().all(|v| v.abs() <= FARTHEST) && angle.iter().all(|a| a.is_finite())
}

/// The game hours the way from `from` to `to` takes a walker of `speed`
/// units a second (see the module docs).
pub fn hours(world: &World<'_>, from: Vec3, to: Vec3, speed: f32, time_scale: f32) -> f64 {
    let mult = float_settings(world, &["fFastTravelSpeedMult"])[0]
        .filter(|m| m.is_finite() && *m > 0.0)
        .unwrap_or(1.0);
    let scale = Some(time_scale)
        .filter(|s| s.is_finite() && *s > 0.0)
        .unwrap_or(DEFAULT_TIME_SCALE);
    let seconds = f64::from((to - from).truncate().length()) / f64::from(speed * mult);
    let hours = seconds * f64::from(scale) / 3600.0;
    // A speed of zero or a broken position takes no time.
    if hours.is_finite() { hours } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Set = fn(&mut Conditions);

    #[test]
    fn each_condition_refuses_with_its_own_setting_in_order() {
        assert_eq!(Conditions::default().refusal(), None);
        let cases: [(Set, Refusal, &str); 9] = [
            (|c| c.forbidden_place = true, Refusal::Place, "Cell"),
            (|c| c.script_off = true, Refusal::ScriptBlock, "ScriptBlock"),
            (|c| c.in_combat = true, Refusal::Combat, "Combat"),
            (
                |c| c.enemies_near = true,
                Refusal::EnemiesNear,
                "HostileActorsNear",
            ),
            (
                |c| c.taking_damage = true,
                Refusal::TakingDamage,
                "HealthDamage",
            ),
            (|c| c.alarm = true, Refusal::Alarm, "Alarm"),
            (|c| c.in_air = true, Refusal::InAir, "InAir"),
            (
                |c| c.overencumbered = true,
                Refusal::Overencumbered,
                "Overencumbered",
            ),
            (
                |c| c.undiscovered = true,
                Refusal::Undiscovered,
                "Undiscovered",
            ),
        ];
        let mut all = Conditions::default();
        // Each alone, and each over all that come after it.
        for (set, refusal, setting) in cases.into_iter().rev() {
            let mut only = Conditions::default();
            set(&mut only);
            set(&mut all);
            assert_eq!(only.refusal(), Some(refusal));
            assert_eq!(all.refusal(), Some(refusal));
            assert!(refusal.setting().0.ends_with(setting), "{setting}");
        }
    }

    #[test]
    fn the_hours_go_by_the_flat_distance_the_speed_and_the_time_scale() {
        let world = sky_world::marker_fixture::marker_world().expect("world");
        let at = |to: Vec3, speed, scale| hours(&world, Vec3::ZERO, to, speed, scale);
        let east = Vec3::new(36_000.0, 0.0, 9000.0);
        // 36,000 units at 100 a second are 360 s; twenty times that, 2 h.
        assert!((at(east, 100.0, 20.0) - 2.0).abs() < 1e-6);
        assert!((at(east, 100.0, 0.0) - 2.0).abs() < 1e-6);
        assert!((at(east, 200.0, 20.0) - 1.0).abs() < 1e-6);
        assert_eq!(at(east, 0.0, 20.0), 0.0);
        assert_eq!(at(Vec3::NAN, 100.0, 20.0), 0.0);
    }
}
